// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Access points in range from the Native Wifi API (`wlanapi.dll`). Needs
//! no administrator rights.
//!
//! The library is loaded when it is first needed and not linked: Windows
//! Server has it only with the feature "Wireless LAN Service", and a
//! program linked against a missing library does not start.

use std::ffi::c_void;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::wifi::{AccessPoint, ScanError, Security, Standard};
use netmorph_i18n::tr;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SERVICE_NOT_ACTIVE, ERROR_SUCCESS, HANDLE, HMODULE,
};
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_BSS_TYPE, DOT11_SSID, L2_NOTIFICATION_DATA, WLAN_BSS_ENTRY, WLAN_BSS_LIST,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO,
    WLAN_INTERFACE_INFO_LIST, WLAN_INTF_OPCODE, WLAN_NOTIFICATION_CALLBACK,
    WLAN_NOTIFICATION_SOURCE_ACM, WLAN_NOTIFICATION_SOURCES, WLAN_OPCODE_VALUE_TYPE,
    WLAN_PROFILE_INFO_LIST, WLAN_RAW_DATA, dot11_BSS_type_any, wlan_interface_state_connected,
    wlan_intf_opcode_current_connection, wlan_notification_acm_scan_complete,
    wlan_notification_acm_scan_fail,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{BOOL, GUID, PCSTR, s, w};

pub(crate) mod profiles;

/// Version of the API for Windows Vista and later.
const CLIENT_VERSION: u32 = 2;

/// Bit "privacy" of the capabilities of a beacon.
const CAPABILITY_PRIVACY: u16 = 0x0010;

type OpenHandle = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type CloseHandle = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type EnumInterfaces =
    unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32;
type GetNetworkBssList = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    *const DOT11_SSID,
    DOT11_BSS_TYPE,
    BOOL,
    *const c_void,
    *mut *mut WLAN_BSS_LIST,
) -> u32;
type QueryInterface = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    *const c_void,
    *mut u32,
    *mut *mut c_void,
    *mut WLAN_OPCODE_VALUE_TYPE,
) -> u32;
type Scan = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    *const DOT11_SSID,
    *const WLAN_RAW_DATA,
    *const c_void,
) -> u32;
type RegisterNotification = unsafe extern "system" fn(
    HANDLE,
    WLAN_NOTIFICATION_SOURCES,
    BOOL,
    WLAN_NOTIFICATION_CALLBACK,
    *const c_void,
    *const c_void,
    *mut u32,
) -> u32;
type FreeMemory = unsafe extern "system" fn(*const c_void);
type GetProfileList = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    *const c_void,
    *mut *mut WLAN_PROFILE_INFO_LIST,
) -> u32;
type GetProfile = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    *const u16,
    *const c_void,
    *mut *mut u16,
    *mut u32,
    *mut u32,
) -> u32;
type SetProfile = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    u32,
    *const u16,
    *const u16,
    BOOL,
    *const c_void,
    *mut u32,
) -> u32;
type DeleteProfile =
    unsafe extern "system" fn(HANDLE, *const GUID, *const u16, *const c_void) -> u32;
type SetProfilePosition =
    unsafe extern "system" fn(HANDLE, *const GUID, *const u16, u32, *const c_void) -> u32;
type Connect = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    *const WLAN_CONNECTION_PARAMETERS,
    *const c_void,
) -> u32;
type Disconnect = unsafe extern "system" fn(HANDLE, *const GUID, *const c_void) -> u32;
type SetInterface = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    u32,
    *const c_void,
    *const c_void,
) -> u32;
type ReasonCodeToString = unsafe extern "system" fn(u32, u32, *mut u16, *const c_void) -> u32;

/// The functions of `wlanapi.dll` used here.
struct Api {
    open_handle: OpenHandle,
    close_handle: CloseHandle,
    enum_interfaces: EnumInterfaces,
    get_network_bss_list: GetNetworkBssList,
    query_interface: QueryInterface,
    scan: Scan,
    register_notification: RegisterNotification,
    free_memory: FreeMemory,
    get_profile_list: GetProfileList,
    get_profile: GetProfile,
    set_profile: SetProfile,
    delete_profile: DeleteProfile,
    set_profile_position: SetProfilePosition,
    connect: Connect,
    disconnect: Disconnect,
    set_interface: SetInterface,
    reason_code_to_string: ReasonCodeToString,
}

impl Api {
    /// The functions of the library, `None` if Windows has no Wi-Fi
    /// support installed. Loaded once and kept until the process ends.
    fn get() -> Option<&'static Self> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(Self::load).as_ref()
    }

    fn load() -> Option<Self> {
        // SAFETY: The name is a NUL-terminated literal; the library is
        // searched only in the system folder.
        let library =
            unsafe { LoadLibraryExW(w!("wlanapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .ok()?;
        let open_handle = symbol(library, s!("WlanOpenHandle"))?;
        let close_handle = symbol(library, s!("WlanCloseHandle"))?;
        let enum_interfaces = symbol(library, s!("WlanEnumInterfaces"))?;
        let get_network_bss_list = symbol(library, s!("WlanGetNetworkBssList"))?;
        let query_interface = symbol(library, s!("WlanQueryInterface"))?;
        let scan = symbol(library, s!("WlanScan"))?;
        let register_notification = symbol(library, s!("WlanRegisterNotification"))?;
        let free_memory = symbol(library, s!("WlanFreeMemory"))?;
        let get_profile_list = symbol(library, s!("WlanGetProfileList"))?;
        let get_profile = symbol(library, s!("WlanGetProfile"))?;
        let set_profile = symbol(library, s!("WlanSetProfile"))?;
        let delete_profile = symbol(library, s!("WlanDeleteProfile"))?;
        let set_profile_position = symbol(library, s!("WlanSetProfilePosition"))?;
        let connect = symbol(library, s!("WlanConnect"))?;
        let disconnect = symbol(library, s!("WlanDisconnect"))?;
        let set_interface = symbol(library, s!("WlanSetInterface"))?;
        let reason_code_to_string = symbol(library, s!("WlanReasonCodeToString"))?;
        // SAFETY: Each function is exported by wlanapi.dll with the
        // signature of the type it is given, as documented for the Native
        // Wifi API; the library stays loaded for the rest of the process.
        unsafe {
            Some(Self {
                open_handle: std::mem::transmute::<Symbol, OpenHandle>(open_handle),
                close_handle: std::mem::transmute::<Symbol, CloseHandle>(close_handle),
                enum_interfaces: std::mem::transmute::<Symbol, EnumInterfaces>(enum_interfaces),
                get_network_bss_list: std::mem::transmute::<Symbol, GetNetworkBssList>(
                    get_network_bss_list,
                ),
                query_interface: std::mem::transmute::<Symbol, QueryInterface>(query_interface),
                scan: std::mem::transmute::<Symbol, Scan>(scan),
                register_notification: std::mem::transmute::<Symbol, RegisterNotification>(
                    register_notification,
                ),
                free_memory: std::mem::transmute::<Symbol, FreeMemory>(free_memory),
                get_profile_list: std::mem::transmute::<Symbol, GetProfileList>(get_profile_list),
                get_profile: std::mem::transmute::<Symbol, GetProfile>(get_profile),
                set_profile: std::mem::transmute::<Symbol, SetProfile>(set_profile),
                delete_profile: std::mem::transmute::<Symbol, DeleteProfile>(delete_profile),
                set_profile_position: std::mem::transmute::<Symbol, SetProfilePosition>(
                    set_profile_position,
                ),
                connect: std::mem::transmute::<Symbol, Connect>(connect),
                disconnect: std::mem::transmute::<Symbol, Disconnect>(disconnect),
                set_interface: std::mem::transmute::<Symbol, SetInterface>(set_interface),
                reason_code_to_string: std::mem::transmute::<Symbol, ReasonCodeToString>(
                    reason_code_to_string,
                ),
            })
        }
    }
}

/// An exported function before it is given its signature.
type Symbol = unsafe extern "system" fn() -> isize;

fn symbol(library: HMODULE, name: PCSTR) -> Option<Symbol> {
    // SAFETY: `library` is a loaded module and `name` a NUL-terminated
    // literal.
    unsafe { GetProcAddress(library, name) }
}

/// A session with the service WLAN AutoConfig.
struct Client {
    api: &'static Api,
    handle: HANDLE,
}

impl Client {
    fn open() -> Result<Self, ScanError> {
        let api = Api::get().ok_or(ScanError::NoAdapter)?;
        let mut negotiated = 0;
        let mut handle = HANDLE::default();
        // SAFETY: Both pointers are valid and writable for the call.
        let result = unsafe {
            (api.open_handle)(
                CLIENT_VERSION,
                std::ptr::null(),
                &raw mut negotiated,
                &raw mut handle,
            )
        };
        match result {
            code if code == ERROR_SUCCESS.0 => Ok(Self { api, handle }),
            code if code == ERROR_SERVICE_NOT_ACTIVE.0 => Err(ScanError::ServiceNotRunning),
            code => Err(other(tr!("wifi.the-wi-fi-service-cannot"), code)),
        }
    }

    /// The Wi-Fi adapters of the computer.
    fn interfaces(&self) -> Result<Vec<GUID>, ScanError> {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: The handle is open; `list` receives a list that is freed
        // below.
        let result =
            unsafe { (self.api.enum_interfaces)(self.handle, std::ptr::null(), &raw mut list) };
        if result != ERROR_SUCCESS.0 || list.is_null() {
            return Err(other(tr!("common.the-wi-fi-adapters-cannot"), result));
        }
        let list = Memory {
            api: self.api,
            pointer: list,
        };
        // SAFETY: The system filled the list: `dwNumberOfItems` entries
        // follow each other from `InterfaceInfo` on.
        let interfaces = unsafe {
            let count = (*list.pointer).dwNumberOfItems as usize;
            let first = (&raw const (*list.pointer).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
            (0..count)
                .map(|index| (*first.add(index)).InterfaceGuid)
                .collect()
        };
        Ok(interfaces)
    }

    /// The access points an adapter knows, or the error code of Windows.
    fn access_points(&self, interface: &GUID) -> Result<Vec<AccessPoint>, u32> {
        let mut list: *mut WLAN_BSS_LIST = std::ptr::null_mut();
        // SAFETY: The handle is open and `interface` valid for the call;
        // `list` receives a list that is freed below.
        let result = unsafe {
            (self.api.get_network_bss_list)(
                self.handle,
                interface,
                std::ptr::null(),
                dot11_BSS_type_any,
                false.into(),
                std::ptr::null(),
                &raw mut list,
            )
        };
        if result != ERROR_SUCCESS.0 {
            return Err(result);
        }
        if list.is_null() {
            return Ok(Vec::new());
        }
        let list = Memory {
            api: self.api,
            pointer: list,
        };
        let connected = self.connected_bssid(interface);
        let id = AdapterId::from_u128(interface.to_u128());
        // SAFETY: The system filled the list: it is `dwTotalSize` bytes
        // long and holds `dwNumberOfItems` entries from `wlanBssEntries` on.
        // Fields are read through raw pointers, so no reference to a whole
        // entry is formed. The information elements of an entry lie
        // `ulIeOffset` bytes behind its start; they are only read if they
        // lie within the list.
        let access_points = unsafe {
            let start = list.pointer.cast::<u8>();
            let total = (*list.pointer).dwTotalSize as usize;
            let count = (*list.pointer).dwNumberOfItems as usize;
            let first = (&raw const (*list.pointer).wlanBssEntries).cast::<WLAN_BSS_ENTRY>();
            (0..count)
                .map(|index| {
                    let entry = first.add(index);
                    let offset = entry.cast::<u8>().offset_from_unsigned(start)
                        + (*entry).ulIeOffset as usize;
                    let size = (*entry).ulIeSize as usize;
                    let elements = if offset.checked_add(size).is_some_and(|end| end <= total) {
                        std::slice::from_raw_parts(start.add(offset), size)
                    } else {
                        &[]
                    };
                    let ssid = (*entry).dot11Ssid;
                    let length = (ssid.uSSIDLength as usize).min(ssid.ucSSID.len());
                    let bssid = (*entry).dot11Bssid;
                    AccessPoint {
                        interface: id,
                        ssid: String::from_utf8_lossy(&ssid.ucSSID[..length]).into_owned(),
                        bssid: MacAddress::new(bssid),
                        signal_quality: u8::try_from((*entry).uLinkQuality.min(100)).unwrap_or(100),
                        rssi_dbm: (*entry).lRssi,
                        frequency_khz: (*entry).ulChCenterFrequency,
                        standard: Standard::of_elements(elements),
                        security: Security::of_beacon(
                            (*entry).usCapabilityInformation & CAPABILITY_PRIVACY != 0,
                            elements,
                        ),
                        connected: connected == Some(bssid),
                    }
                })
                .collect()
        };
        Ok(access_points)
    }

    /// Address of the access point an adapter is connected to.
    fn connected_bssid(&self, interface: &GUID) -> Option<[u8; 6]> {
        let mut size = 0;
        let mut data: *mut c_void = std::ptr::null_mut();
        // SAFETY: The handle is open and all pointers are valid for the
        // call; `data` receives memory that is freed below.
        let result = unsafe {
            (self.api.query_interface)(
                self.handle,
                interface,
                wlan_intf_opcode_current_connection,
                std::ptr::null(),
                &raw mut size,
                &raw mut data,
                std::ptr::null_mut(),
            )
        };
        if result != ERROR_SUCCESS.0 || data.is_null() {
            return None;
        }
        let data = Memory {
            api: self.api,
            pointer: data.cast::<WLAN_CONNECTION_ATTRIBUTES>(),
        };
        if (size as usize) < size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            return None;
        }
        // SAFETY: The system returned at least one WLAN_CONNECTION_ATTRIBUTES,
        // checked above; single fields are read through the raw pointer.
        unsafe {
            ((*data.pointer).isState == wlan_interface_state_connected)
                .then(|| (*data.pointer).wlanAssociationAttributes.dot11Bssid)
        }
    }

    /// Asks an adapter to scan. Returns the error code of Windows.
    fn scan(&self, interface: &GUID) -> u32 {
        // SAFETY: The handle is open and `interface` valid for the call.
        unsafe {
            (self.api.scan)(
                self.handle,
                interface,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        }
    }

    /// Lets the service report finished scans to [`scan_finished`].
    fn watch_scans(&self) -> bool {
        // SAFETY: The handle is open; the callback is a function of this
        // program that needs no context and stays valid.
        let result = unsafe {
            (self.api.register_notification)(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_ACM,
                true.into(),
                Some(scan_finished),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        result == ERROR_SUCCESS.0
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: The handle was opened by WlanOpenHandle and is closed
        // exactly once here; that also ends the notifications.
        unsafe { (self.api.close_handle)(self.handle, std::ptr::null()) };
    }
}

/// Memory the Native Wifi API allocated for a result.
struct Memory<T> {
    api: &'static Api,
    pointer: *mut T,
}

impl<T> Drop for Memory<T> {
    fn drop(&mut self) {
        // SAFETY: The pointer was returned by a function of the API that
        // asks for WlanFreeMemory and is freed exactly once here.
        unsafe { (self.api.free_memory)(self.pointer.cast_const().cast()) };
    }
}

/// Who waits for the end of a scan. The callback of the service needs no
/// context this way, so nothing it uses can be freed too early.
static SCAN_WAITERS: Mutex<Vec<Sender<u128>>> = Mutex::new(Vec::new());

/// Called by the service on one of its threads: tells the waiting scans
/// which adapter finished, successfully or not.
unsafe extern "system" fn scan_finished(data: *mut L2_NOTIFICATION_DATA, _context: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: The service passes valid notification data for the duration
    // of the call.
    let (source, code, interface) = unsafe {
        (
            (*data).NotificationSource,
            (*data).NotificationCode,
            (*data).InterfaceGuid,
        )
    };
    let finished = [
        wlan_notification_acm_scan_complete.0,
        wlan_notification_acm_scan_fail.0,
    ]
    .contains(&code.cast_signed());
    if source != WLAN_NOTIFICATION_SOURCE_ACM || !finished {
        return;
    }
    if let Ok(mut waiters) = SCAN_WAITERS.lock() {
        // A waiter that is gone has dropped its receiver.
        waiters.retain(|waiter| waiter.send(interface.to_u128()).is_ok());
    }
}

fn other(what: &str, code: u32) -> ScanError {
    ScanError::Other(format!(
        "{what}: {}",
        std::io::Error::from_raw_os_error(code.cast_signed())
    ))
}

/// Reads the access points of all adapters. An adapter that fails is left
/// out as long as another one answers.
fn read(client: &Client, interfaces: &[GUID]) -> Result<Vec<AccessPoint>, ScanError> {
    let mut access_points = Vec::new();
    let mut failure = None;
    let mut answered = false;
    for interface in interfaces {
        match client.access_points(interface) {
            Ok(found) => {
                answered = true;
                access_points.extend(found);
            }
            Err(code) if code == ERROR_ACCESS_DENIED.0 => {
                failure = Some(ScanError::LocationDenied);
            }
            Err(code) => {
                failure.get_or_insert_with(|| other(tr!("wifi.the-access-points-cannot-be"), code));
            }
        }
    }
    match failure {
        Some(error) if !answered => Err(error),
        _ => Ok(access_points),
    }
}

pub(crate) fn access_points() -> Result<Vec<AccessPoint>, ScanError> {
    let client = Client::open()?;
    let interfaces = client.interfaces()?;
    if interfaces.is_empty() {
        return Err(ScanError::NoAdapter);
    }
    read(&client, &interfaces)
}

pub(crate) fn scan(timeout: Duration) -> Result<Vec<AccessPoint>, ScanError> {
    let client = Client::open()?;
    let interfaces = client.interfaces()?;
    if interfaces.is_empty() {
        return Err(ScanError::NoAdapter);
    }
    let (sender, finished) = mpsc::channel();
    if let Ok(mut waiters) = SCAN_WAITERS.lock() {
        waiters.push(sender);
    }
    let watching = client.watch_scans();
    // An adapter that does not start a scan, e.g. with its radio off, is
    // not waited for; reading tells whether the access is denied.
    let mut pending: Vec<u128> = interfaces
        .iter()
        .filter(|interface| client.scan(interface) == ERROR_SUCCESS.0)
        .map(GUID::to_u128)
        .collect();
    let deadline = Instant::now() + timeout;
    while watching && !pending.is_empty() {
        let Some(rest) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        match finished.recv_timeout(rest) {
            Ok(interface) => pending.retain(|waiting| *waiting != interface),
            Err(_) => break,
        }
    }
    if !watching && !pending.is_empty() {
        std::thread::sleep(timeout);
    }
    read(&client, &interfaces)
}
