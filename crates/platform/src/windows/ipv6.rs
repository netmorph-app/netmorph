// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! IPv6 configuration of an adapter.
//!
//! DHCPv6, router discovery, addresses and default gateways go through the
//! CIM classes `MSFT_NetIPInterface`, `MSFT_NetIPAddress` and
//! `MSFT_NetRoute` with address family 23, as for IPv4. DNS servers go
//! through `GetInterfaceDnsSettings` and `SetInterfaceDnsSettings` with
//! `DNS_SETTING_IPV6`.

use std::io;
use std::net::Ipv6Addr;

use netmorph_core::adapter::AdapterId;
use netmorph_core::ipv6::{AddressEntry, Gateway, Ipv6Changes, Ipv6State};
use netmorph_i18n::tr;
use wmi::{Variant, WMIConnection};

use super::cim::{STANDARD_CIMV2, connect, context};
use super::tcpip::{
    Family, Interface, PERSISTENT_STORE, delete_everywhere, invoke, read_addresses,
    read_dns_servers, read_gateways, read_switches, set_store, set_switches, write_dns_servers,
};

/// Destination of a default route.
const DEFAULT_ROUTE: &str = "::/0";

/// Reads the configuration Windows restores after a restart.
pub(crate) fn read(id: AdapterId) -> io::Result<Ipv6State> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    let switches = read_switches(&cim, &interface, Family::Ipv6)?;
    set_store(&mut cim, PERSISTENT_STORE)?;
    Ok(Ipv6State {
        dhcp: switches.dhcp,
        router_discovery: switches.router_discovery,
        addresses: read_addresses(&cim, &interface, Family::Ipv6)?
            .into_iter()
            .map(|(address, prefix_length)| AddressEntry::new(address, prefix_length))
            .collect(),
        gateways: read_gateways(&cim, &interface, Family::Ipv6, DEFAULT_ROUTE)?
            .into_iter()
            .map(|(address, metric)| Gateway { address, metric })
            .collect(),
        dns_servers: read_dns_servers(&interface, Family::Ipv6, Ipv6Addr::UNSPECIFIED)?,
    })
}

/// Carries out the changes in the order [`Ipv6Changes`] describes.
pub(crate) fn write(id: AdapterId, changes: &Ipv6Changes) -> io::Result<()> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    let ipv6 = interface.of(Family::Ipv6);
    switch(&mut cim, &interface, changes, false)?;
    for gateway in &changes.remove_gateways {
        let condition = format!("{ipv6} AND DestinationPrefix = '{DEFAULT_ROUTE}'");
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
            &ipv6,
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
    switch(&mut cim, &interface, changes, true)?;
    if let Some(servers) = &changes.dns_servers {
        write_dns_servers(&interface, Family::Ipv6, servers)?;
    }
    Ok(())
}

/// Switches DHCPv6 and router discovery to `on`, those of them the changes
/// switch that way.
fn switch(
    cim: &mut WMIConnection,
    interface: &Interface,
    changes: &Ipv6Changes,
    on: bool,
) -> io::Result<()> {
    let switches: Vec<(&str, bool)> = [
        ("Dhcp", changes.dhcp),
        ("RouterDiscovery", changes.router_discovery),
    ]
    .into_iter()
    .filter(|&(_, change)| change == Some(on))
    .map(|(name, _)| (name, on))
    .collect();
    if switches.is_empty() {
        return Ok(());
    }
    let action = match (on, switches.len()) {
        (true, 2) => tr!("ipv6.switching-dhcpv6-and-router-discovery"),
        (false, 2) => tr!("ipv6.switching-dhcpv6-and-router-discovery-off"),
        (true, _) if switches[0].0 == "Dhcp" => tr!("ipv6.switching-dhcpv6-on"),
        (false, _) if switches[0].0 == "Dhcp" => tr!("ipv6.switching-dhcpv6-off"),
        (true, _) => tr!("ipv6.switching-router-discovery-on"),
        (false, _) => tr!("ipv6.switching-router-discovery-off"),
    };
    set_switches(cim, interface, Family::Ipv6, &switches, action)
}
