// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! IPv4 configuration of an adapter.
//!
//! DHCP, addresses and default gateways go through the CIM classes
//! `MSFT_NetIPInterface`, `MSFT_NetIPAddress` and `MSFT_NetRoute`, which the
//! NetTCPIP cmdlets use as well. They write the active and the persistent
//! store; the IP Helper functions would change the active store only, which
//! a restart loses. DNS servers go through `GetInterfaceDnsSettings` and
//! `SetInterfaceDnsSettings`, WINS servers through
//! `Win32_NetworkAdapterConfiguration.SetWINSServer` and the registry key of
//! NetBT.

use std::io;
use std::net::Ipv4Addr;

use netmorph_core::adapter::AdapterId;
use netmorph_core::ipv4::{AddressEntry, Gateway, Ipv4Changes, Ipv4State};
use netmorph_i18n::tr;
use serde::Deserialize;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, NO_ERROR, SysAllocStringLen,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RegGetValueW};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::IWbemClassObject;
use windows::core::{Interface as _, PCWSTR};
use wmi::{IWbemClassWrapper, Variant};

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::tcpip::{
    Family, Interface, PERSISTENT_STORE, delete_everywhere, invoke, parse_servers, read_addresses,
    read_dns_servers, read_gateways, read_switches, set_store, set_switches, win32_error,
    write_dns_servers,
};
use super::util::wide;

/// Namespace of `Win32_NetworkAdapterConfiguration`.
const CIMV2: &str = "ROOT\\CIMV2";

/// Destination of a default route.
const DEFAULT_ROUTE: &str = "0.0.0.0/0";

/// Reads the configuration Windows restores after a restart.
pub(crate) fn read(id: AdapterId) -> io::Result<Ipv4State> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    let dhcp = read_switches(&cim, &interface, Family::Ipv4)?.dhcp;
    set_store(&mut cim, PERSISTENT_STORE)?;
    Ok(Ipv4State {
        dhcp,
        addresses: read_addresses(&cim, &interface, Family::Ipv4)?
            .into_iter()
            .map(|(address, prefix_length)| AddressEntry::new(address, prefix_length))
            .collect(),
        gateways: read_gateways(&cim, &interface, Family::Ipv4, DEFAULT_ROUTE)?
            .into_iter()
            .map(|(address, metric)| Gateway { address, metric })
            .collect(),
        dns_servers: read_dns_servers(&interface, Family::Ipv4, Ipv4Addr::UNSPECIFIED)?,
        wins_servers: read_wins_servers(&interface)?,
    })
}

/// Carries out the changes in the order [`Ipv4Changes`] describes.
pub(crate) fn write(id: AdapterId, changes: &Ipv4Changes) -> io::Result<()> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    let ipv4 = interface.of(Family::Ipv4);
    if changes.dhcp == Some(false) {
        set_dhcp(&mut cim, &interface, false)?;
    }
    for gateway in &changes.remove_gateways {
        let condition = format!("{ipv4} AND DestinationPrefix = '{DEFAULT_ROUTE}'");
        delete_everywhere(
            &mut cim,
            "MSFT_NetRoute",
            &condition,
            "NextHop",
            &gateway.address,
        )
        .map_err(|error| context(&tr!("common.removing-gateway", gateway), error))?;
    }
    for address in &changes.remove_addresses {
        delete_everywhere(
            &mut cim,
            "MSFT_NetIPAddress",
            &ipv4,
            "IPAddress",
            &address.address,
        )
        .map_err(|error| context(&tr!("common.removing", address), error))?;
    }
    for address in &changes.add_addresses {
        invoke(
            &cim,
            "MSFT_NetIPAddress",
            "Create",
            &[
                ("InterfaceIndex", interface.index_variant()),
                ("IPAddress", Variant::String(address.address.to_string())),
                ("PrefixLength", Variant::UI1(address.prefix_length)),
            ],
        )
        .map_err(|error| context(&tr!("common.adding", address), error))?;
    }
    for gateway in &changes.add_gateways {
        invoke(
            &cim,
            "MSFT_NetRoute",
            "Create",
            &[
                ("InterfaceIndex", interface.index_variant()),
                (
                    "DestinationPrefix",
                    Variant::String(DEFAULT_ROUTE.to_owned()),
                ),
                ("NextHop", Variant::String(gateway.address.to_string())),
                // uint16 travels as VT_I4, as WMI expects for all integers
                // wider than a byte.
                (
                    "RouteMetric",
                    Variant::I4(i32::from(gateway.metric.unwrap_or(0))),
                ),
            ],
        )
        .map_err(|error| context(&tr!("common.adding-gateway", gateway), error))?;
    }
    if changes.dhcp == Some(true) {
        set_dhcp(&mut cim, &interface, true)?;
    }
    if let Some(servers) = &changes.dns_servers {
        write_dns_servers(&interface, Family::Ipv4, servers)?;
    }
    if let Some(servers) = &changes.wins_servers {
        write_wins_servers(&interface, servers)?;
    }
    Ok(())
}

fn set_dhcp(cim: &mut wmi::WMIConnection, interface: &Interface, enabled: bool) -> io::Result<()> {
    let action = if enabled {
        tr!("ipv4.switching-dhcp-on")
    } else {
        tr!("ipv4.switching-dhcp-off")
    };
    set_switches(cim, interface, Family::Ipv4, &[("Dhcp", enabled)], action)
}

fn read_wins_servers(interface: &Interface) -> io::Result<Vec<Ipv4Addr>> {
    let key = wide(format!(
        "SYSTEM\\CurrentControlSet\\Services\\NetBT\\Parameters\\Interfaces\\Tcpip_{}",
        interface.braced_guid()
    ));
    let value = wide("NameServerList");
    let read = |data: Option<&mut Vec<u16>>, size: &mut u32| {
        let pointer = data.map(|data| data.as_mut_ptr().cast());
        // SAFETY: key and value are NUL-terminated; pointer, if given, has
        // room for size bytes.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_REG_MULTI_SZ,
                None,
                pointer,
                Some(size),
            )
        }
    };
    loop {
        let mut size = 0;
        match read(None, &mut size) {
            ERROR_FILE_NOT_FOUND => return Ok(Vec::new()),
            error if error != NO_ERROR => {
                return Err(context(
                    tr!("ipv4.reading-the-wins-servers"),
                    win32_error(error),
                ));
            }
            _ => {}
        }
        let mut data = vec![0_u16; (size as usize).div_ceil(2)];
        match read(Some(&mut data), &mut size) {
            // The value grew in between.
            ERROR_MORE_DATA => continue,
            error if error != NO_ERROR => {
                return Err(context(
                    tr!("ipv4.reading-the-wins-servers"),
                    win32_error(error),
                ));
            }
            _ => {}
        }
        data.truncate((size as usize) / 2);
        let text = String::from_utf16_lossy(&data);
        return Ok(parse_servers(text.split('\0'), Ipv4Addr::UNSPECIFIED));
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AdapterConfigurationRow {
    #[serde(rename = "__PATH")]
    path: String,
}

fn write_wins_servers(interface: &Interface, servers: &[Ipv4Addr]) -> io::Result<()> {
    let action = tr!("ipv4.setting-the-wins-servers");
    let cim = connect(CIMV2)?;
    let rows: Vec<AdapterConfigurationRow> = cim
        .raw_query(format!(
            "SELECT __PATH FROM Win32_NetworkAdapterConfiguration WHERE SettingID = '{}'",
            interface.braced_guid()
        ))
        .map_err(|error| context(action, cim_error(error)))?;
    let row = rows.first().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            tr!("ipv4.the-adapter-has-no-tcp", action),
        )
    })?;
    let server = |index: usize| {
        servers
            .get(index)
            .map(ToString::to_string)
            .unwrap_or_default()
    };
    let parameters = cim
        .get_object("Win32_NetworkAdapterConfiguration")
        .and_then(|class| class.get_method("SetWINSServer"))
        .map_err(|error| context(action, cim_error(error)))?
        .ok_or_else(|| io::Error::other(tr!("ipv4.setwinsserver-has-no-parameters", action)))?
        .spawn_instance()
        .map_err(|error| context(action, cim_error(error)))?;
    put_string(&parameters, "WINSPrimaryServer", &server(0))
        .and_then(|()| put_string(&parameters, "WINSSecondaryServer", &server(1)))
        .map_err(|error| context(action, error))?;
    let output = cim
        .exec_method(&row.path, "SetWINSServer", Some(&parameters))
        .map_err(|error| context(action, cim_error(error)))?;
    match output.map(|output| output.get_property("ReturnValue")) {
        // 1: done, a restart is needed for it to take effect.
        Some(Ok(Variant::UI4(0 | 1) | Variant::I4(0 | 1))) | None => Ok(()),
        Some(Ok(code)) => Err(io::Error::other(tr!(
            "ipv4.setwinsserver-returned",
            action,
            code = format_args!("{:?}", code)
        ))),
        Some(Err(error)) => Err(context(action, cim_error(error))),
    }
}

/// Sets a string property, the empty string included.
///
/// `put_property` of `wmi` turns an empty string into a NULL BSTR, which
/// WMI refuses (`WBEM_E_OUT_OF_MEMORY`). `SetWINSServer` needs empty strings
/// to remove servers and refuses NULL with 68 (invalid input).
fn put_string(object: &IWbemClassWrapper, name: &str, value: &str) -> io::Result<()> {
    let text: Vec<u16> = value.encode_utf16().collect();
    // SAFETY: text is valid for the call; with a slice the function always
    // allocates, also for length 0.
    let text = unsafe { SysAllocStringLen(Some(&text)) };
    if text.is_empty() && !value.is_empty() {
        return Err(io::Error::from(io::ErrorKind::OutOfMemory));
    }
    let value = VARIANT::from(text);
    let name = wide(name);
    // SAFETY: name is NUL-terminated and value a valid VARIANT, both live
    // for the call. Type 0 lets WMI use the type of the property.
    unsafe { class_object(object).Put(PCWSTR(name.as_ptr()), 0, &value, 0) }
        .map_err(super::util::io_error)
}

/// The COM object of `object` as a type of the `windows` version of this
/// crate. `wmi` accepts several versions of `windows`, so the type of its
/// field `inner` may come from another one.
fn class_object(object: &IWbemClassWrapper) -> IWbemClassObject {
    // A COM interface is a single pointer in every version of `windows`.
    assert_eq!(
        size_of_val(&object.inner),
        size_of::<*mut std::ffi::c_void>()
    );
    // SAFETY: inner is an IWbemClassObject, a non-null COM pointer of the
    // size checked above. The copy does not own a reference; clone adds one
    // before the borrow ends.
    unsafe {
        let raw: *mut std::ffi::c_void = std::mem::transmute_copy(&object.inner);
        IWbemClassObject::from_raw_borrowed(&raw)
            .expect("the COM object of wmi is not null")
            .clone()
    }
}
