// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `routes`: static routes over the adapter of a subprofile.
//!
//! - [`RoutesSetting`] lists the routes, IPv4 and IPv6, each persistent or
//!   temporary. [`RoutesSetting::validate`] finds errors.
//! - [`RouteLedger`] is the list of routes netmorph created. Only those are
//!   changed or removed; routes created otherwise are left as they are.
//! - [`apply`] reads the routes of the adapter through a [`RouteTable`],
//!   removes routes of the ledger that the setting no longer lists, adds the
//!   missing ones and records what it did in the ledger.
//!
//! Default routes are the gateways of the settings `ipv4` and `ipv6` and
//! not part of this setting. Design:
//! `docs/network.md#setting-routes`.

use std::fmt;
use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::str::FromStr;

use netmorph_i18n::tr;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::activation::{StepOutcome, StepStatus};
use crate::adapter::AdapterId;
use crate::ipv4::{MAX_GATEWAY_METRIC, list};
use crate::setting::SettingIssue;

/// A network: an address with the length of its prefix, written
/// `10.10.0.0/16` or `fd00:10::/48`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IpNetwork {
    /// The first address of the network.
    pub address: IpAddr,
    /// Length of the prefix: up to 32 for IPv4, up to 128 for IPv6.
    pub prefix_length: u8,
}

impl IpNetwork {
    /// The network with the given prefix length.
    pub const fn new(address: IpAddr, prefix_length: u8) -> Self {
        Self {
            address,
            prefix_length,
        }
    }

    /// Largest prefix length of the family.
    pub fn max_prefix_length(&self) -> u8 {
        match self.address {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        }
    }

    /// The network with the host bits of the address cleared; None if the
    /// prefix length is too large for the family.
    pub fn normalized(&self) -> Option<Self> {
        if self.prefix_length > self.max_prefix_length() {
            return None;
        }
        let address = match self.address {
            IpAddr::V4(address) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix_length))
                    .unwrap_or(0);
                IpAddr::V4((u32::from(address) & mask).into())
            }
            IpAddr::V6(address) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix_length))
                    .unwrap_or(0);
                IpAddr::V6((u128::from(address) & mask).into())
            }
        };
        Some(Self::new(address, self.prefix_length))
    }

    /// Whether this is a default route: prefix length 0.
    pub fn is_default(&self) -> bool {
        self.prefix_length == 0
    }
}

impl fmt::Display for IpNetwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix_length)
    }
}

impl FromStr for IpNetwork {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (address, prefix) = text
            .split_once('/')
            .ok_or_else(|| tr!("routes.has-no-prefix-length-e", text))?;
        let address: IpAddr = address
            .parse()
            .map_err(|_| tr!("routes.is-not-an-ip-address", address))?;
        let prefix_length: u8 = prefix
            .parse()
            .map_err(|_| tr!("routes.is-not-a-prefix-length", prefix))?;
        let network = Self::new(address, prefix_length);
        if prefix_length > network.max_prefix_length() {
            return Err(tr!(
                "routes.the-prefix-length-of-is",
                text,
                max_prefix_length = network.max_prefix_length()
            ));
        }
        Ok(network)
    }
}

impl Serialize for IpNetwork {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for IpNetwork {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// What identifies a route of an adapter: destination and gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RouteKey {
    /// The network the route leads to.
    pub destination: IpNetwork,
    /// The next router; None for a network on the link of the adapter.
    pub gateway: Option<IpAddr>,
}

impl fmt::Display for RouteKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.gateway {
            Some(gateway) => {
                f.write_str(&tr!("routes.via", destination = self.destination, gateway))
            }
            None => f.write_str(&tr!("routes.on-link", destination = self.destination)),
        }
    }
}

const fn yes() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_true(value: &bool) -> bool {
    *value
}

/// A static route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Route {
    /// The network the route leads to.
    pub destination: IpNetwork,
    /// The next router, of the family of the destination; None for a
    /// network on the link of the adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<IpAddr>,
    /// Route metric, 1 to [`MAX_GATEWAY_METRIC`]. Windows adds the metric of
    /// the interface. None is automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<u16>,
    /// Whether the route stays after a restart of the computer. Written only
    /// if false.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub persistent: bool,
}

impl Route {
    /// A persistent route with automatic metric.
    pub const fn new(destination: IpNetwork, gateway: Option<IpAddr>) -> Self {
        Self {
            destination,
            gateway,
            metric: None,
            persistent: true,
        }
    }

    /// Destination and gateway.
    pub fn key(&self) -> RouteKey {
        RouteKey {
            destination: self.destination,
            gateway: self.gateway,
        }
    }

    /// The metric with automatic as 0, as the system stores it.
    fn route_metric(&self) -> u16 {
        self.metric.unwrap_or(0)
    }

    /// Errors of the route, each starting with the route.
    pub fn check(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let destination = self.destination;
        if destination.prefix_length > destination.max_prefix_length() {
            errors.push(tr!(
                "routes.the-prefix-length-must-be",
                destination,
                max_prefix_length = destination.max_prefix_length()
            ));
        } else if destination.is_default() {
            errors.push(tr!("routes.is-a-default-route-set", destination));
        } else if let Some(network) = destination.normalized()
            && network != destination
        {
            errors.push(tr!("routes.is-not-the-start-of", destination, network));
        }
        if destination.address.is_loopback() {
            errors.push(tr!("routes.is-a-loopback-network", destination));
        }
        if let Some(gateway) = self.gateway {
            if gateway.is_ipv4() != destination.address.is_ipv4() {
                errors.push(tr!(
                    "routes.gateway-is-not-of-the",
                    key = self.key(),
                    gateway
                ));
            } else if !is_gateway(gateway) {
                errors.push(tr!("routes.cannot-be-a-gateway", key = self.key(), gateway));
            }
        }
        if let Some(metric) = self.metric
            && !(1..=MAX_GATEWAY_METRIC).contains(&metric)
        {
            errors.push(tr!(
                "routes.the-metric-must-be-1",
                key = self.key(),
                max_gateway_metric = MAX_GATEWAY_METRIC
            ));
        }
        errors
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.key())?;
        match (self.metric, self.persistent) {
            (Some(metric), true) => f.write_str(&tr!("routes.metric", metric)),
            (Some(metric), false) => f.write_str(&tr!("routes.metric-temporary", metric)),
            (None, false) => f.write_str(tr!("routes.temporary")),
            (None, true) => Ok(()),
        }
    }
}

/// An address that can be the next router: not unspecified, multicast,
/// broadcast, loopback or, for IPv6, IPv4-mapped. Link-local addresses are
/// allowed.
fn is_gateway(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let first = address.octets()[0];
            first != 0 && first < 224 && !address.is_loopback()
        }
        IpAddr::V6(address) => {
            !address.is_unspecified()
                && !address.is_multicast()
                && !address.is_loopback()
                && address.to_ipv4_mapped().is_none()
        }
    }
}

/// The setting kind `routes`: the routes netmorph keeps over the adapter of
/// its subprofile. Routes of the adapter that netmorph created and the
/// setting does not list are removed; other routes stay. In the file:
///
/// ```json
/// { "kind": "routes", "routes": [
///     { "destination": "10.10.0.0/16", "gateway": "192.168.0.1", "metric": 10 },
///     { "destination": "172.16.5.0/24" },
///     { "destination": "fd00:10::/48", "gateway": "fe80::1", "persistent": false }
///   ], "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoutesSetting {
    /// The routes; empty removes the routes netmorph created.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,
}

impl RoutesSetting {
    /// Title of the step, e.g. `Routes 10.10.0.0/16 via 192.168.0.1 +1`.
    pub fn describe(&self) -> String {
        match self.routes.as_slice() {
            [] => tr!("routes.routes-none").to_owned(),
            [first] => tr!("routes.first", key = first.key()),
            [first, rest @ ..] => tr!(
                "routes.first-and-more",
                key = first.key(),
                count = rest.len()
            ),
        }
    }

    /// Errors of the setting.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues: Vec<SettingIssue> = self
            .routes
            .iter()
            .flat_map(Route::check)
            .map(SettingIssue::error)
            .collect();
        for (index, route) in self.routes.iter().enumerate() {
            let key = route.key();
            let first = self.routes[..index].iter().all(|other| other.key() != key);
            if first
                && self.routes[index + 1..]
                    .iter()
                    .any(|other| other.key() == key)
            {
                issues.push(SettingIssue::error(tr!(
                    "routes.route-is-listed-twice",
                    key
                )));
            }
        }
        issues
    }

    /// The setting for the routes read from an adapter, sorted. Invalid
    /// ones are left out, metrics out of range become automatic.
    pub fn from_state(routes: &[Route]) -> Result<(Self, Vec<String>), String> {
        let mut captured: Vec<Route> = Vec::new();
        let mut dropped = Vec::new();
        for &route in routes {
            let mut route = route;
            if let Some(metric) = route.metric
                && metric > MAX_GATEWAY_METRIC
            {
                dropped.push(tr!(
                    "routes.route-metric-is-above-captured",
                    key = route.key(),
                    metric,
                    max_gateway_metric = MAX_GATEWAY_METRIC
                ));
                route.metric = None;
            }
            let errors = route.check();
            if let Some(error) = errors.first() {
                dropped.push(tr!("routes.route-left-out", error));
            } else if captured.iter().any(|known| known.key() == route.key()) {
                dropped.push(tr!(
                    "routes.route-listed-twice-second-left",
                    key = route.key()
                ));
            } else {
                captured.push(route);
            }
        }
        captured.sort_by_key(Route::key);
        Ok((Self { routes: captured }, dropped))
    }
}

/// Reads and changes the static routes of one adapter.
pub trait RouteTable {
    /// The static routes of the adapter, both families, without default
    /// routes: `persistent` if Windows restores the route after a restart,
    /// route metric 0 as None.
    fn read(&self) -> Result<Vec<Route>, String>;

    /// Creates a route, persistent or only until the next restart.
    fn add(&self, route: &Route) -> Result<(), String>;

    /// Removes a route, persistent or temporary.
    fn remove(&self, key: &RouteKey) -> Result<(), String>;
}

/// A route netmorph created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnedRoute {
    /// The adapter the route goes over.
    pub adapter: AdapterId,
    /// The network.
    pub destination: IpNetwork,
    /// The gateway; absent for an on-link route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<IpAddr>,
}

impl OwnedRoute {
    fn key(&self) -> RouteKey {
        RouteKey {
            destination: self.destination,
            gateway: self.gateway,
        }
    }
}

/// The routes netmorph created, so that it changes and removes only those.
/// The service keeps it in `routes.json` in its data folder.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteLedger {
    /// The routes, in the order they were created.
    #[serde(default)]
    pub routes: Vec<OwnedRoute>,
}

impl RouteLedger {
    /// Reads the ledger; a missing file is an empty ledger.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Writes the ledger through a temporary file, so that a failure leaves
    /// the old one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        fs::write(&temporary, text + "\n")?;
        fs::rename(&temporary, path)
    }

    /// Whether netmorph created the route over the adapter.
    pub fn owns(&self, adapter: AdapterId, key: &RouteKey) -> bool {
        self.routes
            .iter()
            .any(|owned| owned.adapter == adapter && owned.key() == *key)
    }

    fn record(&mut self, adapter: AdapterId, key: RouteKey) {
        if !self.owns(adapter, &key) {
            self.routes.push(OwnedRoute {
                adapter,
                destination: key.destination,
                gateway: key.gateway,
            });
        }
    }

    fn forget(&mut self, adapter: AdapterId, key: &RouteKey) {
        self.routes
            .retain(|owned| !(owned.adapter == adapter && owned.key() == *key));
    }
}

/// Whether the adapter has the route as wanted: same metric, and
/// persistent or only active as wanted.
fn matches(state: &Route, wanted: &Route) -> bool {
    state.route_metric() == wanted.route_metric() && state.persistent == wanted.persistent
}

/// Applies the setting to an adapter.
///
/// Routes of the ledger that are gone, e.g. temporary ones after a
/// restart, are forgotten first. Then routes of the ledger that the
/// setting does not list or lists otherwise are removed, and missing routes
/// are added. A wanted route that exists but was not created by netmorph is
/// left as it is, with a warning if it differs. Every change is recorded in
/// the ledger at once, so that it is right also if a later change fails;
/// the caller saves it. Nothing to do is [`StepStatus::Skipped`].
pub fn apply(
    setting: &RoutesSetting,
    adapter: AdapterId,
    table: &impl RouteTable,
    ledger: &mut RouteLedger,
) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let state = match table.read() {
        Ok(state) => state,
        Err(error) => return StepOutcome::failed(tr!("common.cannot-read-the-routes", error)),
    };
    let find = |key: &RouteKey| state.iter().find(|route| route.key() == *key);
    let owned: Vec<RouteKey> = ledger
        .routes
        .iter()
        .filter(|owned| owned.adapter == adapter)
        .map(OwnedRoute::key)
        .collect();
    for key in &owned {
        if find(key).is_none() {
            ledger.forget(adapter, key);
        }
    }

    let mut remove: Vec<RouteKey> = Vec::new();
    let mut add: Vec<Route> = Vec::new();
    let mut warnings = Vec::new();
    for key in owned.iter().filter(|key| find(key).is_some()) {
        match setting.routes.iter().find(|route| route.key() == *key) {
            Some(wanted) if find(key).is_some_and(|state| matches(state, wanted)) => {}
            Some(_) | None => remove.push(*key),
        }
    }
    for wanted in &setting.routes {
        match find(&wanted.key()) {
            None => add.push(*wanted),
            Some(_) if remove.contains(&wanted.key()) => add.push(*wanted),
            Some(state) if !ledger.owns(adapter, &wanted.key()) && !matches(state, wanted) => {
                warnings.push(tr!(
                    "routes.route-exists-as-and-was",
                    key = wanted.key(),
                    state
                ));
            }
            Some(_) => {}
        }
    }

    let mut done: Vec<String> = Vec::new();
    let mut removed = Vec::new();
    for key in &remove {
        if let Err(error) = table.remove(key) {
            done.push(tr!("routes.removing-route-failed", key, error));
            return finish(StepStatus::Failed, &removed, &[], done, warnings);
        }
        ledger.forget(adapter, key);
        removed.push(*key);
    }
    let mut added = Vec::new();
    for route in &add {
        if let Err(error) = table.add(route) {
            done.push(tr!("routes.adding-route-failed", route, error));
            return finish(StepStatus::Failed, &removed, &added, done, warnings);
        }
        ledger.record(adapter, route.key());
        added.push(*route);
    }
    let status = if removed.is_empty() && added.is_empty() {
        StepStatus::Skipped
    } else if warnings.is_empty() {
        StepStatus::Succeeded
    } else {
        StepStatus::Warning
    };
    finish(status, &removed, &added, done, warnings)
}

/// The outcome with the changes made, e.g.
/// `removed 10.1.0.0/16 via 192.168.0.1; added 10.2.0.0/16 via 192.168.0.1`.
/// A route removed and added again counts as changed.
fn finish(
    status: StepStatus,
    removed: &[RouteKey],
    added: &[Route],
    failure: Vec<String>,
    warnings: Vec<String>,
) -> StepOutcome {
    let changed: Vec<&Route> = added
        .iter()
        .filter(|route| removed.contains(&route.key()))
        .collect();
    let mut parts = Vec::new();
    let removed = list(
        removed
            .iter()
            .filter(|key| !changed.iter().any(|route| route.key() == **key))
            .map(ToString::to_string),
    );
    if !removed.is_empty() {
        parts.push(tr!("common.removed", removed));
    }
    let changed_text = list(changed.iter().map(ToString::to_string));
    if !changed_text.is_empty() {
        parts.push(tr!("routes.changed", changed = changed_text));
    }
    let added = list(
        added
            .iter()
            .filter(|route| !changed.contains(route))
            .map(ToString::to_string),
    );
    if !added.is_empty() {
        parts.push(tr!("common.added", added));
    }
    parts.extend(failure);
    parts.extend(warnings);
    StepOutcome {
        status,
        message: (!parts.is_empty()).then(|| parts.join("; ")),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn network(text: &str) -> IpNetwork {
        text.parse().unwrap()
    }

    fn route(destination: &str, gateway: Option<&str>) -> Route {
        Route::new(network(destination), gateway.map(|g| g.parse().unwrap()))
    }

    fn adapter() -> AdapterId {
        "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap()
    }

    fn errors(setting: &RoutesSetting) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .map(|issue| issue.message)
            .collect()
    }

    #[test]
    fn networks_are_parsed_and_written() {
        assert_eq!(network("10.10.0.0/16").to_string(), "10.10.0.0/16");
        assert_eq!(network("FD00:0010::/48").to_string(), "fd00:10::/48");
        for text in ["10.0.0.0", "10.0.0.0/33", "fd00::/129", "x/8", "10.0.0.0/x"] {
            assert!(text.parse::<IpNetwork>().is_err(), "{text}");
        }
        assert_eq!(
            network("10.10.5.1/16").normalized(),
            Some(network("10.10.0.0/16"))
        );
        assert_eq!(
            network("fd00:10::1/48").normalized(),
            Some(network("fd00:10::/48"))
        );
        assert_eq!(
            network("10.0.0.1/32").normalized(),
            Some(network("10.0.0.1/32"))
        );
    }

    #[test]
    fn setting_is_written_in_documented_layout() {
        let setting = RoutesSetting {
            routes: vec![
                Route {
                    metric: Some(10),
                    ..route("10.10.0.0/16", Some("192.168.0.1"))
                },
                route("172.16.5.0/24", None),
                Route {
                    persistent: false,
                    ..route("fd00:10::/48", Some("fe80::1"))
                },
            ],
        };
        let json = serde_json::to_value(&setting).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "routes": [
                { "destination": "10.10.0.0/16", "gateway": "192.168.0.1", "metric": 10 },
                { "destination": "172.16.5.0/24" },
                { "destination": "fd00:10::/48", "gateway": "fe80::1", "persistent": false }
            ]})
        );
        assert_eq!(
            serde_json::from_value::<RoutesSetting>(json).unwrap(),
            setting
        );
        assert_eq!(
            serde_json::to_string(&RoutesSetting::default()).unwrap(),
            "{}"
        );
        assert_eq!(setting.describe(), "Routes 10.10.0.0/16 via 192.168.0.1 +2");
        assert_eq!(RoutesSetting::default().describe(), "Routes none");
        assert!(
            serde_json::from_str::<RoutesSetting>(
                r#"{"routes":[{"destination":"10.0.0.0/8","interface":"x"}]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn valid_routes_have_no_errors() {
        let setting = RoutesSetting {
            routes: vec![
                route("10.10.0.0/16", Some("192.168.0.1")),
                route("10.10.0.0/16", Some("192.168.0.2")),
                route("10.10.0.0/16", None),
                route("192.168.7.5/32", Some("169.254.0.1")),
                route("224.0.0.0/4", None),
                route("fd00:10::/48", Some("fe80::1")),
            ],
        };
        assert_eq!(errors(&setting), Vec::<String>::new());
    }

    #[test]
    fn invalid_routes_are_errors() {
        let setting = RoutesSetting {
            routes: vec![
                route("0.0.0.0/0", Some("192.168.0.1")),
                route("::/0", Some("fe80::1")),
                route("10.10.5.0/16", None),
                route("127.0.0.0/8", None),
                route("10.20.0.0/16", Some("fe80::1")),
                route("10.30.0.0/16", Some("224.0.0.1")),
                route("10.40.0.0/16", Some("0.0.0.0")),
                route("fd00::/16", Some("::ffff:10.0.0.1")),
                Route {
                    metric: Some(0),
                    ..route("10.50.0.0/16", None)
                },
                route("10.60.0.0/16", None),
                route("10.60.0.0/16", None),
            ],
        };
        assert_eq!(
            errors(&setting),
            [
                "0.0.0.0/0 is a default route; set it as a gateway of the IP settings",
                "::/0 is a default route; set it as a gateway of the IP settings",
                "10.10.5.0/16 is not the start of its network, that is 10.10.0.0/16",
                "127.0.0.0/8 is a loopback network",
                "10.20.0.0/16 via fe80::1: gateway fe80::1 is not of the family of the destination",
                "10.30.0.0/16 via 224.0.0.1: 224.0.0.1 cannot be a gateway",
                "10.40.0.0/16 via 0.0.0.0: 0.0.0.0 cannot be a gateway",
                "fd00::/16 via ::ffff:10.0.0.1: ::ffff:10.0.0.1 cannot be a gateway",
                "10.50.0.0/16 on-link: the metric must be 1 to 9999",
                "route 10.60.0.0/16 on-link is listed twice",
            ]
        );
    }

    #[derive(Default)]
    struct FakeTable {
        routes: RefCell<Vec<Route>>,
        calls: RefCell<Vec<String>>,
        fail_on: Option<RouteKey>,
    }

    impl FakeTable {
        fn with(routes: &[Route]) -> Self {
            Self {
                routes: RefCell::new(routes.to_vec()),
                ..Self::default()
            }
        }

        fn routes(&self) -> Vec<Route> {
            self.routes.borrow().clone()
        }
    }

    impl RouteTable for FakeTable {
        fn read(&self) -> Result<Vec<Route>, String> {
            Ok(self.routes.borrow().clone())
        }

        fn add(&self, route: &Route) -> Result<(), String> {
            if self.fail_on == Some(route.key()) {
                return Err("access denied".to_owned());
            }
            self.calls.borrow_mut().push(format!("add {route}"));
            self.routes.borrow_mut().push(*route);
            Ok(())
        }

        fn remove(&self, key: &RouteKey) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("remove {key}"));
            self.routes.borrow_mut().retain(|route| route.key() != *key);
            Ok(())
        }
    }

    fn setting(routes: &[Route]) -> RoutesSetting {
        RoutesSetting {
            routes: routes.to_vec(),
        }
    }

    #[test]
    fn routes_are_added_recorded_and_then_skipped() {
        let table = FakeTable::default();
        let mut ledger = RouteLedger::default();
        let wanted = setting(&[
            route("10.10.0.0/16", Some("192.168.0.1")),
            Route {
                persistent: false,
                ..route("10.20.0.0/16", None)
            },
        ]);
        let outcome = apply(&wanted, adapter(), &table, &mut ledger);
        assert_eq!(
            outcome,
            StepOutcome {
                status: StepStatus::Succeeded,
                message: Some(
                    "added 10.10.0.0/16 via 192.168.0.1, 10.20.0.0/16 on-link (temporary)"
                        .to_owned()
                ),
            }
        );
        assert_eq!(ledger.routes.len(), 2);
        let outcome = apply(&wanted, adapter(), &table, &mut ledger);
        assert_eq!(outcome, StepOutcome::skipped());
    }

    #[test]
    fn own_routes_are_changed_and_removed_foreign_ones_stay() {
        let own = route("10.10.0.0/16", Some("192.168.0.1"));
        let gone = route("10.20.0.0/16", Some("192.168.0.1"));
        let foreign = route("10.30.0.0/16", Some("192.168.0.1"));
        let table = FakeTable::with(&[own, gone, foreign]);
        let mut ledger = RouteLedger::default();
        ledger.record(adapter(), own.key());
        ledger.record(adapter(), gone.key());
        let changed = Route {
            metric: Some(5),
            ..own
        };
        let outcome = apply(&setting(&[changed]), adapter(), &table, &mut ledger);
        assert_eq!(
            outcome.message.as_deref(),
            Some(
                "removed 10.20.0.0/16 via 192.168.0.1; changed 10.10.0.0/16 via 192.168.0.1 (metric 5)"
            )
        );
        assert_eq!(table.routes(), [foreign, changed]);
        assert_eq!(ledger.routes.len(), 1);
        // An empty setting removes what netmorph created, nothing else.
        let outcome = apply(&setting(&[]), adapter(), &table, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(table.routes(), [foreign]);
        assert!(ledger.routes.is_empty());
    }

    #[test]
    fn a_differing_foreign_route_is_left_with_a_warning() {
        let foreign = route("10.30.0.0/16", Some("192.168.0.1"));
        let table = FakeTable::with(&[foreign]);
        let mut ledger = RouteLedger::default();
        let wanted = Route {
            metric: Some(7),
            ..foreign
        };
        let outcome = apply(&setting(&[wanted]), adapter(), &table, &mut ledger);
        assert_eq!(
            outcome,
            StepOutcome {
                status: StepStatus::Skipped,
                message: Some(
                    "route 10.30.0.0/16 via 192.168.0.1 exists as 10.30.0.0/16 via 192.168.0.1 and was not created by netmorph, left as it is"
                        .to_owned()
                ),
            }
        );
        // The same route as wanted is simply there.
        let outcome = apply(&setting(&[foreign]), adapter(), &table, &mut ledger);
        assert_eq!(outcome, StepOutcome::skipped());
        assert!(ledger.routes.is_empty());
    }

    #[test]
    fn routes_of_other_adapters_and_vanished_ones_are_handled() {
        let other: AdapterId = "1a2b3c4d-0000-4000-8001-000000000001".parse().unwrap();
        let temporary = route("10.40.0.0/16", None);
        let table = FakeTable::default();
        let mut ledger = RouteLedger::default();
        ledger.record(other, route("10.10.0.0/16", None).key());
        ledger.record(adapter(), temporary.key());
        let outcome = apply(&setting(&[]), adapter(), &table, &mut ledger);
        assert_eq!(outcome, StepOutcome::skipped());
        assert_eq!(ledger.routes.len(), 1);
        assert_eq!(ledger.routes[0].adapter, other);
    }

    #[test]
    fn a_failure_stops_and_the_ledger_keeps_what_was_done() {
        let first = route("10.10.0.0/16", None);
        let second = route("10.20.0.0/16", None);
        let table = FakeTable {
            fail_on: Some(second.key()),
            ..FakeTable::default()
        };
        let mut ledger = RouteLedger::default();
        let outcome = apply(&setting(&[first, second]), adapter(), &table, &mut ledger);
        assert_eq!(
            outcome,
            StepOutcome::failed(
                "added 10.10.0.0/16 on-link; adding route 10.20.0.0/16 on-link failed: access denied"
            )
        );
        assert!(ledger.owns(adapter(), &first.key()));
        assert!(!ledger.owns(adapter(), &second.key()));
    }

    #[test]
    fn capture_sorts_and_leaves_out_invalid_routes() {
        let states = [
            route("10.20.0.0/16", None),
            Route {
                metric: Some(20000),
                ..route("10.10.0.0/16", Some("192.168.0.1"))
            },
            route("127.0.0.0/8", None),
        ];
        let (setting, dropped) = RoutesSetting::from_state(&states).unwrap();
        assert_eq!(
            setting.routes,
            [
                route("10.10.0.0/16", Some("192.168.0.1")),
                route("10.20.0.0/16", None)
            ]
        );
        assert_eq!(dropped.len(), 2, "{dropped:?}");
    }

    #[test]
    fn ledger_is_saved_and_loaded() {
        let dir = std::env::temp_dir().join(format!("netmorph-ledger-{}", std::process::id()));
        let path = dir.join("routes.json");
        assert_eq!(RouteLedger::load(&path).unwrap(), RouteLedger::default());
        let mut ledger = RouteLedger::default();
        ledger.record(adapter(), route("10.10.0.0/16", Some("192.168.0.1")).key());
        ledger.record(adapter(), route("fd00::/16", None).key());
        ledger.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""destination": "fd00::/16""#), "{text}");
        assert_eq!(RouteLedger::load(&path).unwrap(), ledger);
        fs::write(&path, "{").unwrap();
        assert_eq!(
            RouteLedger::load(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
