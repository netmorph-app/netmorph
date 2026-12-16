// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Static routes through the CIM class `MSFT_NetRoute`, which `New-NetRoute`
//! and `Remove-NetRoute` use as well.
//!
//! Static routes have the protocol `NetMgmt`; routes Windows derives from
//! the addresses are `Local` and not read. A route in the persistent store
//! is persistent, one only in the active store temporary. `Create` without
//! store writes both, with `PolicyStore = ActiveStore` only the active one.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use netmorph_i18n::tr;
use serde::Deserialize;
use wmi::{Variant, WMIConnection};

use netmorph_core::adapter::AdapterId;
use netmorph_core::routes::{IpNetwork, Route, RouteKey};

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::tcpip::{
    ACTIVE_STORE, Interface, PERSISTENT_STORE, delete_where, invoke, parse_address, set_store,
    string_property,
};

/// `Protocol` of a route entered by hand or by a program.
const PROTOCOL_NET_MGMT: u32 = 3;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RouteRow {
    destination_prefix: Option<String>,
    next_hop: Option<String>,
    route_metric: Option<u32>,
    protocol: Option<u32>,
}

impl RouteRow {
    /// The route of the row, if it is a static route other than a default
    /// route. `persistent` is left to the caller.
    fn route(&self) -> Option<Route> {
        if self.protocol != Some(PROTOCOL_NET_MGMT) {
            return None;
        }
        let destination: IpNetwork = self.destination_prefix.as_deref()?.parse().ok()?;
        if destination.is_default() {
            return None;
        }
        let gateway = parse_address::<IpAddr>(self.next_hop.as_deref()?)?;
        Some(Route {
            destination,
            gateway: (!gateway.is_unspecified()).then_some(gateway),
            metric: self
                .route_metric
                .and_then(|metric| u16::try_from(metric).ok())
                .filter(|&metric| metric != 0),
            persistent: true,
        })
    }
}

fn read_store(
    cim: &mut WMIConnection,
    interface: &Interface,
    store: &str,
) -> io::Result<Vec<Route>> {
    set_store(cim, store)?;
    let rows: Vec<RouteRow> = cim
        .raw_query(format!(
            "SELECT DestinationPrefix, NextHop, RouteMetric, Protocol FROM MSFT_NetRoute WHERE InterfaceIndex = {}",
            interface.index
        ))
        .map_err(cim_error)?;
    Ok(rows.iter().filter_map(RouteRow::route).collect())
}

/// Reads the static routes of the adapter, both families, without default
/// routes.
pub(crate) fn read(id: AdapterId) -> io::Result<Vec<Route>> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    let doing = tr!("routes.reading-the-routes");
    let persistent = read_store(&mut cim, &interface, PERSISTENT_STORE)
        .map_err(|error| context(doing, error))?;
    let active =
        read_store(&mut cim, &interface, ACTIVE_STORE).map_err(|error| context(doing, error))?;
    cim.ctx().delete_all().map_err(cim_error)?;
    let mut routes: BTreeMap<RouteKey, Route> = BTreeMap::new();
    for route in persistent {
        routes.entry(route.key()).or_insert(route);
    }
    for route in active {
        routes.entry(route.key()).or_insert(Route {
            persistent: false,
            ..route
        });
    }
    Ok(routes.into_values().collect())
}

/// Creates a route, persistent or only in the active store.
pub(crate) fn add(id: AdapterId, route: &Route) -> io::Result<()> {
    let interface = Interface::new(id)?;
    let cim = connect(STANDARD_CIMV2)?;
    let next_hop = route.gateway.unwrap_or(match route.destination.address {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    });
    let mut arguments = vec![
        ("InterfaceIndex", interface.index_variant()),
        (
            "DestinationPrefix",
            Variant::String(route.destination.to_string()),
        ),
        ("NextHop", Variant::String(next_hop.to_string())),
        // uint16 travels as VT_I4.
        (
            "RouteMetric",
            Variant::I4(i32::from(route.metric.unwrap_or(0))),
        ),
    ];
    if !route.persistent {
        arguments.push(("PolicyStore", Variant::String(ACTIVE_STORE.to_owned())));
    }
    invoke(&cim, "MSFT_NetRoute", "Create", &arguments)
        .map_err(|error| context(&tr!("routes.adding-route", route), error))
}

/// Removes a static route from the active and the persistent store.
pub(crate) fn remove(id: AdapterId, key: &RouteKey) -> io::Result<()> {
    let interface = Interface::new(id)?;
    let mut cim = connect(STANDARD_CIMV2)?;
    let condition = format!(
        "InterfaceIndex = {} AND Protocol = {PROTOCOL_NET_MGMT}",
        interface.index
    );
    delete_where(&mut cim, "MSFT_NetRoute", &condition, |row| {
        let destination = string_property(row, "DestinationPrefix")?
            .and_then(|text| text.parse::<IpNetwork>().ok());
        let gateway = string_property(row, "NextHop")?
            .and_then(|text| parse_address::<IpAddr>(&text))
            .filter(|gateway| !gateway.is_unspecified());
        Ok(destination == Some(key.destination) && gateway == key.gateway)
    })
    .map_err(|error| context(&tr!("routes.removing-route", key), error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(destination: &str, next_hop: &str, metric: u32, protocol: u32) -> RouteRow {
        RouteRow {
            destination_prefix: Some(destination.to_owned()),
            next_hop: Some(next_hop.to_owned()),
            route_metric: Some(metric),
            protocol: Some(protocol),
        }
    }

    #[test]
    fn static_routes_are_read_from_rows() {
        let route = row("10.10.0.0/16", "192.168.0.1", 7, PROTOCOL_NET_MGMT)
            .route()
            .unwrap();
        assert_eq!(route.to_string(), "10.10.0.0/16 via 192.168.0.1 (metric 7)");
        let route = row("fd00:10::/48", "fe80::1%27", 0, PROTOCOL_NET_MGMT)
            .route()
            .unwrap();
        assert_eq!(route.to_string(), "fd00:10::/48 via fe80::1");
        let route = row("10.20.0.0/16", "0.0.0.0", 256, PROTOCOL_NET_MGMT)
            .route()
            .unwrap();
        assert_eq!(route.to_string(), "10.20.0.0/16 on-link (metric 256)");
        assert!(
            row("0.0.0.0/0", "192.168.0.1", 0, PROTOCOL_NET_MGMT)
                .route()
                .is_none()
        );
        assert!(row("192.168.0.0/24", "0.0.0.0", 256, 2).route().is_none());
    }
}
