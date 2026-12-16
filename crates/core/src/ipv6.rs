// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! IPv6 configuration of a network adapter.
//!
//! - [`Ipv6Setting`] is the setting kind `ipv6`: automatic or static,
//!   separately for the addresses and for DNS, with gateways.
//!   [`Ipv6Setting::validate`] finds errors and warnings.
//! - [`Ipv6State`] is the configuration an adapter has, as the platform
//!   reads it. [`Ipv6Changes::between`] compares it with a setting,
//!   [`Ipv6Setting::from_state`] turns it into a setting.
//! - [`apply`] reads, compares and writes through an [`Ipv6Interface`] and
//!   reports the step; unchanged values are skipped.
//!
//! Design: docs/network.md#setting-ipv6.

use std::fmt;
use std::net::Ipv6Addr;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::ipv4::{MAX_GATEWAY_METRIC, captured_servers, check_duplicates, list, missing_in};
use crate::setting::SettingIssue;

/// Largest prefix length of an IPv6 address.
pub const MAX_PREFIX_LENGTH: u8 = 128;

/// Where a part of the configuration comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// From router advertisements and DHCPv6.
    #[default]
    Automatic,
    /// From the setting.
    Static,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Automatic => tr!("common.automatic-lower"),
            Self::Static => tr!("common.static"),
        })
    }
}

/// An address of the adapter with the length of its network prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddressEntry {
    /// The address.
    pub address: Ipv6Addr,
    /// Length of the network prefix, 1 to [`MAX_PREFIX_LENGTH`], usually 64.
    pub prefix_length: u8,
}

impl AddressEntry {
    /// The address with the given prefix length.
    pub const fn new(address: Ipv6Addr, prefix_length: u8) -> Self {
        Self {
            address,
            prefix_length,
        }
    }

    /// Whether `other` lies in the network of this address. False for an
    /// invalid prefix length.
    pub fn contains(&self, other: Ipv6Addr) -> bool {
        mask(self.prefix_length)
            .is_some_and(|mask| u128::from(self.address) & mask == u128::from(other) & mask)
    }
}

impl fmt::Display for AddressEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix_length)
    }
}

/// The network mask of a prefix length from 1 to 128.
fn mask(prefix_length: u8) -> Option<u128> {
    (1..=MAX_PREFIX_LENGTH)
        .contains(&prefix_length)
        .then(|| u128::MAX << (128 - u32::from(prefix_length)))
}

/// A default gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Gateway {
    /// Address of the router, often a link-local address such as `fe80::1`.
    pub address: Ipv6Addr,
    /// Route metric, 1 to [`MAX_GATEWAY_METRIC`]. Windows adds the metric of
    /// the interface. None is automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<u16>,
}

impl Gateway {
    /// A gateway with automatic metric.
    pub const fn new(address: Ipv6Addr) -> Self {
        Self {
            address,
            metric: None,
        }
    }

    /// The metric with automatic as 0, as the system stores it.
    fn route_metric(&self) -> u16 {
        self.metric.unwrap_or(0)
    }
}

impl fmt::Display for Gateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.metric {
            Some(metric) => f.write_str(&tr!(
                "common.address-with-metric",
                address = self.address,
                metric
            )),
            None => write!(f, "{}", self.address),
        }
    }
}

/// The setting kind `ipv6`: the complete IPv6 configuration of the adapter
/// of its subprofile.
///
/// Automatic addresses come from router advertisements and DHCPv6; static
/// addresses switch both off. Static addresses, gateways and DNS servers
/// the adapter has and the setting does not list are removed. Link-local
/// addresses that Windows assigns itself stay. In the file:
///
/// ```json
/// { "kind": "ipv6", "addressMode": "static",
///   "addresses": [{ "address": "fd00::10", "prefixLength": 64 }],
///   "gateways": [{ "address": "fe80::1", "metric": 50 }],
///   "dnsMode": "static", "dnsServers": ["fd00::1"], "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ipv6Setting {
    /// Automatic or static addresses.
    #[serde(default)]
    pub address_mode: Mode,
    /// Static addresses, only with [`Mode::Static`], at least one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<AddressEntry>,
    /// Default gateways, only with static addresses, may be empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gateways: Vec<Gateway>,
    /// DNS servers automatic or static, independent of the addresses.
    #[serde(default)]
    pub dns_mode: Mode,
    /// Static DNS servers in the order they are asked, only with
    /// [`Mode::Static`], at least one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns_servers: Vec<Ipv6Addr>,
}

impl Ipv6Setting {
    /// Title of the step, e.g. `IPv6 fd00::10/64 +1, DNS automatic`.
    pub fn describe(&self) -> String {
        let addresses = match (self.address_mode, self.addresses.as_slice()) {
            (Mode::Static, [first, rest @ ..]) if !rest.is_empty() => {
                format!("{first} +{}", rest.len())
            }
            (Mode::Static, [first]) => first.to_string(),
            (mode, _) => mode.to_string(),
        };
        let dns = match (self.dns_mode, self.dns_servers.as_slice()) {
            (Mode::Static, [first, ..]) => first.to_string(),
            (mode, _) => mode.to_string(),
        };
        tr!("ipv6.ipv6-dns", addresses, dns)
    }

    /// Errors and warnings of the setting.
    ///
    /// An error makes the profile file invalid. A warning is shown and
    /// reported by the step, the setting is applied anyway.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        self.check_addresses(&mut issues);
        self.check_gateways(&mut issues);
        self.check_dns(&mut issues);
        issues
    }

    fn check_addresses(&self, issues: &mut Vec<SettingIssue>) {
        match self.address_mode {
            Mode::Automatic if !self.addresses.is_empty() => issues.push(SettingIssue::error(tr!(
                "common.addresses-are-only-allowed-with"
            ))),
            Mode::Static if self.addresses.is_empty() => issues.push(SettingIssue::error(tr!(
                "common.static-addresses-need-at-least"
            ))),
            Mode::Automatic | Mode::Static => {}
        }
        for entry in &self.addresses {
            let address = entry.address;
            if !(1..=MAX_PREFIX_LENGTH).contains(&entry.prefix_length) {
                issues.push(SettingIssue::error(tr!(
                    "ipv6.the-prefix-length-must-be",
                    entry,
                    max_prefix_length = MAX_PREFIX_LENGTH
                )));
            } else if !is_host_address(address) {
                issues.push(SettingIssue::error(tr!(
                    "common.cannot-be-the-address-of",
                    address
                )));
            } else if entry.prefix_length <= 126 && !entry.contains_host_bits() {
                issues.push(SettingIssue::error(tr!(
                    "ipv6.is-the-subnet-router-anycast",
                    entry
                )));
            }
        }
        check_duplicates(
            self.addresses.iter().map(|entry| entry.address),
            tr!("common.address-lower"),
            issues,
        );
    }

    fn check_gateways(&self, issues: &mut Vec<SettingIssue>) {
        if self.address_mode == Mode::Automatic && !self.gateways.is_empty() {
            issues.push(SettingIssue::error(tr!(
                "common.gateways-are-only-allowed-with"
            )));
        }
        for gateway in &self.gateways {
            let address = gateway.address;
            if !is_host_address(address) {
                issues.push(SettingIssue::error(tr!(
                    "common.cannot-be-a-gateway",
                    address
                )));
            } else if self.addresses.iter().any(|entry| entry.address == address) {
                issues.push(SettingIssue::warning(tr!(
                    "common.gateway-is-an-address-of",
                    address
                )));
            } else if self.address_mode == Mode::Static
                && !address.is_unicast_link_local()
                && !self.addresses.iter().any(|entry| entry.contains(address))
            {
                issues.push(SettingIssue::warning(tr!(
                    "ipv6.gateway-is-neither-link-local",
                    address
                )));
            }
            if let Some(metric) = gateway.metric
                && !(1..=MAX_GATEWAY_METRIC).contains(&metric)
            {
                issues.push(SettingIssue::error(tr!(
                    "common.gateway-the-metric-must-be",
                    address,
                    max_gateway_metric = MAX_GATEWAY_METRIC
                )));
            }
        }
        check_duplicates(
            self.gateways.iter().map(|gateway| gateway.address),
            tr!("common.gateway-lower"),
            issues,
        );
    }

    fn check_dns(&self, issues: &mut Vec<SettingIssue>) {
        match self.dns_mode {
            Mode::Automatic if !self.dns_servers.is_empty() => issues.push(SettingIssue::error(
                tr!("common.dns-servers-are-only-allowed"),
            )),
            Mode::Static if self.dns_servers.is_empty() => {
                issues.push(SettingIssue::error(tr!("common.static-dns-needs-at-least")))
            }
            Mode::Automatic | Mode::Static => {}
        }
        for &server in &self.dns_servers {
            if !is_server_address(server) {
                issues.push(SettingIssue::error(tr!(
                    "common.cannot-be-a-dns-server",
                    server
                )));
            }
        }
        check_duplicates(
            self.dns_servers.iter().copied(),
            tr!("common.dns-server"),
            issues,
        );
    }

    /// The setting that describes the state of an adapter, for "capture the
    /// current settings", with what it leaves out or changes.
    ///
    /// For a state the setting can express completely,
    /// [`Ipv6Changes::between`] finds nothing to change. Static addresses
    /// are captured as static, unless DHCPv6 and router discovery are both
    /// on. Each with a message:
    ///
    /// - static addresses and gateways next to automatic configuration,
    ///   which an activation removes
    /// - DHCPv6 or router discovery on with static addresses, or one of
    ///   them off without them, which an activation switches
    /// - server entries that are no valid server address, such as entries
    ///   the platform could not read, and duplicates
    ///
    /// A gateway metric beyond [`MAX_GATEWAY_METRIC`] becomes automatic,
    /// also with a message. Addresses and gateways are sorted by address,
    /// which keeps the profile file stable; their order has no effect.
    ///
    /// Fails if DHCPv6 and router discovery are off without a static
    /// address, because then the adapter has only its link-local address,
    /// which no setting describes, and if the result still has an error.
    pub fn from_state(state: &Ipv6State) -> Result<(Self, Vec<String>), String> {
        let mut dropped = Vec::new();
        let mut setting = Self::default();
        if !state.dhcp && !state.router_discovery && state.addresses.is_empty() {
            return Err(tr!("ipv6.dhcpv6-and-router-discovery-are").to_owned());
        }
        let automatic = state.dhcp && state.router_discovery;
        if automatic || state.addresses.is_empty() {
            let entries: Vec<String> = state
                .addresses
                .iter()
                .map(ToString::to_string)
                .chain(
                    state
                        .gateways
                        .iter()
                        .map(|g| tr!("common.gateway-with-address", g)),
                )
                .collect();
            if !entries.is_empty() {
                dropped.push(tr!(
                    "ipv6.static-entries-next-to-automatic",
                    entries = entries.join(", ")
                ));
            }
            for (on, name) in [
                (state.dhcp, "DHCPv6"),
                (state.router_discovery, tr!("ipv6.router-discovery")),
            ] {
                if !on {
                    dropped.push(tr!("ipv6.is-off-an-activation-switches", name));
                }
            }
        } else {
            setting.address_mode = Mode::Static;
            setting.addresses.clone_from(&state.addresses);
            setting.addresses.sort_by_key(|entry| entry.address);
            setting.gateways = captured_gateways(&state.gateways, &mut dropped);
            for (on, name) in [
                (state.dhcp, "DHCPv6"),
                (state.router_discovery, tr!("ipv6.router-discovery")),
            ] {
                if on {
                    dropped.push(tr!("ipv6.is-on-next-to-static", name));
                }
            }
        }
        setting.dns_servers = captured_servers(
            &state.dns_servers,
            tr!("common.dns-server"),
            is_server_address,
            &mut dropped,
        );
        if !setting.dns_servers.is_empty() {
            setting.dns_mode = Mode::Static;
        }
        if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
            return Err(error.message);
        }
        Ok((setting, dropped))
    }

    /// The state the setting asks for.
    fn wanted(&self) -> Ipv6State {
        let static_addresses = self.address_mode == Mode::Static;
        Ipv6State {
            dhcp: !static_addresses,
            router_discovery: !static_addresses,
            addresses: if static_addresses {
                self.addresses.clone()
            } else {
                Vec::new()
            },
            gateways: if static_addresses {
                self.gateways.clone()
            } else {
                Vec::new()
            },
            dns_servers: match self.dns_mode {
                Mode::Static => self.dns_servers.clone(),
                Mode::Automatic => Vec::new(),
            },
        }
    }
}

impl AddressEntry {
    /// Whether the host part of the address is not all zeros.
    fn contains_host_bits(&self) -> bool {
        mask(self.prefix_length).is_none_or(|mask| u128::from(self.address) & !mask != 0)
    }
}

/// The gateways for a captured setting, sorted by address: invalid ones and
/// duplicates left out, metrics out of range automatic.
fn captured_gateways(gateways: &[Gateway], dropped: &mut Vec<String>) -> Vec<Gateway> {
    let mut captured: Vec<Gateway> = Vec::new();
    for gateway in gateways {
        let address = gateway.address;
        if !is_host_address(address) {
            dropped.push(tr!("common.invalid-gateway-left-out", address));
        } else if captured.iter().any(|known| known.address == address) {
            dropped.push(tr!("common.second-gateway-left-out", gateway));
        } else if let Some(metric) = gateway.metric
            && metric > MAX_GATEWAY_METRIC
        {
            dropped.push(tr!(
                "common.gateway-metric-is-above-captured",
                address,
                metric,
                max_gateway_metric = MAX_GATEWAY_METRIC
            ));
            captured.push(Gateway::new(address));
        } else {
            captured.push(*gateway);
        }
    }
    captured.sort_by_key(|gateway| gateway.address);
    captured
}

/// Not unspecified (`::`), multicast (`ff00::/8`) or an IPv4-mapped address
/// (`::ffff:0:0/96`).
fn is_server_address(address: Ipv6Addr) -> bool {
    !address.is_unspecified() && !address.is_multicast() && address.to_ipv4_mapped().is_none()
}

/// A server address that is not loopback (`::1`). Link-local addresses
/// (`fe80::/10`) are allowed.
fn is_host_address(address: Ipv6Addr) -> bool {
    is_server_address(address) && !address.is_loopback()
}

/// The IPv6 configuration of an adapter that Windows restores after a
/// restart, as the platform reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ipv6State {
    /// Whether DHCPv6 may assign addresses and options.
    pub dhcp: bool,
    /// Whether the adapter takes addresses and default routes from router
    /// advertisements.
    pub router_discovery: bool,
    /// Static addresses.
    pub addresses: Vec<AddressEntry>,
    /// Static default gateways; route metric 0 is `None`.
    pub gateways: Vec<Gateway>,
    /// Static DNS servers in order. Empty means automatic DNS.
    pub dns_servers: Vec<Ipv6Addr>,
}

/// What to change so that an adapter has the state a setting asks for.
///
/// The platform carries the changes out in this order: DHCPv6 and router
/// discovery off, remove gateways and addresses, add addresses and
/// gateways, DHCPv6 and router discovery on, DNS. So an address can change
/// its prefix length, and the static entries are gone when the automatic
/// configuration starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ipv6Changes {
    /// Switch DHCPv6 on or off; None leaves it.
    pub dhcp: Option<bool>,
    /// Switch router discovery on or off; None leaves it.
    pub router_discovery: Option<bool>,
    /// Gateways to remove, found by their address.
    pub remove_gateways: Vec<Gateway>,
    /// Addresses to remove, found by their address.
    pub remove_addresses: Vec<AddressEntry>,
    /// Addresses to add.
    pub add_addresses: Vec<AddressEntry>,
    /// Gateways to add.
    pub add_gateways: Vec<Gateway>,
    /// New list of static DNS servers, empty for automatic; None leaves it.
    pub dns_servers: Option<Vec<Ipv6Addr>>,
}

impl Ipv6Changes {
    /// The changes from `state` to the state `setting` asks for.
    ///
    /// Addresses and gateways are compared as sets, DNS servers as a list,
    /// because their order is the order they are asked in. An address with
    /// another prefix length and a gateway with another metric are removed
    /// and added again.
    pub fn between(state: &Ipv6State, setting: &Ipv6Setting) -> Self {
        let wanted = setting.wanted();
        let same_gateway = |a: &Gateway, b: &Gateway| {
            a.address == b.address && a.route_metric() == b.route_metric()
        };
        Self {
            dhcp: (state.dhcp != wanted.dhcp).then_some(wanted.dhcp),
            router_discovery: (state.router_discovery != wanted.router_discovery)
                .then_some(wanted.router_discovery),
            remove_gateways: missing_in(&state.gateways, &wanted.gateways, same_gateway),
            remove_addresses: missing_in(&state.addresses, &wanted.addresses, PartialEq::eq),
            add_addresses: missing_in(&wanted.addresses, &state.addresses, PartialEq::eq),
            add_gateways: missing_in(&wanted.gateways, &state.gateways, same_gateway),
            dns_servers: (state.dns_servers != wanted.dns_servers).then_some(wanted.dns_servers),
        }
    }

    /// Whether there is nothing to change.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The changes for the step message, e.g.
    /// `DHCPv6 off; router discovery off; added fd00::10/64`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        let switch = |on: bool| {
            if on {
                tr!("common.on-lower")
            } else {
                tr!("common.off-lower")
            }
        };
        if let Some(dhcp) = self.dhcp {
            parts.push(format!("DHCPv6 {}", switch(dhcp)));
        }
        if let Some(router_discovery) = self.router_discovery {
            parts.push(tr!(
                "ipv6.router-discovery-state",
                state = switch(router_discovery)
            ));
        }
        let removed = list(
            self.remove_addresses.iter().map(ToString::to_string).chain(
                self.remove_gateways
                    .iter()
                    .map(|g| tr!("common.gateway-with-address", g)),
            ),
        );
        if !removed.is_empty() {
            parts.push(tr!("common.removed", removed));
        }
        let added = list(
            self.add_addresses.iter().map(ToString::to_string).chain(
                self.add_gateways
                    .iter()
                    .map(|g| tr!("common.gateway-with-address", g)),
            ),
        );
        if !added.is_empty() {
            parts.push(tr!("common.added", added));
        }
        if let Some(servers) = &self.dns_servers {
            parts.push(match servers.as_slice() {
                [] => tr!("ipv6.dns-servers-automatic").to_owned(),
                servers => tr!(
                    "common.dns-servers",
                    servers = list(servers.iter().map(ToString::to_string))
                ),
            });
        }
        parts.join("; ")
    }
}

/// Reads and changes the IPv6 configuration of one adapter.
pub trait Ipv6Interface {
    /// The configuration Windows restores after a restart.
    fn read(&self) -> Result<Ipv6State, String>;

    /// Carries out the changes in the order [`Ipv6Changes`] describes.
    fn write(&self, changes: &Ipv6Changes) -> Result<(), String>;
}

/// Applies the setting to an adapter: reads its configuration, changes only
/// what differs and reports the step.
///
/// Unchanged is [`StepStatus::Skipped`]. Warnings of the setting turn a
/// success into [`StepStatus::Warning`]; with nothing to change the step stays
/// skipped and names them.
pub fn apply(setting: &Ipv6Setting, interface: &impl Ipv6Interface) -> StepOutcome {
    let issues = setting.validate();
    if let Some(error) = issues.iter().find(|issue| issue.is_error()) {
        return StepOutcome::failed(error.message.clone());
    }
    let warnings: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
    let state = match interface.read() {
        Ok(state) => state,
        Err(error) => {
            return StepOutcome::failed(tr!("common.cannot-read-the-ipv6-configuration", error));
        }
    };
    let changes = Ipv6Changes::between(&state, setting);
    if changes.is_empty() {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: (!warnings.is_empty()).then(|| warnings.join("; ")),
        };
    }
    if let Err(error) = interface.write(&changes) {
        return StepOutcome::failed(tr!("ipv6.changing-the-ipv6-configuration-failed", error));
    }
    let summary = changes.summary();
    if warnings.is_empty() {
        StepOutcome {
            status: StepStatus::Succeeded,
            message: Some(summary),
        }
    } else {
        StepOutcome::warning(format!("{summary}; {}", warnings.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::setting::Severity;

    fn ip(text: &str) -> Ipv6Addr {
        text.parse().unwrap()
    }

    fn entry(text: &str) -> AddressEntry {
        let (address, prefix) = text.rsplit_once('/').unwrap();
        AddressEntry::new(ip(address), prefix.parse().unwrap())
    }

    fn static_setting(addresses: &[&str]) -> Ipv6Setting {
        Ipv6Setting {
            address_mode: Mode::Static,
            addresses: addresses.iter().map(|text| entry(text)).collect(),
            ..Ipv6Setting::default()
        }
    }

    fn errors(setting: &Ipv6Setting) -> Vec<String> {
        messages(setting, Severity::Error)
    }

    fn warnings(setting: &Ipv6Setting) -> Vec<String> {
        messages(setting, Severity::Warning)
    }

    fn messages(setting: &Ipv6Setting, severity: Severity) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .filter(|issue| issue.severity == severity)
            .map(|issue| issue.message)
            .collect()
    }

    #[test]
    fn setting_is_written_in_documented_layout() {
        let setting = Ipv6Setting {
            address_mode: Mode::Static,
            addresses: vec![entry("fd00::10/64"), entry("fd00:1::10/48")],
            gateways: vec![
                Gateway::new(ip("fe80::1")),
                Gateway {
                    address: ip("fd00::1"),
                    metric: Some(50),
                },
            ],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("fd00::53"), ip("fd00:1::53")],
        };
        let json = serde_json::to_value(&setting).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "addressMode": "static",
                "addresses": [
                    { "address": "fd00::10", "prefixLength": 64 },
                    { "address": "fd00:1::10", "prefixLength": 48 }
                ],
                "gateways": [
                    { "address": "fe80::1" },
                    { "address": "fd00::1", "metric": 50 }
                ],
                "dnsMode": "static",
                "dnsServers": ["fd00::53", "fd00:1::53"]
            })
        );
        assert_eq!(
            serde_json::from_value::<Ipv6Setting>(json).unwrap(),
            setting
        );
    }

    #[test]
    fn automatic_is_the_default_and_lists_may_be_missing() {
        let setting: Ipv6Setting = serde_json::from_str("{}").unwrap();
        assert_eq!(setting, Ipv6Setting::default());
        assert_eq!(setting.address_mode, Mode::Automatic);
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"addressMode":"automatic","dnsMode":"automatic"}"#
        );
        assert!(setting.validate().is_empty());
    }

    #[test]
    fn unknown_values_and_properties_are_rejected() {
        for text in [
            r#"{"addressMode":"dhcp"}"#,
            r#"{"winsServers":["fd00::1"]}"#,
            r#"{"addresses":[{"address":"fe80::1%12","prefixLength":64}]}"#,
            r#"{"addresses":[{"address":"192.168.0.1","prefixLength":24}]}"#,
            r#"{"addresses":[{"address":"fd00::1","prefixLength":256}]}"#,
        ] {
            assert!(
                serde_json::from_str::<Ipv6Setting>(text).is_err(),
                "{text} was accepted"
            );
        }
    }

    #[test]
    fn describe_names_addresses_and_dns() {
        assert_eq!(
            Ipv6Setting::default().describe(),
            "IPv6 automatic, DNS automatic"
        );
        let mut setting = static_setting(&["fd00::10/64"]);
        assert_eq!(setting.describe(), "IPv6 fd00::10/64, DNS automatic");
        setting.addresses.push(entry("fd00::11/64"));
        setting.dns_mode = Mode::Static;
        setting.dns_servers = vec![ip("fd00::53")];
        assert_eq!(setting.describe(), "IPv6 fd00::10/64 +1, DNS fd00::53");
    }

    #[test]
    fn valid_static_setting_has_no_issues() {
        let setting = Ipv6Setting {
            gateways: vec![
                Gateway::new(ip("fe80::1")),
                Gateway {
                    address: ip("fd00::1"),
                    metric: Some(MAX_GATEWAY_METRIC),
                },
            ],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("::1"), ip("fd00::53"), ip("fe80::53")],
            ..static_setting(&[
                "fd00::10/64",
                "2001:db8::10/128",
                "fe80::10/64",
                "2001:db8:1::/127",
            ])
        };
        assert_eq!(setting.validate(), Vec::new());
    }

    #[test]
    fn mode_and_lists_must_match() {
        let setting = Ipv6Setting {
            address_mode: Mode::Static,
            dns_mode: Mode::Static,
            ..Ipv6Setting::default()
        };
        assert_eq!(
            errors(&setting),
            [
                "static addresses need at least one address",
                "static DNS needs at least one DNS server"
            ]
        );
        let setting = Ipv6Setting {
            addresses: vec![entry("fd00::10/64")],
            gateways: vec![Gateway::new(ip("fe80::1"))],
            dns_servers: vec![ip("fd00::53")],
            ..Ipv6Setting::default()
        };
        assert_eq!(
            errors(&setting),
            [
                "addresses are only allowed with static addresses",
                "gateways are only allowed with static addresses",
                "DNS servers are only allowed with static DNS"
            ]
        );
    }

    #[test]
    fn invalid_addresses_are_errors() {
        let setting = static_setting(&[
            "fd00::10/0",
            "fd00::11/129",
            "::/64",
            "::1/128",
            "ff02::1/64",
            "::ffff:192.168.0.1/96",
            "fd00:1::/64",
        ]);
        assert_eq!(
            errors(&setting),
            [
                "fd00::10/0: the prefix length must be 1 to 128",
                "fd00::11/129: the prefix length must be 1 to 128",
                ":: cannot be the address of an adapter",
                "::1 cannot be the address of an adapter",
                "ff02::1 cannot be the address of an adapter",
                "::ffff:192.168.0.1 cannot be the address of an adapter",
                "fd00:1::/64 is the subnet-router anycast address of its network"
            ]
        );
    }

    #[test]
    fn invalid_servers_metrics_and_duplicates_are_errors() {
        let setting = Ipv6Setting {
            gateways: vec![
                Gateway::new(ip("::1")),
                Gateway::new(ip("ff02::2")),
                Gateway {
                    address: ip("fe80::1"),
                    metric: Some(0),
                },
                Gateway {
                    address: ip("fe80::1"),
                    metric: Some(MAX_GATEWAY_METRIC + 1),
                },
            ],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("::"), ip("fd00::53"), ip("fd00::53")],
            ..static_setting(&["fd00::10/64", "fd00::10/48"])
        };
        assert_eq!(
            errors(&setting),
            [
                "address fd00::10 is listed twice",
                "::1 cannot be a gateway",
                "ff02::2 cannot be a gateway",
                "gateway fe80::1: the metric must be 1 to 9999",
                "gateway fe80::1: the metric must be 1 to 9999",
                "gateway fe80::1 is listed twice",
                ":: cannot be a DNS server",
                "DNS server fd00::53 is listed twice"
            ]
        );
    }

    #[test]
    fn gateway_outside_the_networks_or_own_address_is_a_warning() {
        let setting = Ipv6Setting {
            gateways: vec![
                Gateway::new(ip("fe80::1")),
                Gateway::new(ip("fd00::1")),
                Gateway::new(ip("fd00::10")),
                Gateway::new(ip("2001:db8::1")),
            ],
            ..static_setting(&["fd00::10/64"])
        };
        assert_eq!(errors(&setting), Vec::<String>::new());
        assert_eq!(
            warnings(&setting),
            [
                "gateway fd00::10 is an address of the adapter itself",
                "gateway 2001:db8::1 is neither link-local nor in the networks of the addresses"
            ]
        );
    }

    fn state() -> Ipv6State {
        Ipv6State {
            dhcp: false,
            router_discovery: false,
            addresses: vec![entry("fd00::10/64"), entry("fd00:1::10/64")],
            gateways: vec![
                Gateway::new(ip("fe80::1")),
                Gateway {
                    address: ip("fd00::1"),
                    metric: Some(50),
                },
            ],
            dns_servers: vec![ip("fd00::53"), ip("fd00:1::53")],
        }
    }

    fn setting_of(state: &Ipv6State) -> Ipv6Setting {
        let automatic = state.dhcp && state.router_discovery;
        Ipv6Setting {
            address_mode: if automatic {
                Mode::Automatic
            } else {
                Mode::Static
            },
            addresses: state.addresses.clone(),
            gateways: state.gateways.clone(),
            dns_mode: if state.dns_servers.is_empty() {
                Mode::Automatic
            } else {
                Mode::Static
            },
            dns_servers: state.dns_servers.clone(),
        }
    }

    fn automatic_state() -> Ipv6State {
        Ipv6State {
            dhcp: true,
            router_discovery: true,
            ..Ipv6State::default()
        }
    }

    #[test]
    fn same_state_needs_no_changes() {
        let state = state();
        let mut setting = setting_of(&state);
        setting.addresses.reverse();
        setting.gateways.reverse();
        assert!(Ipv6Changes::between(&state, &setting).is_empty());
        assert!(Ipv6Changes::between(&automatic_state(), &Ipv6Setting::default()).is_empty());
    }

    #[test]
    fn addresses_and_gateways_are_compared_as_sets() {
        let state = state();
        let mut setting = setting_of(&state);
        setting.addresses[1] = entry("fd00:1::10/48");
        setting.gateways[0].metric = Some(10);
        setting.gateways.remove(1);
        let changes = Ipv6Changes::between(&state, &setting);
        assert_eq!(
            changes,
            Ipv6Changes {
                remove_gateways: state.gateways.clone(),
                remove_addresses: vec![entry("fd00:1::10/64")],
                add_addresses: vec![entry("fd00:1::10/48")],
                add_gateways: vec![Gateway {
                    address: ip("fe80::1"),
                    metric: Some(10),
                }],
                ..Ipv6Changes::default()
            }
        );
        assert_eq!(
            changes.summary(),
            "removed fd00:1::10/64, gateway fe80::1, gateway fd00::1 (metric 50); \
             added fd00:1::10/48, gateway fe80::1 (metric 10)"
        );
    }

    #[test]
    fn dns_servers_are_compared_in_order() {
        let state = state();
        let mut setting = setting_of(&state);
        setting.dns_servers.reverse();
        let changes = Ipv6Changes::between(&state, &setting);
        assert_eq!(
            changes,
            Ipv6Changes {
                dns_servers: Some(vec![ip("fd00:1::53"), ip("fd00::53")]),
                ..Ipv6Changes::default()
            }
        );
        assert_eq!(changes.summary(), "DNS servers fd00:1::53, fd00::53");
    }

    #[test]
    fn automatic_removes_static_entries_and_switches_both_on() {
        let state = state();
        let changes = Ipv6Changes::between(&state, &Ipv6Setting::default());
        assert_eq!(
            changes,
            Ipv6Changes {
                dhcp: Some(true),
                router_discovery: Some(true),
                remove_gateways: state.gateways.clone(),
                remove_addresses: state.addresses.clone(),
                dns_servers: Some(Vec::new()),
                ..Ipv6Changes::default()
            }
        );
        assert!(
            changes
                .summary()
                .starts_with("DHCPv6 on; router discovery on; removed ")
        );
        assert!(changes.summary().ends_with("; DNS servers automatic"));
    }

    #[test]
    fn static_switches_both_off() {
        let setting = static_setting(&["fd00::10/64"]);
        assert_eq!(
            Ipv6Changes::between(&automatic_state(), &setting),
            Ipv6Changes {
                dhcp: Some(false),
                router_discovery: Some(false),
                add_addresses: setting.addresses.clone(),
                ..Ipv6Changes::default()
            }
        );
        let half = Ipv6State {
            router_discovery: false,
            ..automatic_state()
        };
        assert_eq!(
            Ipv6Changes::between(&half, &Ipv6Setting::default()),
            Ipv6Changes {
                router_discovery: Some(true),
                ..Ipv6Changes::default()
            }
        );
    }

    fn captured(state: &Ipv6State) -> (Ipv6Setting, Vec<String>) {
        let (setting, dropped) = Ipv6Setting::from_state(state).unwrap();
        if dropped.is_empty() {
            assert!(
                Ipv6Changes::between(state, &setting).is_empty(),
                "{setting:?} does not describe {state:?}"
            );
        }
        (setting, dropped)
    }

    #[test]
    fn static_state_is_captured_sorted_and_unchanged() {
        let (setting, dropped) = captured(&state());
        assert_eq!(dropped, Vec::<String>::new());
        assert_eq!(
            setting,
            Ipv6Setting {
                address_mode: Mode::Static,
                addresses: vec![entry("fd00::10/64"), entry("fd00:1::10/64")],
                gateways: vec![
                    Gateway {
                        address: ip("fd00::1"),
                        metric: Some(50),
                    },
                    Gateway::new(ip("fe80::1")),
                ],
                dns_mode: Mode::Static,
                dns_servers: vec![ip("fd00::53"), ip("fd00:1::53")],
            }
        );
    }

    #[test]
    fn automatic_state_is_captured_without_static_entries() {
        let (setting, dropped) = captured(&automatic_state());
        assert_eq!(setting, Ipv6Setting::default());
        assert!(dropped.is_empty());

        let state = Ipv6State {
            dhcp: true,
            router_discovery: true,
            dns_servers: Vec::new(),
            ..state()
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(setting, Ipv6Setting::default());
        assert_eq!(
            dropped,
            [
                "static entries next to automatic configuration left out: fd00::10/64, \
                 fd00:1::10/64, gateway fe80::1, gateway fd00::1 (metric 50)"
            ]
        );
    }

    #[test]
    fn switches_the_setting_changes_are_named() {
        let state = Ipv6State {
            router_discovery: true,
            ..state()
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(setting.address_mode, Mode::Static);
        assert_eq!(
            dropped,
            ["router discovery is on next to static addresses, an activation switches it off"]
        );

        let (setting, dropped) = captured(&Ipv6State {
            dhcp: true,
            ..Ipv6State::default()
        });
        assert_eq!(setting, Ipv6Setting::default());
        assert_eq!(
            dropped,
            ["router discovery is off, an activation switches it on"]
        );
    }

    #[test]
    fn both_off_without_address_cannot_be_captured() {
        assert_eq!(
            Ipv6Setting::from_state(&Ipv6State::default()),
            Err(
                "DHCPv6 and router discovery are off, but the adapter has no static address"
                    .to_owned()
            )
        );
    }

    #[test]
    fn invalid_and_duplicate_entries_are_left_out() {
        let state = Ipv6State {
            addresses: vec![entry("fd00::10/64")],
            gateways: vec![
                Gateway::new(ip("fe80::1")),
                Gateway {
                    address: ip("fe80::1"),
                    metric: Some(5),
                },
                Gateway::new(ip("::")),
                Gateway {
                    address: ip("fd00::1"),
                    metric: Some(10_000),
                },
            ],
            dns_servers: vec![ip("::"), ip("fd00::53"), ip("fd00::53")],
            ..Ipv6State::default()
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(
            setting.gateways,
            [Gateway::new(ip("fd00::1")), Gateway::new(ip("fe80::1"))]
        );
        assert_eq!(setting.dns_servers, [ip("fd00::53")]);
        assert_eq!(
            dropped,
            [
                "second gateway fe80::1 (metric 5) left out",
                "invalid gateway :: left out",
                "gateway fd00::1: metric 10000 is above 9999, captured as automatic",
                "invalid DNS server entry :: left out",
                "DNS server fd00::53 listed twice, second left out",
            ]
        );
    }

    #[test]
    fn state_with_an_error_cannot_be_captured() {
        let state = Ipv6State {
            addresses: vec![entry("fd00::/64")],
            ..Ipv6State::default()
        };
        assert_eq!(
            Ipv6Setting::from_state(&state),
            Err("fd00::/64 is the subnet-router anycast address of its network".to_owned())
        );
    }

    /// Adapter in memory that records the changes written to it.
    struct FakeInterface {
        state: Result<Ipv6State, String>,
        write: Result<(), String>,
        written: RefCell<Vec<Ipv6Changes>>,
    }

    impl FakeInterface {
        fn new(state: Ipv6State) -> Self {
            Self {
                state: Ok(state),
                write: Ok(()),
                written: RefCell::new(Vec::new()),
            }
        }
    }

    impl Ipv6Interface for FakeInterface {
        fn read(&self) -> Result<Ipv6State, String> {
            self.state.clone()
        }

        fn write(&self, changes: &Ipv6Changes) -> Result<(), String> {
            self.written.borrow_mut().push(changes.clone());
            self.write.clone()
        }
    }

    #[test]
    fn unchanged_configuration_is_skipped() {
        let interface = FakeInterface::new(state());
        assert_eq!(
            apply(&setting_of(&state()), &interface),
            StepOutcome::skipped()
        );
        assert!(interface.written.borrow().is_empty());
    }

    #[test]
    fn changes_are_written_and_named() {
        let interface = FakeInterface::new(automatic_state());
        let outcome = apply(&static_setting(&["fd00::10/64"]), &interface);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.as_deref(),
            Some("DHCPv6 off; router discovery off; added fd00::10/64")
        );
        assert_eq!(interface.written.borrow().len(), 1);
    }

    #[test]
    fn warnings_are_reported_also_when_skipped() {
        let mut state = state();
        state.gateways = vec![Gateway::new(ip("2001:db8::1"))];
        let setting = setting_of(&state);
        let warning =
            "gateway 2001:db8::1 is neither link-local nor in the networks of the addresses";
        let outcome = apply(&setting, &FakeInterface::new(state.clone()));
        assert_eq!(outcome.status, StepStatus::Skipped);
        assert_eq!(outcome.message.as_deref(), Some(warning));

        state.dns_servers.clear();
        let outcome = apply(&setting, &FakeInterface::new(state));
        assert_eq!(outcome.status, StepStatus::Warning);
        assert_eq!(
            outcome.message,
            Some(format!("DNS servers fd00::53, fd00:1::53; {warning}"))
        );
    }

    #[test]
    fn errors_fail_the_step() {
        assert_eq!(
            apply(&static_setting(&[]), &FakeInterface::new(state())),
            StepOutcome::failed("static addresses need at least one address")
        );
        let interface = FakeInterface {
            state: Err("no IPv6 interface".to_owned()),
            ..FakeInterface::new(state())
        };
        assert_eq!(
            apply(&Ipv6Setting::default(), &interface),
            StepOutcome::failed("cannot read the IPv6 configuration: no IPv6 interface")
        );
        let interface = FakeInterface {
            write: Err("access denied".to_owned()),
            ..FakeInterface::new(automatic_state())
        };
        assert_eq!(
            apply(&static_setting(&["fd00::10/64"]), &interface),
            StepOutcome::failed("changing the IPv6 configuration failed: access denied")
        );
    }
}
