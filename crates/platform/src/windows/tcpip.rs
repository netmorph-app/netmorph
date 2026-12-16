// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the IPv4 and the IPv6 configuration of an adapter share: the
//! adapter as the interfaces name it, the stores and methods of the CIM
//! classes `MSFT_NetIPInterface`, `MSFT_NetIPAddress` and `MSFT_NetRoute`,
//! and the DNS servers of IP Helper.

use std::fmt::Display;
use std::io;
use std::str::FromStr;

use netmorph_i18n::tr;
use serde::Deserialize;
use windows::Win32::Foundation::{NO_ERROR, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    ConvertInterfaceGuidToLuid, ConvertInterfaceLuidToIndex, DNS_INTERFACE_SETTINGS,
    DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_IPV6, DNS_SETTING_NAMESERVER,
    FreeInterfaceDnsSettings, GetInterfaceDnsSettings, SetInterfaceDnsSettings,
};
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::core::{GUID, PWSTR};
use wmi::{IWbemClassWrapper, Variant, WMIConnection, WMIError};

use netmorph_core::adapter::AdapterId;

use super::cim::{WBEM_E_NOT_FOUND, call, cim_error, context};
use super::util::wide;

/// `PrefixOrigin` of an address entered by hand.
pub(super) const PREFIX_ORIGIN_MANUAL: u32 = 1;

/// Context value that selects the store of the NetTCPIP classes.
const POLICY_STORE: &str = "PolicyStore";

/// Store Windows restores after a restart.
pub(super) const PERSISTENT_STORE: &str = "PersistentStore";

/// Store of the running configuration.
pub(super) const ACTIVE_STORE: &str = "ActiveStore";

/// An address family as the CIM classes number it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    Ipv4,
    Ipv6,
}

impl Family {
    /// `AddressFamily` in the CIM classes.
    fn number(self) -> u32 {
        match self {
            Self::Ipv4 => 2,
            Self::Ipv6 => 23,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Ipv4 => "IPv4",
            Self::Ipv6 => "IPv6",
        }
    }
}

/// The adapter as the different interfaces name it.
pub(super) struct Interface {
    pub(super) guid: GUID,
    pub(super) index: u32,
}

impl Interface {
    pub(super) fn new(id: AdapterId) -> io::Result<Self> {
        let guid = GUID::from_u128(id.as_u128());
        let mut luid = NET_LUID_LH::default();
        // SAFETY: guid and luid are valid for the call.
        win32(unsafe { ConvertInterfaceGuidToLuid(&guid, &mut luid) })
            .map_err(|error| context(tr!("tcpip.finding-the-adapter"), error))?;
        let mut index = 0;
        // SAFETY: luid was filled above, index is writable.
        win32(unsafe { ConvertInterfaceLuidToIndex(&luid, &mut index) })
            .map_err(|error| context(tr!("tcpip.finding-the-adapter"), error))?;
        Ok(Self { guid, index })
    }

    /// The GUID as Windows writes it in the registry and in CIM:
    /// `{1A2B3C4D-0000-4000-8000-000000000079}`.
    pub(super) fn braced_guid(&self) -> String {
        format!("{{{:?}}}", self.guid)
    }

    /// WQL condition for the entries of the adapter in one family.
    pub(super) fn of(&self, family: Family) -> String {
        format!(
            "InterfaceIndex = {} AND AddressFamily = {}",
            self.index,
            family.number()
        )
    }

    /// The index for a method call; uint32 travels as VT_I4, as WMI
    /// expects.
    pub(super) fn index_variant(&self) -> Variant {
        Variant::I4(self.index.cast_signed())
    }
}

/// Selects the store the following queries read.
pub(super) fn set_store(cim: &mut WMIConnection, store: &str) -> io::Result<()> {
    let context = cim.ctx();
    context.delete_all().map_err(cim_error)?;
    context.set_value(POLICY_STORE, store).map_err(cim_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct IpInterfaceRow {
    dhcp: Option<u32>,
    router_discovery: Option<u32>,
}

/// Switches of the IP interface of one family in the active store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Switches {
    /// `Dhcp` is enabled.
    pub(super) dhcp: bool,
    /// `RouterDiscovery` is enabled or controlled by DHCP.
    pub(super) router_discovery: bool,
}

/// Reads `Dhcp` and `RouterDiscovery` of the IP interface of the family.
pub(super) fn read_switches(
    cim: &WMIConnection,
    interface: &Interface,
    family: Family,
) -> io::Result<Switches> {
    let rows: Vec<IpInterfaceRow> = cim
        .raw_query(format!(
            "SELECT Dhcp, RouterDiscovery FROM MSFT_NetIPInterface WHERE {}",
            interface.of(family)
        ))
        .map_err(|error| context(tr!("tcpip.reading-the-interface"), cim_error(error)))?;
    match rows.first() {
        Some(row) => Ok(Switches {
            dhcp: row.dhcp == Some(1),
            router_discovery: row.router_discovery.is_some_and(|value| value != 0),
        }),
        None => Err(no_interface(family)),
    }
}

pub(super) fn no_interface(family: Family) -> io::Error {
    let name = family.name();
    io::Error::new(
        io::ErrorKind::NotFound,
        tr!("tcpip.the-adapter-has-no-interface", name),
    )
}

/// Sets switches of the IP interface of the family, such as
/// `("Dhcp", true)`, in the active and in the persistent store, see
/// [`set_properties`].
pub(super) fn set_switches(
    cim: &mut WMIConnection,
    interface: &Interface,
    family: Family,
    switches: &[(&str, bool)],
    action: &str,
) -> io::Result<()> {
    // uint8 travels as VT_UI1.
    let properties: Vec<(&str, Variant)> = switches
        .iter()
        .map(|&(name, enabled)| (name, Variant::UI1(u8::from(enabled))))
        .collect();
    set_properties(cim, interface, family, &properties, action)
}

/// Sets properties of the IP interface of the family in the active and in
/// the persistent store.
///
/// A `PutInstance` without store changes `RouterDiscovery` in the active
/// store only, which restarting the adapter undoes; so each store gets its
/// own. The context of the connection is cleared afterwards.
pub(super) fn set_properties(
    cim: &mut WMIConnection,
    interface: &Interface,
    family: Family,
    properties: &[(&str, Variant)],
    action: &str,
) -> io::Result<()> {
    let query = format!(
        "SELECT * FROM MSFT_NetIPInterface WHERE {}",
        interface.of(family)
    );
    for store in [ACTIVE_STORE, PERSISTENT_STORE] {
        set_store(cim, store).map_err(|error| context(action, error))?;
        let instance = cim
            .exec_query(query.as_str())
            .map_err(cim_error)
            .and_then(|mut rows| {
                rows.next()
                    .ok_or_else(|| no_interface(family))?
                    .map_err(cim_error)
            })
            .map_err(|error| context(action, error))?;
        for (name, value) in properties {
            instance
                .put_property(name, value.clone())
                .map_err(|error| context(action, cim_error(error)))?;
        }
        cim.put_instance(&instance)
            .map_err(|error| context(action, cim_error(error)))?;
    }
    cim.ctx().delete_all().map_err(cim_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AddressRow {
    #[serde(rename = "IPAddress")]
    ip_address: Option<String>,
    prefix_length: Option<u32>,
    prefix_origin: Option<u32>,
}

/// The addresses of the family entered by hand, in the store selected.
pub(super) fn read_addresses<A: FromStr>(
    cim: &WMIConnection,
    interface: &Interface,
    family: Family,
) -> io::Result<Vec<(A, u8)>> {
    let rows: Vec<AddressRow> = cim
        .raw_query(format!(
            "SELECT IPAddress, PrefixLength, PrefixOrigin FROM MSFT_NetIPAddress WHERE {}",
            interface.of(family)
        ))
        .map_err(|error| context(tr!("tcpip.reading-the-addresses"), cim_error(error)))?;
    Ok(rows
        .into_iter()
        .filter(|row| row.prefix_origin == Some(PREFIX_ORIGIN_MANUAL))
        .filter_map(|row| {
            let address = parse_address(&row.ip_address?)?;
            let prefix_length = u8::try_from(row.prefix_length?).ok()?;
            Some((address, prefix_length))
        })
        .collect())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RouteRow {
    next_hop: Option<String>,
    route_metric: Option<u32>,
}

/// The default routes of the family with their route metric, 0 as None, in
/// the store selected.
pub(super) fn read_gateways<A: FromStr>(
    cim: &WMIConnection,
    interface: &Interface,
    family: Family,
    default_route: &str,
) -> io::Result<Vec<(A, Option<u16>)>> {
    let rows: Vec<RouteRow> = cim
        .raw_query(format!(
            "SELECT NextHop, RouteMetric FROM MSFT_NetRoute WHERE {} AND DestinationPrefix = '{default_route}'",
            interface.of(family)
        ))
        .map_err(|error| context(tr!("tcpip.reading-the-gateways"), cim_error(error)))?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let address = parse_address(&row.next_hop?)?;
            let metric = row
                .route_metric
                .and_then(|metric| u16::try_from(metric).ok())
                .filter(|&metric| metric != 0);
            Some((address, metric))
        })
        .collect())
}

/// An address as CIM writes it; a zone such as `%12` after a link-local
/// IPv6 address is left out.
pub(super) fn parse_address<A: FromStr>(text: &str) -> Option<A> {
    text.split('%').next()?.parse().ok()
}

/// Deletes the instances of the class that match the condition and whose
/// address property is `address`, from the active and the persistent store.
///
/// Addresses are compared after parsing, because CIM may write them
/// differently, e.g. with a zone. Deleting in one store usually deletes in
/// both; the second pass finds entries that exist in one store only. The
/// context of the connection is cleared afterwards.
pub(super) fn delete_everywhere<A: FromStr + PartialEq>(
    cim: &mut WMIConnection,
    class: &str,
    condition: &str,
    property: &str,
    address: &A,
) -> io::Result<()> {
    delete_where(cim, class, condition, |row| {
        Ok(string_property(row, property)?
            .and_then(|text| parse_address::<A>(&text))
            .as_ref()
            == Some(address))
    })
}

/// A string property of a row; None if it is null.
pub(super) fn string_property(
    row: &IWbemClassWrapper,
    property: &str,
) -> io::Result<Option<String>> {
    match row.get_property(property).map_err(cim_error)? {
        Variant::String(text) => Ok(Some(text)),
        _ => Ok(None),
    }
}

/// Deletes the instances of the class that match the condition and for
/// which `matches` holds, from the active and the persistent store. The
/// context of the connection is cleared afterwards.
pub(super) fn delete_where(
    cim: &mut WMIConnection,
    class: &str,
    condition: &str,
    matches: impl Fn(&IWbemClassWrapper) -> io::Result<bool>,
) -> io::Result<()> {
    for store in [ACTIVE_STORE, PERSISTENT_STORE] {
        set_store(cim, store)?;
        let mut paths = Vec::new();
        for row in cim
            .exec_query(format!("SELECT * FROM {class} WHERE {condition}"))
            .map_err(cim_error)?
        {
            let row = row.map_err(cim_error)?;
            if matches(&row)? {
                paths.push(row.path().map_err(cim_error)?);
            }
        }
        for path in paths {
            match cim.delete_instance(&path) {
                Err(WMIError::HResultError { hres }) if hres == WBEM_E_NOT_FOUND => {}
                result => result.map_err(cim_error)?,
            }
        }
    }
    cim.ctx().delete_all().map_err(cim_error)
}

/// Calls a static method of a class and checks its return value.
pub(super) fn invoke(
    cim: &WMIConnection,
    class: &str,
    method: &str,
    arguments: &[(&str, Variant)],
) -> io::Result<()> {
    match call(cim, class, class, method, arguments)? {
        0 => Ok(()),
        code => Err(io::Error::other(tr!("tcpip.returned", class, method, code))),
    }
}

/// The `Flags` that select the family in `DNS_INTERFACE_SETTINGS`.
fn dns_family_flag(family: Family) -> u64 {
    match family {
        Family::Ipv4 => 0,
        Family::Ipv6 => u64::from(DNS_SETTING_IPV6),
    }
}

/// The static DNS servers of the family in order. An entry that is no
/// address of the family becomes `invalid`, which no setting contains, so
/// that the list is rewritten.
pub(super) fn read_dns_servers<A: FromStr + Copy>(
    interface: &Interface,
    family: Family,
    invalid: A,
) -> io::Result<Vec<A>> {
    let list = read_interface_dns(interface, dns_family_flag(family), |settings| {
        // SAFETY: the string belongs to the settings, which are valid
        // during the call.
        unsafe { owned_string(settings.NameServer) }
    })
    .map_err(|error| context(tr!("tcpip.reading-the-dns-servers"), error))?;
    Ok(parse_servers(list.split([',', ' ']), invalid))
}

/// Reads the DNS settings of the adapter with `GetInterfaceDnsSettings` and
/// passes them to `read`; the strings they point to are freed afterwards.
pub(super) fn read_interface_dns<T>(
    interface: &Interface,
    flags: u64,
    read: impl FnOnce(&DNS_INTERFACE_SETTINGS) -> T,
) -> io::Result<T> {
    let mut settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: flags,
        ..Default::default()
    };
    // SAFETY: settings is a valid version 1 structure; on success the system
    // allocates its strings, which are freed below.
    win32(unsafe { GetInterfaceDnsSettings(interface.guid, &mut settings) })?;
    let value = read(&settings);
    // SAFETY: settings was filled by GetInterfaceDnsSettings and is freed
    // once; its pointers are not used afterwards.
    unsafe { FreeInterfaceDnsSettings(&mut settings) };
    Ok(value)
}

/// The text of a string the system allocated; empty for a null pointer.
///
/// # Safety
///
/// A non-null `text` must point to a NUL-terminated wide string that stays
/// valid during the call.
pub(super) unsafe fn owned_string(text: PWSTR) -> String {
    if text.is_null() {
        String::new()
    } else {
        // SAFETY: the caller guarantees a valid NUL-terminated string.
        unsafe { text.to_string() }.unwrap_or_default()
    }
}

/// Sets the static DNS servers of the family; an empty list removes them.
pub(super) fn write_dns_servers<A: Display>(
    interface: &Interface,
    family: Family,
    servers: &[A],
) -> io::Result<()> {
    let list = servers
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut list = wide(list);
    let settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: u64::from(DNS_SETTING_NAMESERVER) | dns_family_flag(family),
        NameServer: PWSTR(list.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: settings is a valid version 1 structure whose NameServer points
    // to a NUL-terminated string that outlives the call. An empty list
    // removes the static servers.
    win32(unsafe { SetInterfaceDnsSettings(interface.guid, &settings) })
        .map_err(|error| context(tr!("tcpip.setting-the-dns-servers"), error))
}

/// The addresses of a server list; an entry that is no address becomes
/// `invalid`.
pub(super) fn parse_servers<'a, A: FromStr + Copy>(
    entries: impl Iterator<Item = &'a str>,
    invalid: A,
) -> Vec<A> {
    entries
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| entry.parse().unwrap_or(invalid))
        .collect()
}

pub(super) fn win32(error: WIN32_ERROR) -> io::Result<()> {
    if error == NO_ERROR {
        Ok(())
    } else {
        Err(win32_error(error))
    }
}

pub(super) fn win32_error(error: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(error.0.cast_signed())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    #[test]
    fn server_lists_are_read_leniently() {
        assert_eq!(
            parse_servers(
                "192.168.0.1,10.0.0.1 ".split([',', ' ']),
                Ipv4Addr::UNSPECIFIED
            ),
            [Ipv4Addr::new(192, 168, 0, 1), Ipv4Addr::new(10, 0, 0, 1)]
        );
        assert_eq!(
            parse_servers("".split(','), Ipv4Addr::UNSPECIFIED),
            Vec::<Ipv4Addr>::new()
        );
        assert_eq!(
            parse_servers("\0fe80::1\0".split('\0'), Ipv4Addr::UNSPECIFIED),
            [Ipv4Addr::UNSPECIFIED]
        );
        assert_eq!(
            parse_servers("fd00::53,192.168.0.1".split(','), Ipv6Addr::UNSPECIFIED),
            [
                Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 0x53),
                Ipv6Addr::UNSPECIFIED
            ]
        );
    }

    #[test]
    fn addresses_lose_their_zone() {
        assert_eq!(
            parse_address::<Ipv6Addr>("fe80::10%27"),
            Some(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x10))
        );
        assert_eq!(
            parse_address::<Ipv4Addr>("192.168.0.1"),
            Some(Ipv4Addr::new(192, 168, 0, 1))
        );
        assert_eq!(parse_address::<Ipv6Addr>("x"), None);
    }
}
