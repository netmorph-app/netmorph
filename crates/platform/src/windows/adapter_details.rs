// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Details of the adapters: IDs, link and driver from the CIM class
//! `MSFT_NetAdapter`, the IP configuration in effect from
//! `GetAdaptersAddresses`, the DHCP server, the lease and the WINS servers
//! of IPv4 from `GetAdaptersInfo`, driver settings and bindings from their
//! setting data classes. Nothing of it needs administrator rights.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use netmorph_core::adapter::{AdapterId, NetworkAdapter};
use netmorph_core::adapter_details::{
    AdapterDetails, AddressOrigin, DriverInfo, InterfaceIds, IpDetails, Link,
};
use netmorph_core::addresses::is_link_local_v6;
use netmorph_i18n::tr;
use serde::Deserialize;
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, NO_ERROR, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersInfo, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_DHCP_ENABLED, IP_ADAPTER_INFO,
    IP_ADDR_STRING,
};
use windows::Win32::Networking::WinSock::{
    IpPrefixOriginDhcp, IpPrefixOriginManual, IpPrefixOriginRouterAdvertisement, NL_PREFIX_ORIGIN,
};

use super::addresses::{adapter_id, socket_address, walk};
use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::{bindings, driver};

/// What `MSFT_NetAdapter` tells beyond the adapter list.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DetailRow {
    interface_guid: Option<String>,
    interface_index: Option<u32>,
    net_luid: Option<u64>,
    interface_name: Option<String>,
    #[serde(rename = "PnPDeviceID")]
    pnp_device_id: Option<String>,
    #[serde(rename = "ComponentID")]
    component_id: Option<String>,
    mtu_size: Option<u32>,
    transmit_link_speed: Option<u64>,
    receive_link_speed: Option<u64>,
    driver_description: Option<String>,
    driver_provider: Option<String>,
    driver_version_string: Option<String>,
    driver_date: Option<String>,
    driver_name: Option<String>,
    driver_major_ndis_version: Option<u8>,
    driver_minor_ndis_version: Option<u8>,
}

const QUERY: &str = "SELECT InterfaceGuid, InterfaceIndex, NetLuid, InterfaceName, PnPDeviceID, \
     ComponentID, MtuSize, TransmitLinkSpeed, ReceiveLinkSpeed, DriverDescription, \
     DriverProvider, DriverVersionString, DriverDate, DriverName, DriverMajorNdisVersion, \
     DriverMinorNdisVersion FROM MSFT_NetAdapter";

pub(crate) fn read(adapters: Vec<NetworkAdapter>) -> io::Result<Vec<AdapterDetails>> {
    let cim = connect(STANDARD_CIMV2)?;
    let rows: Vec<DetailRow> = cim.raw_query(QUERY).map_err(|error| {
        context(
            tr!("adapter-details.reading-the-adapter-details"),
            cim_error(error),
        )
    })?;
    let mut rows: HashMap<AdapterId, DetailRow> = rows
        .into_iter()
        .filter_map(|row| Some((row.interface_guid.as_deref()?.parse().ok()?, row)))
        .collect();
    drop(cim);

    let ip = ip_details().map_err(|error| error.to_string());
    let mut settings = driver::read_all()
        .map(group)
        .map_err(|error| error.to_string());
    let mut bound = bindings::read_all()
        .map(group)
        .map_err(|error| error.to_string());

    Ok(adapters
        .into_iter()
        .map(|adapter| {
            let id = adapter.id;
            let row = rows.remove(&id).unwrap_or_default();
            let (ids, link, driver) = row.split();
            AdapterDetails {
                adapter,
                ids,
                link,
                driver,
                ip: ip
                    .as_ref()
                    .map(|ip| ip.get(&id).cloned())
                    .map_err(Clone::clone),
                driver_settings: take(&mut settings, id),
                bindings: take(&mut bound, id),
            }
        })
        .collect())
}

/// The values of one adapter out of those of all, or the error of reading
/// them.
fn take<T>(
    all: &mut Result<HashMap<AdapterId, Vec<T>>, String>,
    id: AdapterId,
) -> Result<Vec<T>, String> {
    match all {
        Ok(all) => Ok(all.remove(&id).unwrap_or_default()),
        Err(error) => Err(error.clone()),
    }
}

/// The values by adapter, in the order they were read.
fn group<T>(values: Vec<(AdapterId, T)>) -> HashMap<AdapterId, Vec<T>> {
    let mut groups: HashMap<AdapterId, Vec<T>> = HashMap::new();
    for (adapter, value) in values {
        groups.entry(adapter).or_default().push(value);
    }
    groups
}

impl DetailRow {
    fn split(self) -> (InterfaceIds, Link, DriverInfo) {
        let text = |value: Option<String>| value.unwrap_or_default().trim().to_owned();
        (
            InterfaceIds {
                index: self.interface_index,
                luid: self.net_luid,
                interface_name: text(self.interface_name),
                device_id: text(self.pnp_device_id),
                component_id: text(self.component_id),
            },
            Link {
                transmit_speed: self.transmit_link_speed,
                receive_speed: self.receive_link_speed,
                mtu: self.mtu_size.filter(|mtu| *mtu > 0),
            },
            DriverInfo {
                description: text(self.driver_description),
                provider: text(self.driver_provider),
                version: text(self.driver_version_string),
                date: text(self.driver_date),
                file: text(self.driver_name),
                ndis_version: self
                    .driver_major_ndis_version
                    .filter(|major| *major > 0)
                    .map(|major| (major, self.driver_minor_ndis_version.unwrap_or(0))),
            },
        )
    }
}

/// The IP configuration in effect of every adapter with an IP interface.
fn ip_details() -> io::Result<HashMap<AdapterId, IpDetails>> {
    let mut leases = ipv4_leases()?;
    Ok(walk(|adapter| {
        let id = adapter_id(adapter)?;
        let mut details = convert(adapter);
        if let Some(lease) = leases.remove(&id) {
            details.dhcp_server = lease.server;
            details.lease_obtained = lease.obtained;
            details.lease_expires = lease.expires;
            details.wins_servers = lease.wins_servers;
        }
        Some((id, details))
    })?
    .into_iter()
    .flatten()
    .collect())
}

fn convert(adapter: &IP_ADAPTER_ADDRESSES_LH) -> IpDetails {
    // SAFETY: Both members of the union are a u32 of flags.
    let flags = unsafe { adapter.Anonymous2.Flags };
    let mut details = IpDetails {
        dhcp: flags & IP_ADAPTER_DHCP_ENABLED != 0,
        // SAFETY: DnsSuffix is a NUL-terminated string in the buffer of the
        // list, or null.
        dns_suffix: (!adapter.DnsSuffix.is_null())
            .then(|| unsafe { adapter.DnsSuffix.to_string() }.ok())
            .flatten()
            .unwrap_or_default(),
        ..IpDetails::default()
    };
    let mut unicast = adapter.FirstUnicastAddress;
    while !unicast.is_null() {
        // SAFETY: A list entry in the buffer, linked by the system.
        let entry = unsafe { &*unicast };
        match socket_address(&entry.Address) {
            Some(IpAddr::V4(address)) => details.ipv4.push((address, entry.OnLinkPrefixLength)),
            Some(IpAddr::V6(address)) => {
                let origin = if is_link_local_v6(&address) {
                    AddressOrigin::LinkLocal
                } else {
                    origin(entry.PrefixOrigin)
                };
                details
                    .ipv6
                    .push((address, entry.OnLinkPrefixLength, origin));
            }
            None => {}
        }
        unicast = entry.Next;
    }
    let mut gateway = adapter.FirstGatewayAddress;
    while !gateway.is_null() {
        // SAFETY: A list entry in the buffer, linked by the system.
        let entry = unsafe { &*gateway };
        details.gateways.extend(socket_address(&entry.Address));
        gateway = entry.Next;
    }
    let mut dns = adapter.FirstDnsServerAddress;
    while !dns.is_null() {
        // SAFETY: A list entry in the buffer, linked by the system.
        let entry = unsafe { &*dns };
        details.dns_servers.extend(socket_address(&entry.Address));
        dns = entry.Next;
    }
    if let Some(IpAddr::V6(server)) = socket_address(&adapter.Dhcpv6Server) {
        details.dhcpv6_server = Some(server);
    }
    let duid_length = usize::try_from(adapter.Dhcpv6ClientDuidLength)
        .unwrap_or(0)
        .min(adapter.Dhcpv6ClientDuid.len());
    if duid_length > 0 {
        details.dhcpv6_duid = adapter.Dhcpv6ClientDuid[..duid_length].to_vec();
        details.dhcpv6_iaid = Some(adapter.Dhcpv6Iaid);
    }
    details
}

fn origin(origin: NL_PREFIX_ORIGIN) -> AddressOrigin {
    #[allow(non_upper_case_globals)]
    match origin {
        IpPrefixOriginManual => AddressOrigin::Manual,
        IpPrefixOriginDhcp => AddressOrigin::Dhcp,
        IpPrefixOriginRouterAdvertisement => AddressOrigin::RouterAdvertisement,
        _ => AddressOrigin::Other,
    }
}

/// What `GetAdaptersInfo` tells about IPv4 that `GetAdaptersAddresses`
/// does not: when the lease was obtained.
#[derive(Debug, Default, PartialEq, Eq)]
struct Lease {
    server: Option<Ipv4Addr>,
    obtained: Option<SystemTime>,
    expires: Option<SystemTime>,
    wins_servers: Vec<Ipv4Addr>,
}

/// DHCP server, lease and WINS servers of the adapters with IPv4.
fn ipv4_leases() -> io::Result<HashMap<AdapterId, Lease>> {
    let mut size = 0_u32;
    // u64 elements keep the buffer aligned for IP_ADAPTER_INFO.
    let mut buffer: Vec<u64> = Vec::new();
    loop {
        let pointer = (!buffer.is_empty()).then(|| buffer.as_mut_ptr().cast::<IP_ADAPTER_INFO>());
        // SAFETY: The buffer has room for `size` bytes and is aligned for
        // the structure, or no buffer is passed with a size of 0; `size` is
        // a valid pointer that receives the size needed.
        let result = WIN32_ERROR(unsafe { GetAdaptersInfo(pointer, &raw mut size) });
        match result {
            NO_ERROR if !buffer.is_empty() => break,
            // No adapter has IPv4.
            NO_ERROR | ERROR_NO_DATA => return Ok(HashMap::new()),
            // The first call asks for the size; later the list grew.
            ERROR_BUFFER_OVERFLOW => buffer = vec![0; (size as usize).div_ceil(8)],
            error => return Err(io::Error::from_raw_os_error(error.0.cast_signed())),
        }
    }

    let mut leases = HashMap::new();
    let mut entry = buffer.as_ptr().cast::<IP_ADAPTER_INFO>();
    while !entry.is_null() {
        // SAFETY: `entry` points into the buffer filled above: the first
        // entry or the `Next` of a previous one, both set by the system.
        let adapter = unsafe { &*entry };
        if let Ok(id) = c_text(&adapter.AdapterName).parse() {
            leases.insert(id, lease(adapter));
        }
        entry = adapter.Next;
    }
    Ok(leases)
}

fn lease(adapter: &IP_ADAPTER_INFO) -> Lease {
    let mut lease = Lease::default();
    if adapter.DhcpEnabled != 0 {
        lease.server = address(&adapter.DhcpServer);
        // Without a lease the times are 0 or lie in the past of the epoch.
        if lease.server.is_some() {
            lease.obtained = time(adapter.LeaseObtained);
            lease.expires = time(adapter.LeaseExpires);
        }
    }
    if adapter.HaveWins.as_bool() {
        lease.wins_servers.extend(
            [&adapter.PrimaryWinsServer, &adapter.SecondaryWinsServer]
                .into_iter()
                .filter_map(address),
        );
    }
    lease
}

/// The address of an entry; none for `0.0.0.0` and `255.255.255.255`,
/// which the system writes for a missing one.
fn address(entry: &IP_ADDR_STRING) -> Option<Ipv4Addr> {
    c_text(&entry.IpAddress.String)
        .parse::<Ipv4Addr>()
        .ok()
        .filter(|address| !address.is_unspecified() && !address.is_broadcast())
}

/// Seconds since 1970 as a time; none for 0 and negative values.
fn time(seconds: i64) -> Option<SystemTime> {
    u64::try_from(seconds)
        .ok()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
}

/// The text of a NUL-terminated field of ANSI characters.
fn c_text(characters: &[i8]) -> String {
    let bytes: Vec<u8> = characters
        .iter()
        .take_while(|character| **character != 0)
        .map(|character| character.cast_unsigned())
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field<const N: usize>(text: &str) -> [i8; N] {
        let mut field = [0_i8; N];
        for (target, byte) in field.iter_mut().zip(text.bytes()) {
            *target = byte.cast_signed();
        }
        field
    }

    fn entry(text: &str) -> IP_ADDR_STRING {
        let mut entry = IP_ADDR_STRING::default();
        entry.IpAddress.String = field(text);
        entry
    }

    #[test]
    fn fields_end_at_the_first_nul() {
        assert_eq!(c_text(&field::<16>("192.168.0.1")), "192.168.0.1");
        assert_eq!(c_text(&[0_i8; 4]), "");
        // A field without NUL is read to its end.
        assert_eq!(c_text(&field::<3>("abcdef")), "abc");
    }

    #[test]
    fn missing_addresses_are_none() {
        assert_eq!(
            address(&entry("192.168.0.1")),
            Some(Ipv4Addr::new(192, 168, 0, 1))
        );
        assert_eq!(address(&entry("0.0.0.0")), None);
        assert_eq!(address(&entry("255.255.255.255")), None);
        assert_eq!(address(&entry("")), None);
    }

    #[test]
    fn lease_is_read_only_with_dhcp_and_a_server() {
        let mut adapter = IP_ADAPTER_INFO {
            DhcpEnabled: 1,
            DhcpServer: entry("192.168.0.1"),
            LeaseObtained: 1_796_889_600,
            LeaseExpires: 1_796_976_000,
            ..IP_ADAPTER_INFO::default()
        };
        let read = lease(&adapter);
        assert_eq!(read.server, Some(Ipv4Addr::new(192, 168, 0, 1)));
        assert_eq!(
            read.obtained,
            Some(UNIX_EPOCH + Duration::from_secs(1_796_889_600))
        );
        assert_eq!(
            read.expires,
            Some(UNIX_EPOCH + Duration::from_secs(1_796_976_000))
        );
        assert!(read.wins_servers.is_empty());

        // DHCP on, but no answer yet.
        adapter.DhcpServer = entry("255.255.255.255");
        assert_eq!(lease(&adapter), Lease::default());

        adapter.DhcpServer = entry("192.168.0.1");
        adapter.DhcpEnabled = 0;
        adapter.HaveWins = true.into();
        adapter.PrimaryWinsServer = entry("192.168.0.2");
        adapter.SecondaryWinsServer = entry("0.0.0.0");
        assert_eq!(
            lease(&adapter),
            Lease {
                wins_servers: vec![Ipv4Addr::new(192, 168, 0, 2)],
                ..Lease::default()
            }
        );
    }

    #[test]
    fn times_before_the_epoch_are_none() {
        assert_eq!(time(0), None);
        assert_eq!(time(-1), None);
        assert_eq!(time(60), Some(UNIX_EPOCH + Duration::from_secs(60)));
    }

    #[test]
    fn row_is_split_into_ids_link_and_driver() {
        let (ids, link, driver) = DetailRow {
            interface_index: Some(44),
            net_luid: Some(1_689_399_800_627_200),
            interface_name: Some("ethernet_32779".to_owned()),
            pnp_device_id: Some("ROOT\\EXAMPLE\\0001".to_owned()),
            mtu_size: Some(1500),
            transmit_link_speed: Some(100_000_000),
            receive_link_speed: Some(100_000_000),
            driver_description: Some("Example Adapter ".to_owned()),
            driver_date: Some("2026-06-29".to_owned()),
            driver_major_ndis_version: Some(6),
            driver_minor_ndis_version: Some(20),
            ..DetailRow::default()
        }
        .split();
        assert_eq!(ids.index, Some(44));
        assert_eq!(ids.device_id, "ROOT\\EXAMPLE\\0001");
        assert_eq!(ids.component_id, "");
        assert_eq!(link.mtu, Some(1500));
        assert_eq!(link.speed_text(), "100 Mbit/s");
        assert_eq!(driver.description, "Example Adapter");
        assert_eq!(driver.ndis_version, Some((6, 20)));

        let (_, link, driver) = DetailRow::default().split();
        assert_eq!(link.mtu, None);
        assert_eq!(driver, DriverInfo::default());
    }

    #[test]
    fn values_are_grouped_by_adapter() {
        let first: AdapterId = "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap();
        let second: AdapterId = "2b3c4d5e-0000-4000-8000-000000000001".parse().unwrap();
        let mut groups = Ok(group(vec![(first, 1), (second, 2), (first, 3)]));
        assert_eq!(take(&mut groups, first), Ok(vec![1, 3]));
        assert_eq!(take(&mut groups, first), Ok(Vec::new()));
        let mut failed: Result<HashMap<AdapterId, Vec<u8>>, String> = Err("denied".to_owned());
        assert_eq!(take(&mut failed, second), Err("denied".to_owned()));
    }
}
