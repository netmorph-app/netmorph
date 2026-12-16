// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! WLAN profiles of Windows and connecting with them, through the Native
//! Wifi API. Runs in the process of the user.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::wifi_options::{Radio, WifiLink};
use netmorph_core::wifi_profile::{
    ProfileDetails, ProfileError, ProfileScope, WifiInterface, WlanProfile, without_declaration,
};
use netmorph_i18n::tr;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BAD_PROFILE, ERROR_NO_MATCH, ERROR_NOT_FOUND,
    ERROR_SUCCESS,
};
use windows::Win32::NetworkManagement::Ndis::{NDIS_OBJECT_HEADER, NDIS_OBJECT_TYPE_DEFAULT};
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_BSSID_LIST, DOT11_BSSID_LIST_REVISION_1, L2_NOTIFICATION_DATA,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_NOTIFICATION_DATA, WLAN_CONNECTION_PARAMETERS,
    WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WLAN_NOTIFICATION_SOURCE_ACM,
    WLAN_PHY_RADIO_STATE, WLAN_PROFILE_GROUP_POLICY, WLAN_PROFILE_INFO, WLAN_PROFILE_INFO_LIST,
    WLAN_PROFILE_USER, WLAN_RADIO_STATE, WLAN_REASON_CODE_SUCCESS, dot11_BSS_type_infrastructure,
    dot11_radio_state_off, dot11_radio_state_on, wlan_connection_mode_profile,
    wlan_interface_state_connected, wlan_intf_opcode_current_connection,
    wlan_intf_opcode_radio_state, wlan_notification_acm_connection_complete,
};
use windows::core::{GUID, PCWSTR};

use super::{Client, Memory};

/// Text until the first NUL of a buffer.
fn text_of(buffer: &[u16]) -> String {
    let length = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

/// Text with a NUL at its end.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn guid_of(interface: AdapterId) -> GUID {
    GUID::from_u128(interface.as_u128())
}

fn other(what: &str, code: u32) -> ProfileError {
    ProfileError::Other(format!(
        "{what}: {}",
        std::io::Error::from_raw_os_error(code.cast_signed())
    ))
}

/// The error for a code that means the same for every function.
fn common_error(what: &str, code: u32) -> ProfileError {
    match code {
        code if code == ERROR_ACCESS_DENIED.0 => ProfileError::AccessDenied,
        code if code == ERROR_NOT_FOUND.0 => ProfileError::NotFound,
        code => other(what, code),
    }
}

impl Client {
    /// The Wi-Fi adapters with their descriptions.
    fn described_interfaces(&self) -> Result<Vec<(GUID, String)>, ProfileError> {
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
                .map(|index| {
                    let entry = first.add(index);
                    let description = (*entry).strInterfaceDescription;
                    ((*entry).InterfaceGuid, text_of(&description))
                })
                .collect()
        };
        Ok(interfaces)
    }

    /// Name of the profile an adapter is connected with.
    fn connected_profile(&self, interface: &GUID) -> Option<String> {
        self.connection(interface).map(|(profile, _)| profile)
    }

    /// Profile and access point an adapter is connected with. Windows
    /// reports no access point as an address of zeros.
    fn connection(&self, interface: &GUID) -> Option<(String, Option<MacAddress>)> {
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
            ((*data.pointer).isState == wlan_interface_state_connected).then(|| {
                let name = (*data.pointer).strProfileName;
                let bssid = MacAddress::new((*data.pointer).wlanAssociationAttributes.dot11Bssid);
                (text_of(&name), Some(bssid).filter(|bssid| !bssid.is_zero()))
            })
        }
    }

    /// The radio state of every PHY of an adapter, `None` if Windows does
    /// not tell.
    fn radio_states(&self, interface: &GUID) -> Option<Vec<WLAN_PHY_RADIO_STATE>> {
        let mut size = 0;
        let mut data: *mut c_void = std::ptr::null_mut();
        // SAFETY: The handle is open and all pointers are valid for the
        // call; `data` receives memory that is freed below.
        let result = unsafe {
            (self.api.query_interface)(
                self.handle,
                interface,
                wlan_intf_opcode_radio_state,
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
            pointer: data.cast::<WLAN_RADIO_STATE>(),
        };
        if (size as usize) < size_of::<WLAN_RADIO_STATE>() {
            return None;
        }
        // SAFETY: The system returned one WLAN_RADIO_STATE, checked above;
        // of its array the first `dwNumberOfPhys` entries are valid and at
        // most as many as it holds are read.
        let states = unsafe {
            let state = &*data.pointer;
            let count = (state.dwNumberOfPhys as usize).min(state.PhyRadioState.len());
            state.PhyRadioState[..count].to_vec()
        };
        Some(states)
    }

    /// Whether the radio of an adapter is on. A radio Windows tells
    /// nothing about counts as on.
    fn radio(&self, interface: &GUID) -> Radio {
        let states = self.radio_states(interface).unwrap_or_default();
        if states
            .iter()
            .any(|state| state.dot11SoftwareRadioState == dot11_radio_state_off)
        {
            Radio::Off
        } else if states
            .iter()
            .any(|state| state.dot11HardwareRadioState == dot11_radio_state_off)
        {
            Radio::HardwareOff
        } else {
            Radio::On
        }
    }

    /// Names and flags of the profiles of an adapter, in order of
    /// preference.
    fn profile_list(&self, interface: &GUID) -> Result<Vec<(String, u32)>, ProfileError> {
        let mut list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: The handle is open and `interface` valid for the call;
        // `list` receives a list that is freed below.
        let result = unsafe {
            (self.api.get_profile_list)(self.handle, interface, std::ptr::null(), &raw mut list)
        };
        if result != ERROR_SUCCESS.0 {
            return Err(common_error(
                tr!("wifi-profiles.the-wi-fi-profiles-cannot"),
                result,
            ));
        }
        if list.is_null() {
            return Ok(Vec::new());
        }
        let list = Memory {
            api: self.api,
            pointer: list,
        };
        // SAFETY: The system filled the list: `dwNumberOfItems` entries
        // follow each other from `ProfileInfo` on.
        let profiles = unsafe {
            let count = (*list.pointer).dwNumberOfItems as usize;
            let first = (&raw const (*list.pointer).ProfileInfo).cast::<WLAN_PROFILE_INFO>();
            (0..count)
                .map(|index| {
                    let entry = first.add(index);
                    let name = (*entry).strProfileName;
                    (text_of(&name), (*entry).dwFlags)
                })
                .collect()
        };
        Ok(profiles)
    }

    /// The XML of a profile. A key in it is encrypted by Windows; the plain
    /// key is never asked for.
    fn profile_xml(&self, interface: &GUID, name: &str) -> Result<String, ProfileError> {
        let name = wide(name);
        let mut xml: *mut u16 = std::ptr::null_mut();
        // SAFETY: The handle is open, `interface` valid and `name` a
        // NUL-terminated string for the call; `xml` receives a string that
        // is freed below. Flags and access are not asked for.
        let result = unsafe {
            (self.api.get_profile)(
                self.handle,
                interface,
                name.as_ptr(),
                std::ptr::null(),
                &raw mut xml,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if result != ERROR_SUCCESS.0 || xml.is_null() {
            return Err(common_error(
                tr!("wifi-profiles.the-wi-fi-profile-cannot"),
                result,
            ));
        }
        let xml = Memory {
            api: self.api,
            pointer: xml,
        };
        // SAFETY: The system returned a NUL-terminated string.
        unsafe { PCWSTR(xml.pointer).to_string() }
            .map_err(|error| ProfileError::Other(error.to_string()))
    }

    /// What Windows says about a reason code.
    fn reason(&self, code: u32) -> String {
        let mut buffer = [0u16; 512];
        // SAFETY: The buffer is writable for the length given.
        let result = unsafe {
            (self.api.reason_code_to_string)(
                code,
                buffer.len() as u32,
                buffer.as_mut_ptr(),
                std::ptr::null(),
            )
        };
        let text = text_of(&buffer);
        if result == ERROR_SUCCESS.0 && !text.trim().is_empty() {
            text.trim().to_owned()
        } else {
            tr!("wifi-profiles.reason-code", code)
        }
    }

    /// Lets the service report the end of connection attempts to
    /// [`connection_finished`].
    fn watch_connections(&self) -> bool {
        // SAFETY: The handle is open; the callback is a function of this
        // program that needs no context and stays valid.
        let result = unsafe {
            (self.api.register_notification)(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_ACM,
                true.into(),
                Some(connection_finished),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        result == ERROR_SUCCESS.0
    }
}

/// The end of a connection attempt: adapter, profile and reason code.
type Finished = (u128, String, u32);

/// Who waits for the end of a connection attempt. The callback of the
/// service needs no context this way.
static CONNECT_WAITERS: Mutex<Vec<Sender<Finished>>> = Mutex::new(Vec::new());

/// Called by the service on one of its threads: tells the waiting callers
/// that no further attempt will be made, successful or not.
unsafe extern "system" fn connection_finished(
    data: *mut L2_NOTIFICATION_DATA,
    _context: *mut c_void,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: The service passes valid notification data for the duration
    // of the call.
    let (source, code, interface, size, payload) = unsafe {
        (
            (*data).NotificationSource,
            (*data).NotificationCode,
            (*data).InterfaceGuid,
            (*data).dwDataSize as usize,
            (*data).pData.cast::<WLAN_CONNECTION_NOTIFICATION_DATA>(),
        )
    };
    if source != WLAN_NOTIFICATION_SOURCE_ACM
        || code.cast_signed() != wlan_notification_acm_connection_complete.0
        || payload.is_null()
        || size < size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>()
    {
        return;
    }
    // SAFETY: For this notification the data is one
    // WLAN_CONNECTION_NOTIFICATION_DATA, its size was checked above.
    let (profile, reason) = unsafe {
        let name = (*payload).strProfileName;
        (text_of(&name), (*payload).wlanReasonCode)
    };
    if let Ok(mut waiters) = CONNECT_WAITERS.lock() {
        // A waiter that is gone has dropped its receiver.
        waiters.retain(|waiter| {
            waiter
                .send((interface.to_u128(), profile.clone(), reason))
                .is_ok()
        });
    }
}

pub(crate) fn interfaces() -> Result<Vec<WifiInterface>, ProfileError> {
    let client = Client::open()?;
    Ok(client
        .described_interfaces()?
        .into_iter()
        .map(|(guid, description)| {
            let (connected_profile, connected_bssid) = client.connection(&guid).unzip();
            WifiInterface {
                id: AdapterId::from_u128(guid.to_u128()),
                description,
                connected_profile,
                connected_bssid: connected_bssid.flatten(),
            }
        })
        .collect())
}

pub(crate) fn profiles() -> Result<Vec<WlanProfile>, ProfileError> {
    let client = Client::open()?;
    let mut profiles = Vec::new();
    for (guid, _) in client.described_interfaces()? {
        let interface = AdapterId::from_u128(guid.to_u128());
        for (name, flags) in client.profile_list(&guid)? {
            let scope = if flags & WLAN_PROFILE_GROUP_POLICY != 0 {
                ProfileScope::GroupPolicy
            } else if flags & WLAN_PROFILE_USER != 0 {
                ProfileScope::User
            } else {
                ProfileScope::AllUsers
            };
            let details = client
                .profile_xml(&guid, &name)
                .ok()
                .and_then(|xml| ProfileDetails::parse(&xml).ok());
            profiles.push(WlanProfile {
                interface,
                name,
                scope,
                details,
            });
        }
    }
    Ok(profiles)
}

pub(crate) fn profile_xml(interface: AdapterId, name: &str) -> Result<String, ProfileError> {
    Client::open()?.profile_xml(&guid_of(interface), name)
}

pub(crate) fn set_profile(
    interface: AdapterId,
    xml: &str,
    scope: ProfileScope,
    overwrite: bool,
) -> Result<(), ProfileError> {
    let flags = match scope {
        ProfileScope::AllUsers => 0,
        ProfileScope::User => WLAN_PROFILE_USER,
        // Profiles of a group policy are not netmorph's to write.
        ProfileScope::GroupPolicy => return Err(ProfileError::AccessDenied),
    };
    let client = Client::open()?;
    let xml = wide(without_declaration(xml));
    let mut reason = 0;
    // SAFETY: The handle is open, the GUID valid and `xml` a NUL-terminated
    // string for the call; `reason` is writable.
    let result = unsafe {
        (client.api.set_profile)(
            client.handle,
            &guid_of(interface),
            flags,
            xml.as_ptr(),
            std::ptr::null(),
            overwrite.into(),
            std::ptr::null(),
            &raw mut reason,
        )
    };
    match result {
        code if code == ERROR_SUCCESS.0 => Ok(()),
        code if code == ERROR_ALREADY_EXISTS.0 => Err(ProfileError::AlreadyExists),
        code if code == ERROR_BAD_PROFILE.0 => Err(ProfileError::Invalid(client.reason(reason))),
        code if code == ERROR_NO_MATCH.0 => Err(ProfileError::NotSupported),
        code => Err(common_error(
            tr!("wifi-profiles.the-wi-fi-profile-cannot-be"),
            code,
        )),
    }
}

pub(crate) fn delete_profile(interface: AdapterId, name: &str) -> Result<(), ProfileError> {
    let client = Client::open()?;
    let name = wide(name);
    // SAFETY: The handle is open, the GUID valid and `name` a
    // NUL-terminated string for the call.
    let result = unsafe {
        (client.api.delete_profile)(
            client.handle,
            &guid_of(interface),
            name.as_ptr(),
            std::ptr::null(),
        )
    };
    if result == ERROR_SUCCESS.0 {
        Ok(())
    } else {
        Err(common_error(
            tr!("wifi-profiles.the-wi-fi-profile-cannot-be-deleted"),
            result,
        ))
    }
}

pub(crate) fn move_profile(
    interface: AdapterId,
    name: &str,
    position: u32,
) -> Result<(), ProfileError> {
    let client = Client::open()?;
    let name = wide(name);
    // SAFETY: The handle is open, the GUID valid and `name` a
    // NUL-terminated string for the call.
    let result = unsafe {
        (client.api.set_profile_position)(
            client.handle,
            &guid_of(interface),
            name.as_ptr(),
            position,
            std::ptr::null(),
        )
    };
    if result == ERROR_SUCCESS.0 {
        Ok(())
    } else {
        Err(common_error(
            tr!("wifi-profiles.the-wi-fi-profile-cannot-be-moved"),
            result,
        ))
    }
}

pub(crate) fn connect(
    interface: AdapterId,
    profile: &str,
    bssid: Option<MacAddress>,
    timeout: Duration,
) -> Result<(), ProfileError> {
    let client = Client::open()?;
    let guid = guid_of(interface);
    let (sender, finished) = mpsc::channel();
    if let Ok(mut waiters) = CONNECT_WAITERS.lock() {
        waiters.push(sender);
    }
    let watching = client.watch_connections();

    let name = wide(profile);
    let mut desired = bssid.map(|bssid| DOT11_BSSID_LIST {
        Header: NDIS_OBJECT_HEADER {
            Type: NDIS_OBJECT_TYPE_DEFAULT as u8,
            Revision: DOT11_BSSID_LIST_REVISION_1 as u8,
            Size: size_of::<DOT11_BSSID_LIST>() as u16,
        },
        uNumOfEntries: 1,
        uTotalNumOfEntries: 1,
        BSSIDs: bssid.bytes(),
    });
    let parameters = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(name.as_ptr()),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: desired
            .as_mut()
            .map_or(std::ptr::null_mut(), std::ptr::from_mut),
        dot11BssType: dot11_BSS_type_infrastructure,
        dwFlags: 0,
    };
    // SAFETY: The handle is open and the GUID valid; the parameters point
    // to the name and the list of addresses, which live until the call
    // returns.
    let result = unsafe {
        (client.api.connect)(
            client.handle,
            &guid,
            &raw const parameters,
            std::ptr::null(),
        )
    };
    if result != ERROR_SUCCESS.0 {
        return Err(common_error(
            tr!("wifi-profiles.windows-does-not-start-the"),
            result,
        ));
    }

    let deadline = Instant::now() + timeout;
    if watching {
        while let Some(rest) = deadline.checked_duration_since(Instant::now()) {
            match finished.recv_timeout(rest) {
                // The end of another attempt, such as the one this one
                // replaced.
                Ok((adapter, name, _)) if adapter != guid.to_u128() || name != profile => {}
                Ok((_, _, reason)) if reason == WLAN_REASON_CODE_SUCCESS => return Ok(()),
                Ok((_, _, reason)) => return Err(ProfileError::Connect(client.reason(reason))),
                Err(_) => break,
            }
        }
    } else {
        std::thread::sleep(timeout);
    }
    // Without a report the state of the adapter decides.
    if client.connected_profile(&guid).as_deref() == Some(profile) {
        Ok(())
    } else {
        Err(ProfileError::TimedOut)
    }
}

pub(crate) fn disconnect(interface: AdapterId, timeout: Duration) -> Result<(), ProfileError> {
    let client = Client::open()?;
    let guid = guid_of(interface);
    // SAFETY: The handle is open and the GUID valid for the call.
    let result = unsafe { (client.api.disconnect)(client.handle, &guid, std::ptr::null()) };
    if result != ERROR_SUCCESS.0 {
        return Err(common_error(
            tr!("wifi-profiles.windows-does-not-disconnect"),
            result,
        ));
    }
    // The call returns before the adapter has left the network.
    let deadline = Instant::now() + timeout;
    while client.connected_profile(&guid).is_some() {
        if Instant::now() >= deadline {
            return Err(ProfileError::Other(
                tr!("wifi-profiles.the-adapter-is-still-connected").to_owned(),
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

pub(crate) fn links() -> Result<Vec<WifiLink>, ProfileError> {
    let client = Client::open()?;
    Ok(client
        .described_interfaces()?
        .into_iter()
        .map(|(guid, description)| {
            let (profile, bssid) = client.connection(&guid).unzip();
            WifiLink {
                id: AdapterId::from_u128(guid.to_u128()),
                description,
                radio: client.radio(&guid),
                profile,
                bssid: bssid.flatten(),
            }
        })
        .collect())
}

pub(crate) fn set_radio(interface: AdapterId, on: bool) -> Result<(), ProfileError> {
    let client = Client::open()?;
    let guid = guid_of(interface);
    let states = client.radio_states(&guid).ok_or(ProfileError::NoAdapter)?;
    let wanted = if on {
        dot11_radio_state_on
    } else {
        dot11_radio_state_off
    };
    for state in states {
        // Windows ignores the hardware state when setting.
        let state = WLAN_PHY_RADIO_STATE {
            dot11SoftwareRadioState: wanted,
            ..state
        };
        // SAFETY: The handle is open and the GUID valid; the data is one
        // WLAN_PHY_RADIO_STATE of the size given, alive for the call.
        let result = unsafe {
            (client.api.set_interface)(
                client.handle,
                &guid,
                wlan_intf_opcode_radio_state,
                size_of::<WLAN_PHY_RADIO_STATE>() as u32,
                (&raw const state).cast(),
                std::ptr::null(),
            )
        };
        if result != ERROR_SUCCESS.0 {
            return Err(common_error(
                tr!("wifi-profiles.the-radio-cannot-be-switched"),
                result,
            ));
        }
    }
    Ok(())
}
