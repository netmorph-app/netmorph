// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Network adapters from the CIM class `MSFT_NetAdapter`, changes from
//! `NotifyIpInterfaceChange` of the IP Helper API.

use std::ffi::c_void;
use std::io;
use std::sync::mpsc::Sender;

use netmorph_core::adapter::{AdapterStatus, AdapterTraits, MacAddress, NetworkAdapter, classify};
use netmorph_i18n::tr;
use serde::Deserialize;
use windows::Win32::Foundation::{HANDLE, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange,
};
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use wmi::WMIConnection;

/// Namespace of the network CIM classes.
const NAMESPACE: &str = "ROOT\\StandardCimv2";

/// The properties of `MSFT_NetAdapter` netmorph reads. The plain
/// enumeration leaves out hidden adapters, as `Get-NetAdapter` does.
#[derive(Debug, Deserialize)]
#[serde(rename = "MSFT_NetAdapter", rename_all = "PascalCase")]
struct CimNetAdapter {
    interface_guid: Option<String>,
    name: Option<String>,
    interface_description: Option<String>,
    network_addresses: Option<Vec<String>>,
    permanent_address: Option<String>,
    interface_admin_status: Option<u32>,
    interface_operational_status: Option<u32>,
    interface_type: Option<u32>,
    ndis_physical_medium: Option<u32>,
    #[serde(rename = "Virtual")]
    is_virtual: Option<bool>,
    hardware_interface: Option<bool>,
    #[serde(rename = "ComponentID")]
    component_id: Option<String>,
}

pub(crate) fn list() -> io::Result<Vec<NetworkAdapter>> {
    let connection = WMIConnection::with_namespace_path(NAMESPACE).map_err(wmi_error)?;
    let rows: Vec<CimNetAdapter> = connection.query().map_err(wmi_error)?;
    Ok(rows.into_iter().filter_map(convert).collect())
}

fn wmi_error(error: wmi::WMIError) -> io::Error {
    io::Error::other(tr!("adapters.reading-the-network-adapters-failed", error))
}

/// The adapter, or `None` without a usable interface GUID or name.
fn convert(row: CimNetAdapter) -> Option<NetworkAdapter> {
    let id = row.interface_guid?.parse().ok()?;
    let name = row.name.filter(|name| !name.is_empty())?;
    let description = row.interface_description.unwrap_or_default();
    let kind = classify(&AdapterTraits {
        interface_type: row.interface_type.unwrap_or_default(),
        physical_medium: row.ndis_physical_medium.unwrap_or_default(),
        is_virtual: row.is_virtual.unwrap_or_default(),
        hardware: row.hardware_interface.unwrap_or_default(),
        description: &description,
        component_id: row.component_id.as_deref().unwrap_or_default(),
    });
    let status = AdapterStatus::from_interface_status(
        row.interface_admin_status.unwrap_or_default(),
        row.interface_operational_status.unwrap_or_default(),
    );
    let permanent_mac_address = row.permanent_address.as_deref().and_then(mac_address);
    // The first network address is the current one; it differs from the
    // permanent address if the address was changed in the driver.
    let mac_address = row
        .network_addresses
        .as_deref()
        .and_then(<[String]>::first)
        .and_then(|address| mac_address(address))
        .or(permanent_mac_address);
    Some(NetworkAdapter {
        id,
        name,
        description,
        kind,
        status,
        mac_address,
        permanent_mac_address,
    })
}

/// A MAC address as CIM writes it (`001122334455`); none for other lengths
/// and for the all-zero address.
fn mac_address(text: &str) -> Option<MacAddress> {
    text.parse::<MacAddress>()
        .ok()
        .filter(|address| !address.is_zero())
}

/// Registration with `NotifyIpInterfaceChange`. Dropping it cancels the
/// registration and frees the sender.
#[derive(Debug)]
pub(crate) struct Subscription {
    handle: HANDLE,
    sender: *mut Sender<()>,
}

// SAFETY: The handle is only passed to CancelMibChangeNotify2, which may be
// called from any thread. The sender behind the pointer is Send and Sync;
// it is only read by callbacks until the registration ends and freed once.
unsafe impl Send for Subscription {}

pub(crate) fn subscribe(sender: Sender<()>) -> io::Result<Subscription> {
    let sender = Box::into_raw(Box::new(sender));
    let mut handle = HANDLE::default();
    // SAFETY: The callback matches PIPINTERFACE_CHANGE_CALLBACK. The context
    // pointer stays valid until Subscription::drop has cancelled the
    // registration; handle receives the registration.
    let result = unsafe {
        NotifyIpInterfaceChange(
            AF_UNSPEC,
            Some(interface_changed),
            Some(sender.cast_const().cast::<c_void>()),
            false,
            &mut handle,
        )
    };
    if result != NO_ERROR {
        // SAFETY: Registration failed, no callback holds the pointer; it
        // came from Box::into_raw above and is freed once.
        drop(unsafe { Box::from_raw(sender) });
        return Err(io::Error::from_raw_os_error(result.0.cast_signed()));
    }
    Ok(Subscription { handle, sender })
}

/// Called by the system on a thread of its own for every change of an IP
/// interface: added, removed, connected, disconnected, changed.
unsafe extern "system" fn interface_changed(
    context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _notification: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: The context is the sender boxed in subscribe. It lives until
    // CancelMibChangeNotify2 has returned, which waits for running callbacks.
    let sender = unsafe { &*context.cast::<Sender<()>>() };
    // The receiver is gone only while the watch ends.
    let _ = sender.send(());
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: The handle came from NotifyIpInterfaceChange and is
        // cancelled once. The call returns after running callbacks ended.
        let result = unsafe { CancelMibChangeNotify2(self.handle) };
        if result == NO_ERROR {
            // SAFETY: No callback can run any more; the pointer came from
            // Box::into_raw in subscribe and is freed once.
            drop(unsafe { Box::from_raw(self.sender) });
        }
        // Otherwise the sender is leaked rather than freed while the system
        // might still call back with it.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::AdapterKind;

    fn row() -> CimNetAdapter {
        CimNetAdapter {
            interface_guid: Some("{1A2B3C4D-0000-4000-8000-000000000079}".to_owned()),
            name: Some("Ethernet 5".to_owned()),
            interface_description: Some("USB Ethernet Adapter #3".to_owned()),
            network_addresses: Some(vec!["02005E005301".to_owned()]),
            permanent_address: Some("00005E005301".to_owned()),
            interface_admin_status: Some(1),
            interface_operational_status: Some(2),
            interface_type: Some(6),
            ndis_physical_medium: Some(14),
            is_virtual: Some(false),
            hardware_interface: Some(true),
            component_id: Some("USB\\VID_FFFF&PID_0001&REV_0001".to_owned()),
        }
    }

    #[test]
    fn cim_row_is_converted() {
        let adapter = convert(row()).unwrap();
        assert_eq!(
            adapter.id.to_string(),
            "1a2b3c4d-0000-4000-8000-000000000079"
        );
        assert_eq!(adapter.name, "Ethernet 5");
        assert_eq!(adapter.kind, AdapterKind::Lan);
        assert_eq!(adapter.status, AdapterStatus::Disconnected);
        assert_eq!(
            adapter.mac_address.unwrap().to_string(),
            "02-00-5E-00-53-01"
        );
        assert_eq!(
            adapter.permanent_mac_address.unwrap().to_string(),
            "00-00-5E-00-53-01"
        );
    }

    #[test]
    fn missing_values_are_tolerated() {
        let adapter = convert(CimNetAdapter {
            network_addresses: None,
            permanent_address: Some("000000000000".to_owned()),
            interface_description: None,
            ..row()
        })
        .unwrap();
        assert_eq!(adapter.mac_address, None);
        assert_eq!(adapter.permanent_mac_address, None);
        assert_eq!(adapter.description, "");

        let without_current = convert(CimNetAdapter {
            network_addresses: Some(Vec::new()),
            ..row()
        })
        .unwrap();
        assert_eq!(
            without_current.mac_address,
            without_current.permanent_mac_address
        );

        assert!(
            convert(CimNetAdapter {
                name: None,
                ..row()
            })
            .is_none()
        );
        assert!(
            convert(CimNetAdapter {
                interface_guid: Some("x".to_owned()),
                ..row()
            })
            .is_none()
        );
    }
}
