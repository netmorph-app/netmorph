// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! IPv4 configuration of a network adapter.
//!
//! - [`Ipv4Setting`] is the setting kind `ipv4`: DHCP or static, separately
//!   for the addresses and for DNS, with gateways and WINS servers.
//!   [`Ipv4Setting::validate`] finds errors and warnings.
//! - [`Ipv4State`] is the configuration an adapter has, as the platform
//!   reads it. [`Ipv4Changes::between`] compares it with a setting,
//!   [`Ipv4Setting::from_state`] turns it into a setting.
//! - [`apply`] reads, compares and writes through an [`Ipv4Interface`] and
//!   reports the step; unchanged values are skipped.
//!
//! Design: docs/network.md#setting-ipv4, capturing in
//! docs/network.md#capturing-the-current-settings.

use std::collections::HashSet;
use std::fmt;
use std::net::Ipv4Addr;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::setting::SettingIssue;

/// Most WINS servers an adapter takes.
pub const MAX_WINS_SERVERS: usize = 2;

/// Largest metric of a gateway.
pub const MAX_GATEWAY_METRIC: u16 = 9999;

/// Where a part of the configuration comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// From a DHCP server.
    #[default]
    Dhcp,
    /// From the setting.
    Static,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dhcp => "DHCP",
            Self::Static => tr!("common.static"),
        })
    }
}

/// An address of the adapter with the length of its network prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddressEntry {
    /// The address.
    pub address: Ipv4Addr,
    /// Length of the network prefix, 1 to 32. The subnet mask
    /// 255.255.255.0 is 24, see [`mask_from_prefix`].
    pub prefix_length: u8,
}

impl AddressEntry {
    /// The address with the given prefix length.
    pub const fn new(address: Ipv4Addr, prefix_length: u8) -> Self {
        Self {
            address,
            prefix_length,
        }
    }

    /// Whether `other` lies in the subnet of this address. False for an
    /// invalid prefix length.
    pub fn contains(&self, other: Ipv4Addr) -> bool {
        mask_from_prefix(self.prefix_length).is_some_and(|mask| {
            let mask = u32::from(mask);
            u32::from(self.address) & mask == u32::from(other) & mask
        })
    }
}

impl fmt::Display for AddressEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix_length)
    }
}

/// A default gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Gateway {
    /// Address of the router.
    pub address: Ipv4Addr,
    /// Route metric, 1 to [`MAX_GATEWAY_METRIC`]. Windows adds the metric of
    /// the interface. None is automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<u16>,
}

impl Gateway {
    /// A gateway with automatic metric.
    pub const fn new(address: Ipv4Addr) -> Self {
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

/// The subnet mask of a prefix length from 0 to 32: 24 is 255.255.255.0.
pub fn mask_from_prefix(prefix_length: u8) -> Option<Ipv4Addr> {
    match prefix_length {
        0 => Some(Ipv4Addr::UNSPECIFIED),
        1..=32 => Some(Ipv4Addr::from(u32::MAX << (32 - u32::from(prefix_length)))),
        _ => None,
    }
}

/// The prefix length of a subnet mask: 255.255.255.0 is 24. None if the ones
/// of the mask are not contiguous, as in 255.0.255.0.
pub fn prefix_from_mask(mask: Ipv4Addr) -> Option<u8> {
    let bits = u32::from(mask);
    let ones = bits.leading_ones();
    (bits.count_ones() == ones).then(|| u8::try_from(ones).unwrap_or(32))
}

/// The setting kind `ipv4`: the complete IPv4 configuration of the adapter
/// of its subprofile.
///
/// Static addresses, gateways, DNS and WINS servers the adapter has and the
/// setting does not list are removed. In the file:
///
/// ```json
/// { "kind": "ipv4", "addressMode": "static",
///   "addresses": [{ "address": "192.168.0.10", "prefixLength": 24 }],
///   "gateways": [{ "address": "192.168.0.1", "metric": 50 }],
///   "dnsMode": "static", "dnsServers": ["192.168.0.1"],
///   "winsServers": ["192.168.0.5"], "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ipv4Setting {
    /// DHCP or static addresses.
    #[serde(default)]
    pub address_mode: Mode,
    /// Static addresses, only with [`Mode::Static`], at least one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<AddressEntry>,
    /// Default gateways, only with static addresses, may be empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gateways: Vec<Gateway>,
    /// DNS servers from DHCP or static, independent of the addresses.
    #[serde(default)]
    pub dns_mode: Mode,
    /// Static DNS servers in the order they are asked, only with
    /// [`Mode::Static`], at least one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns_servers: Vec<Ipv4Addr>,
    /// WINS servers in the order they are asked, at most
    /// [`MAX_WINS_SERVERS`], with DHCP too. Empty removes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wins_servers: Vec<Ipv4Addr>,
}

impl Ipv4Setting {
    /// Title of the step, e.g. `IPv4 192.168.0.10/24 +1, DNS DHCP`.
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
        tr!("ipv4.ipv4-dns", addresses, dns)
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
        check_wins(&self.wins_servers, &mut issues);
        issues
    }

    fn check_addresses(&self, issues: &mut Vec<SettingIssue>) {
        match self.address_mode {
            Mode::Dhcp if !self.addresses.is_empty() => issues.push(SettingIssue::error(tr!(
                "common.addresses-are-only-allowed-with"
            ))),
            Mode::Static if self.addresses.is_empty() => issues.push(SettingIssue::error(tr!(
                "common.static-addresses-need-at-least"
            ))),
            Mode::Dhcp | Mode::Static => {}
        }
        for entry in &self.addresses {
            let address = entry.address;
            if !(1..=32).contains(&entry.prefix_length) {
                issues.push(SettingIssue::error(tr!(
                    "ipv4.the-prefix-length-must-be",
                    entry
                )));
            } else if !is_host_address(address) {
                issues.push(SettingIssue::error(tr!(
                    "common.cannot-be-the-address-of",
                    address
                )));
            } else if entry.prefix_length <= 30 {
                let host_bits = u32::MAX >> entry.prefix_length;
                let host = u32::from(address) & host_bits;
                if host == 0 {
                    issues.push(SettingIssue::error(tr!(
                        "ipv4.is-the-address-of-the",
                        entry
                    )));
                } else if host == host_bits {
                    issues.push(SettingIssue::error(tr!(
                        "ipv4.is-the-broadcast-address-of",
                        entry
                    )));
                }
            }
        }
        check_duplicates(
            self.addresses.iter().map(|entry| entry.address),
            tr!("common.address-lower"),
            issues,
        );
    }

    fn check_gateways(&self, issues: &mut Vec<SettingIssue>) {
        if self.address_mode == Mode::Dhcp && !self.gateways.is_empty() {
            issues.push(SettingIssue::error(tr!(
                "common.gateways-are-only-allowed-with"
            )));
        }
        for gateway in &self.gateways {
            let address = gateway.address;
            if !is_server_address(address) || address.is_loopback() {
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
                && !self.addresses.iter().any(|entry| entry.contains(address))
            {
                issues.push(SettingIssue::warning(tr!(
                    "ipv4.gateway-is-outside-the-networks",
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
            Mode::Dhcp if !self.dns_servers.is_empty() => issues.push(SettingIssue::error(tr!(
                "common.dns-servers-are-only-allowed"
            ))),
            Mode::Static if self.dns_servers.is_empty() => {
                issues.push(SettingIssue::error(tr!("common.static-dns-needs-at-least")))
            }
            Mode::Dhcp | Mode::Static => {}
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
    /// current settings", with what it leaves out.
    ///
    /// For a state the setting can express completely,
    /// [`Ipv4Changes::between`] finds nothing to change. Left out, each with
    /// a message:
    ///
    /// - static addresses and gateways next to DHCP, which an activation
    ///   removes
    /// - server entries that are no valid server address, such as entries
    ///   the platform could not read, and duplicates
    /// - WINS servers after the second
    ///
    /// A gateway metric beyond [`MAX_GATEWAY_METRIC`] becomes automatic,
    /// also with a message. Addresses and gateways are sorted by address,
    /// which keeps the profile file stable; their order has no effect.
    ///
    /// Fails if DHCP is off without a static address, because then Windows
    /// assigns an APIPA address that no setting describes, and if the result
    /// still has an error.
    pub fn from_state(state: &Ipv4State) -> Result<(Self, Vec<String>), String> {
        let mut dropped = Vec::new();
        let mut setting = Self::default();
        if state.dhcp {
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
                    "ipv4.static-entries-next-to-dhcp",
                    entries = entries.join(", ")
                ));
            }
        } else {
            if state.addresses.is_empty() {
                return Err(tr!("ipv4.dhcp-is-off-but-the").to_owned());
            }
            setting.address_mode = Mode::Static;
            setting.addresses.clone_from(&state.addresses);
            setting.addresses.sort_by_key(|entry| entry.address);
            setting.gateways = captured_gateways(&state.gateways, &mut dropped);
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
        setting.wins_servers = captured_servers(
            &state.wins_servers,
            tr!("common.wins-server"),
            |server| is_server_address(server) && !server.is_loopback(),
            &mut dropped,
        );
        if setting.wins_servers.len() > MAX_WINS_SERVERS {
            let rest: Vec<String> = setting
                .wins_servers
                .split_off(MAX_WINS_SERVERS)
                .iter()
                .map(ToString::to_string)
                .collect();
            dropped.push(tr!(
                "ipv4.at-most-wins-servers-are",
                max_wins_servers = MAX_WINS_SERVERS,
                rest = rest.join(", ")
            ));
        }
        if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
            return Err(error.message);
        }
        Ok((setting, dropped))
    }

    /// The state the setting asks for.
    fn wanted(&self) -> Ipv4State {
        let static_addresses = self.address_mode == Mode::Static;
        Ipv4State {
            dhcp: !static_addresses,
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
                Mode::Dhcp => Vec::new(),
            },
            wins_servers: self.wins_servers.clone(),
        }
    }
}

/// The gateways for a captured setting, sorted by address: invalid ones and
/// duplicates left out, metrics out of range automatic.
fn captured_gateways(gateways: &[Gateway], dropped: &mut Vec<String>) -> Vec<Gateway> {
    let mut captured: Vec<Gateway> = Vec::new();
    for gateway in gateways {
        let address = gateway.address;
        if !is_server_address(address) || address.is_loopback() {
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

/// The servers for a captured setting in their order: invalid ones and
/// duplicates left out.
pub(crate) fn captured_servers<A: Copy + PartialEq + fmt::Display>(
    servers: &[A],
    what: &str,
    valid: impl Fn(A) -> bool,
    dropped: &mut Vec<String>,
) -> Vec<A> {
    let mut captured = Vec::new();
    for &server in servers {
        if !valid(server) {
            dropped.push(tr!("ipv4.invalid-entry-left-out", what, server));
        } else if captured.contains(&server) {
            dropped.push(tr!("ipv4.listed-twice-second-left-out", what, server));
        } else {
            captured.push(server);
        }
    }
    captured
}

fn check_wins(servers: &[Ipv4Addr], issues: &mut Vec<SettingIssue>) {
    if servers.len() > MAX_WINS_SERVERS {
        issues.push(SettingIssue::error(tr!(
            "ipv4.at-most-wins-servers-are-possible",
            max_wins_servers = MAX_WINS_SERVERS
        )));
    }
    for &server in servers {
        if !is_server_address(server) || server.is_loopback() {
            issues.push(SettingIssue::error(tr!(
                "ipv4.cannot-be-a-wins-server",
                server
            )));
        }
    }
    check_duplicates(servers.iter().copied(), tr!("common.wins-server"), issues);
}

/// An error for every address listed more than once.
pub(crate) fn check_duplicates<A: Copy + Eq + std::hash::Hash + fmt::Display>(
    addresses: impl Iterator<Item = A>,
    what: &str,
    issues: &mut Vec<SettingIssue>,
) {
    let mut seen = HashSet::new();
    let mut reported = HashSet::new();
    for address in addresses {
        if !seen.insert(address) && reported.insert(address) {
            issues.push(SettingIssue::error(tr!(
                "ipv4.is-listed-twice",
                what,
                address
            )));
        }
    }
}

/// Not in 0.0.0.0/8, multicast (224.0.0.0/4) or 240.0.0.0/4, which includes
/// the limited broadcast 255.255.255.255.
fn is_server_address(address: Ipv4Addr) -> bool {
    let first = address.octets()[0];
    first != 0 && !address.is_multicast() && first < 240
}

/// A server address that is not loopback. Link-local addresses
/// (169.254.0.0/16) are allowed: some devices use them as delivered.
fn is_host_address(address: Ipv4Addr) -> bool {
    is_server_address(address) && !address.is_loopback()
}

/// The IPv4 configuration of an adapter that Windows restores after a
/// restart, as the platform reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ipv4State {
    /// Whether the addresses come from DHCP.
    pub dhcp: bool,
    /// Static addresses.
    pub addresses: Vec<AddressEntry>,
    /// Static default gateways; route metric 0 is `None`.
    pub gateways: Vec<Gateway>,
    /// Static DNS servers in order. Empty means DNS from DHCP.
    pub dns_servers: Vec<Ipv4Addr>,
    /// Static WINS servers in order.
    pub wins_servers: Vec<Ipv4Addr>,
}

/// What to change so that an adapter has the state a setting asks for.
///
/// The platform carries the changes out in this order: DHCP off, remove
/// gateways and addresses, add addresses and gateways, DHCP on, DNS, WINS.
/// So an address can change its prefix length, and the static entries are
/// gone when DHCP is switched on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ipv4Changes {
    /// Switch DHCP on or off; None leaves it.
    pub dhcp: Option<bool>,
    /// Gateways to remove, found by their address.
    pub remove_gateways: Vec<Gateway>,
    /// Addresses to remove, found by their address.
    pub remove_addresses: Vec<AddressEntry>,
    /// Addresses to add.
    pub add_addresses: Vec<AddressEntry>,
    /// Gateways to add.
    pub add_gateways: Vec<Gateway>,
    /// New list of static DNS servers, empty for DHCP; None leaves it.
    pub dns_servers: Option<Vec<Ipv4Addr>>,
    /// New list of WINS servers; None leaves it.
    pub wins_servers: Option<Vec<Ipv4Addr>>,
}

impl Ipv4Changes {
    /// The changes from `state` to the state `setting` asks for.
    ///
    /// Addresses and gateways are compared as sets, DNS and WINS servers as
    /// lists, because their order is the order they are asked in. An address
    /// with another prefix length and a gateway with another metric are
    /// removed and added again.
    pub fn between(state: &Ipv4State, setting: &Ipv4Setting) -> Self {
        let wanted = setting.wanted();
        let same_gateway = |a: &Gateway, b: &Gateway| {
            a.address == b.address && a.route_metric() == b.route_metric()
        };
        Self {
            dhcp: (state.dhcp != wanted.dhcp).then_some(wanted.dhcp),
            remove_gateways: missing_in(&state.gateways, &wanted.gateways, same_gateway),
            remove_addresses: missing_in(&state.addresses, &wanted.addresses, PartialEq::eq),
            add_addresses: missing_in(&wanted.addresses, &state.addresses, PartialEq::eq),
            add_gateways: missing_in(&wanted.gateways, &state.gateways, same_gateway),
            dns_servers: (state.dns_servers != wanted.dns_servers).then_some(wanted.dns_servers),
            wins_servers: (state.wins_servers != wanted.wins_servers)
                .then_some(wanted.wins_servers),
        }
    }

    /// Whether there is nothing to change.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The changes for the step message, e.g.
    /// `DHCP off; added 192.168.0.10/24; DNS servers 192.168.0.1`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(dhcp) = self.dhcp {
            parts.push(tr!(
                "ipv4.dhcp",
                state = if dhcp {
                    tr!("common.on-lower")
                } else {
                    tr!("common.off-lower")
                }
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
                [] => tr!("ipv4.dns-servers-from-dhcp").to_owned(),
                servers => tr!(
                    "common.dns-servers",
                    servers = list(servers.iter().map(ToString::to_string))
                ),
            });
        }
        if let Some(servers) = &self.wins_servers {
            parts.push(match servers.as_slice() {
                [] => tr!("ipv4.wins-servers-removed").to_owned(),
                servers => tr!(
                    "ipv4.wins-servers",
                    servers = list(servers.iter().map(ToString::to_string))
                ),
            });
        }
        parts.join("; ")
    }
}

/// The items that have no counterpart in `other`.
pub(crate) fn missing_in<T: Copy>(
    items: &[T],
    other: &[T],
    same: impl Fn(&T, &T) -> bool,
) -> Vec<T> {
    items
        .iter()
        .filter(|item| !other.iter().any(|candidate| same(item, candidate)))
        .copied()
        .collect()
}

/// The items separated by commas.
pub(crate) fn list(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(", ")
}

/// Reads and changes the IPv4 configuration of one adapter.
pub trait Ipv4Interface {
    /// The configuration Windows restores after a restart.
    fn read(&self) -> Result<Ipv4State, String>;

    /// Carries out the changes in the order [`Ipv4Changes`] describes.
    fn write(&self, changes: &Ipv4Changes) -> Result<(), String>;
}

/// Applies the setting to an adapter: reads its configuration, changes only
/// what differs and reports the step.
///
/// Unchanged is [`StepStatus::Skipped`]. Warnings of the setting turn a
/// success into [`StepStatus::Warning`]; with nothing to change the step stays
/// skipped and names them.
pub fn apply(setting: &Ipv4Setting, interface: &impl Ipv4Interface) -> StepOutcome {
    let issues = setting.validate();
    if let Some(error) = issues.iter().find(|issue| issue.is_error()) {
        return StepOutcome::failed(error.message.clone());
    }
    let warnings: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
    let state = match interface.read() {
        Ok(state) => state,
        Err(error) => {
            return StepOutcome::failed(tr!("common.cannot-read-the-ipv4-configuration", error));
        }
    };
    let changes = Ipv4Changes::between(&state, setting);
    if changes.is_empty() {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: (!warnings.is_empty()).then(|| warnings.join("; ")),
        };
    }
    if let Err(error) = interface.write(&changes) {
        return StepOutcome::failed(tr!("ipv4.changing-the-ipv4-configuration-failed", error));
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

    fn ip(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    fn entry(text: &str) -> AddressEntry {
        let (address, prefix) = text.split_once('/').unwrap();
        AddressEntry::new(ip(address), prefix.parse().unwrap())
    }

    fn static_setting(addresses: &[&str]) -> Ipv4Setting {
        Ipv4Setting {
            address_mode: Mode::Static,
            addresses: addresses.iter().map(|text| entry(text)).collect(),
            ..Ipv4Setting::default()
        }
    }

    fn errors(setting: &Ipv4Setting) -> Vec<String> {
        messages(setting, Severity::Error)
    }

    fn warnings(setting: &Ipv4Setting) -> Vec<String> {
        messages(setting, Severity::Warning)
    }

    fn messages(setting: &Ipv4Setting, severity: Severity) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .filter(|issue| issue.severity == severity)
            .map(|issue| issue.message)
            .collect()
    }

    #[test]
    fn masks_and_prefix_lengths_convert() {
        assert_eq!(mask_from_prefix(24), Some(ip("255.255.255.0")));
        assert_eq!(mask_from_prefix(1), Some(ip("128.0.0.0")));
        assert_eq!(mask_from_prefix(32), Some(ip("255.255.255.255")));
        assert_eq!(mask_from_prefix(0), Some(ip("0.0.0.0")));
        assert_eq!(mask_from_prefix(33), None);
        assert_eq!(prefix_from_mask(ip("255.255.255.0")), Some(24));
        assert_eq!(prefix_from_mask(ip("255.255.240.0")), Some(20));
        assert_eq!(prefix_from_mask(ip("255.255.255.255")), Some(32));
        assert_eq!(prefix_from_mask(ip("0.0.0.0")), Some(0));
        assert_eq!(prefix_from_mask(ip("255.0.255.0")), None);
        assert_eq!(prefix_from_mask(ip("0.255.255.255")), None);
    }

    #[test]
    fn addresses_are_read_strictly() {
        for text in [
            "10.1",
            "010.0.0.1",
            "1.2.3.4.5",
            "256.0.0.1",
            " 1.2.3.4",
            "1.2.3.4/24",
        ] {
            assert!(
                serde_json::from_str::<Ipv4Addr>(&format!("\"{text}\"")).is_err(),
                "{text} was accepted"
            );
        }
        assert_eq!(
            serde_json::from_str::<Ipv4Addr>("\"192.168.0.1\"").unwrap(),
            ip("192.168.0.1")
        );
    }

    #[test]
    fn setting_is_written_in_documented_layout() {
        let setting = Ipv4Setting {
            address_mode: Mode::Static,
            addresses: vec![entry("192.168.0.10/24"), entry("10.0.0.10/8")],
            gateways: vec![
                Gateway::new(ip("192.168.0.1")),
                Gateway {
                    address: ip("10.0.0.1"),
                    metric: Some(50),
                },
            ],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("192.168.0.1"), ip("10.0.0.1")],
            wins_servers: vec![ip("192.168.0.5")],
        };
        let json = serde_json::to_value(&setting).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "addressMode": "static",
                "addresses": [
                    { "address": "192.168.0.10", "prefixLength": 24 },
                    { "address": "10.0.0.10", "prefixLength": 8 }
                ],
                "gateways": [
                    { "address": "192.168.0.1" },
                    { "address": "10.0.0.1", "metric": 50 }
                ],
                "dnsMode": "static",
                "dnsServers": ["192.168.0.1", "10.0.0.1"],
                "winsServers": ["192.168.0.5"]
            })
        );
        assert_eq!(
            serde_json::from_value::<Ipv4Setting>(json).unwrap(),
            setting
        );
    }

    #[test]
    fn dhcp_is_the_default_and_lists_may_be_missing() {
        let setting: Ipv4Setting = serde_json::from_str("{}").unwrap();
        assert_eq!(setting, Ipv4Setting::default());
        assert_eq!(setting.address_mode, Mode::Dhcp);
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"addressMode":"dhcp","dnsMode":"dhcp"}"#
        );
        assert!(setting.validate().is_empty());
    }

    #[test]
    fn unknown_mode_and_property_are_rejected() {
        assert!(serde_json::from_str::<Ipv4Setting>(r#"{"addressMode":"auto"}"#).is_err());
        assert!(
            serde_json::from_str::<Ipv4Setting>(
                r#"{"addresses":[{"address":"1.2.3.4","prefixLength":8,"mask":"255.0.0.0"}]}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<Ipv4Setting>(
                r#"{"addresses":[{"address":"1.2.3.4","prefixLength":256}]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn describe_names_addresses_and_dns() {
        assert_eq!(Ipv4Setting::default().describe(), "IPv4 DHCP, DNS DHCP");
        let mut setting = static_setting(&["192.168.0.10/24"]);
        assert_eq!(setting.describe(), "IPv4 192.168.0.10/24, DNS DHCP");
        setting.addresses.push(entry("10.0.0.10/8"));
        setting.addresses.push(entry("10.0.0.11/8"));
        setting.dns_mode = Mode::Static;
        setting.dns_servers = vec![ip("192.168.0.1"), ip("10.0.0.1")];
        assert_eq!(
            setting.describe(),
            "IPv4 192.168.0.10/24 +2, DNS 192.168.0.1"
        );
    }

    #[test]
    fn valid_static_setting_has_no_issues() {
        let setting = Ipv4Setting {
            gateways: vec![Gateway {
                address: ip("192.168.0.1"),
                metric: Some(MAX_GATEWAY_METRIC),
            }],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("127.0.0.1"), ip("192.168.0.1")],
            wins_servers: vec![ip("192.168.0.5"), ip("192.168.0.6")],
            ..static_setting(&["192.168.0.10/24", "169.254.1.1/16", "10.0.0.1/32"])
        };
        assert_eq!(setting.validate(), Vec::new());
    }

    #[test]
    fn mode_and_lists_must_match() {
        let mut setting = Ipv4Setting {
            address_mode: Mode::Static,
            dns_mode: Mode::Static,
            ..Ipv4Setting::default()
        };
        assert_eq!(
            errors(&setting),
            [
                "static addresses need at least one address",
                "static DNS needs at least one DNS server"
            ]
        );
        setting = Ipv4Setting {
            addresses: vec![entry("192.168.0.10/24")],
            gateways: vec![Gateway::new(ip("192.168.0.1"))],
            dns_servers: vec![ip("192.168.0.1")],
            ..Ipv4Setting::default()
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
            "192.168.0.10/0",
            "192.168.0.11/33",
            "0.1.2.3/8",
            "127.0.0.2/8",
            "224.0.0.1/4",
            "240.0.0.1/4",
            "255.255.255.255/32",
            "192.168.1.0/24",
            "192.168.2.255/24",
        ]);
        assert_eq!(
            errors(&setting),
            [
                "192.168.0.10/0: the prefix length must be 1 to 32",
                "192.168.0.11/33: the prefix length must be 1 to 32",
                "0.1.2.3 cannot be the address of an adapter",
                "127.0.0.2 cannot be the address of an adapter",
                "224.0.0.1 cannot be the address of an adapter",
                "240.0.0.1 cannot be the address of an adapter",
                "255.255.255.255 cannot be the address of an adapter",
                "192.168.1.0/24 is the address of the network itself",
                "192.168.2.255/24 is the broadcast address of its network"
            ]
        );
    }

    #[test]
    fn small_networks_have_no_network_and_broadcast_address() {
        let setting = static_setting(&["10.0.0.0/31", "10.0.0.3/31", "10.0.0.4/32"]);
        assert_eq!(errors(&setting), Vec::<String>::new());
        let setting = static_setting(&["10.0.0.4/30", "10.0.0.11/30"]);
        assert_eq!(errors(&setting).len(), 2);
    }

    #[test]
    fn invalid_servers_and_metrics_are_errors() {
        let setting = Ipv4Setting {
            gateways: vec![
                Gateway::new(ip("127.0.0.1")),
                Gateway::new(ip("0.0.0.0")),
                Gateway {
                    address: ip("192.168.0.1"),
                    metric: Some(0),
                },
                Gateway {
                    address: ip("192.168.0.2"),
                    metric: Some(MAX_GATEWAY_METRIC + 1),
                },
            ],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("239.1.1.1"), ip("255.255.255.255")],
            wins_servers: vec![ip("127.0.0.1")],
            ..static_setting(&["192.168.0.10/24"])
        };
        assert_eq!(
            errors(&setting),
            [
                "127.0.0.1 cannot be a gateway",
                "0.0.0.0 cannot be a gateway",
                "gateway 192.168.0.1: the metric must be 1 to 9999",
                "gateway 192.168.0.2: the metric must be 1 to 9999",
                "239.1.1.1 cannot be a DNS server",
                "255.255.255.255 cannot be a DNS server",
                "127.0.0.1 cannot be a WINS server"
            ]
        );
    }

    #[test]
    fn duplicates_and_too_many_wins_servers_are_errors() {
        let setting = Ipv4Setting {
            gateways: vec![
                Gateway::new(ip("192.168.0.1")),
                Gateway {
                    address: ip("192.168.0.1"),
                    metric: Some(5),
                },
            ],
            dns_mode: Mode::Static,
            dns_servers: vec![ip("192.168.0.1"), ip("192.168.0.1"), ip("192.168.0.1")],
            wins_servers: vec![ip("192.168.0.5"), ip("192.168.0.6"), ip("192.168.0.5")],
            ..static_setting(&["192.168.0.10/24", "192.168.0.10/16"])
        };
        assert_eq!(
            errors(&setting),
            [
                "address 192.168.0.10 is listed twice",
                "gateway 192.168.0.1 is listed twice",
                "DNS server 192.168.0.1 is listed twice",
                "at most 2 WINS servers are possible",
                "WINS server 192.168.0.5 is listed twice"
            ]
        );
    }

    #[test]
    fn gateway_outside_the_networks_or_own_address_is_a_warning() {
        let setting = Ipv4Setting {
            gateways: vec![
                Gateway::new(ip("10.0.0.1")),
                Gateway::new(ip("192.168.0.10")),
                Gateway::new(ip("172.16.0.1")),
            ],
            ..static_setting(&["192.168.0.10/24", "10.0.0.10/8"])
        };
        assert_eq!(errors(&setting), Vec::<String>::new());
        assert_eq!(
            warnings(&setting),
            [
                "gateway 192.168.0.10 is an address of the adapter itself",
                "gateway 172.16.0.1 is outside the networks of the addresses"
            ]
        );
    }

    fn state() -> Ipv4State {
        Ipv4State {
            dhcp: false,
            addresses: vec![entry("192.168.0.10/24"), entry("10.0.0.10/8")],
            gateways: vec![
                Gateway::new(ip("192.168.0.1")),
                Gateway {
                    address: ip("10.0.0.1"),
                    metric: Some(50),
                },
            ],
            dns_servers: vec![ip("192.168.0.1"), ip("10.0.0.1")],
            wins_servers: vec![ip("192.168.0.5")],
        }
    }

    fn setting_of(state: &Ipv4State) -> Ipv4Setting {
        Ipv4Setting {
            address_mode: if state.dhcp { Mode::Dhcp } else { Mode::Static },
            addresses: state.addresses.clone(),
            gateways: state.gateways.clone(),
            dns_mode: if state.dns_servers.is_empty() {
                Mode::Dhcp
            } else {
                Mode::Static
            },
            dns_servers: state.dns_servers.clone(),
            wins_servers: state.wins_servers.clone(),
        }
    }

    #[test]
    fn same_state_needs_no_changes() {
        let state = state();
        let mut setting = setting_of(&state);
        setting.addresses.reverse();
        setting.gateways.reverse();
        assert!(Ipv4Changes::between(&state, &setting).is_empty());
    }

    #[test]
    fn addresses_and_gateways_are_compared_as_sets() {
        let state = state();
        let mut setting = setting_of(&state);
        setting.addresses[1] = entry("10.0.0.10/16");
        setting.addresses.push(entry("172.16.0.10/16"));
        setting.gateways[0].metric = Some(10);
        setting.gateways.remove(1);
        let changes = Ipv4Changes::between(&state, &setting);
        assert_eq!(
            changes,
            Ipv4Changes {
                remove_gateways: state.gateways.clone(),
                remove_addresses: vec![entry("10.0.0.10/8")],
                add_addresses: vec![entry("10.0.0.10/16"), entry("172.16.0.10/16")],
                add_gateways: vec![Gateway {
                    address: ip("192.168.0.1"),
                    metric: Some(10),
                }],
                ..Ipv4Changes::default()
            }
        );
        assert_eq!(
            changes.summary(),
            "removed 10.0.0.10/8, gateway 192.168.0.1, gateway 10.0.0.1 (metric 50); \
             added 10.0.0.10/16, 172.16.0.10/16, gateway 192.168.0.1 (metric 10)"
        );
    }

    #[test]
    fn servers_are_compared_in_order() {
        let state = state();
        let mut setting = setting_of(&state);
        setting.dns_servers.reverse();
        setting.wins_servers.clear();
        let changes = Ipv4Changes::between(&state, &setting);
        assert_eq!(
            changes,
            Ipv4Changes {
                dns_servers: Some(vec![ip("10.0.0.1"), ip("192.168.0.1")]),
                wins_servers: Some(Vec::new()),
                ..Ipv4Changes::default()
            }
        );
        assert_eq!(
            changes.summary(),
            "DNS servers 10.0.0.1, 192.168.0.1; WINS servers removed"
        );
    }

    #[test]
    fn dhcp_removes_static_entries() {
        let state = state();
        let changes = Ipv4Changes::between(&state, &Ipv4Setting::default());
        assert_eq!(
            changes,
            Ipv4Changes {
                dhcp: Some(true),
                remove_gateways: state.gateways.clone(),
                remove_addresses: state.addresses.clone(),
                dns_servers: Some(Vec::new()),
                wins_servers: Some(Vec::new()),
                ..Ipv4Changes::default()
            }
        );
        assert!(changes.summary().starts_with("DHCP on; removed "));
        assert!(changes.summary().contains("DNS servers from DHCP"));
    }

    #[test]
    fn static_after_dhcp_switches_dhcp_off() {
        let state = Ipv4State {
            dhcp: true,
            ..Ipv4State::default()
        };
        let setting = static_setting(&["192.168.0.10/24"]);
        assert_eq!(
            Ipv4Changes::between(&state, &setting),
            Ipv4Changes {
                dhcp: Some(false),
                add_addresses: setting.addresses.clone(),
                ..Ipv4Changes::default()
            }
        );
        assert!(
            Ipv4Changes::between(&state, &Ipv4Setting::default()).is_empty(),
            "DHCP without static entries is unchanged"
        );
    }

    fn captured(state: &Ipv4State) -> (Ipv4Setting, Vec<String>) {
        let (setting, dropped) = Ipv4Setting::from_state(state).unwrap();
        if dropped.is_empty() {
            assert!(
                Ipv4Changes::between(state, &setting).is_empty(),
                "{setting:?} does not describe {state:?}"
            );
        }
        (setting, dropped)
    }

    #[test]
    fn static_state_is_captured_sorted_and_unchanged() {
        let state = state();
        let (setting, dropped) = captured(&state);
        assert_eq!(dropped, Vec::<String>::new());
        assert_eq!(
            setting,
            Ipv4Setting {
                address_mode: Mode::Static,
                addresses: vec![entry("10.0.0.10/8"), entry("192.168.0.10/24")],
                gateways: vec![
                    Gateway {
                        address: ip("10.0.0.1"),
                        metric: Some(50),
                    },
                    Gateway::new(ip("192.168.0.1")),
                ],
                dns_mode: Mode::Static,
                dns_servers: vec![ip("192.168.0.1"), ip("10.0.0.1")],
                wins_servers: vec![ip("192.168.0.5")],
            }
        );
    }

    #[test]
    fn dhcp_state_is_captured_without_static_entries() {
        let (setting, dropped) = captured(&Ipv4State {
            dhcp: true,
            ..Ipv4State::default()
        });
        assert_eq!(setting, Ipv4Setting::default());
        assert!(dropped.is_empty());

        let state = Ipv4State {
            dhcp: true,
            dns_servers: vec![],
            wins_servers: vec![],
            ..state()
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(setting, Ipv4Setting::default());
        assert_eq!(
            dropped,
            [
                "static entries next to DHCP left out: 192.168.0.10/24, 10.0.0.10/8, \
              gateway 192.168.0.1, gateway 10.0.0.1 (metric 50)"
            ]
        );
    }

    #[test]
    fn static_addresses_with_dns_from_dhcp_are_captured() {
        let state = Ipv4State {
            dns_servers: Vec::new(),
            ..state()
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(setting.address_mode, Mode::Static);
        assert_eq!(setting.dns_mode, Mode::Dhcp);
        assert!(dropped.is_empty());
    }

    #[test]
    fn dhcp_off_without_address_cannot_be_captured() {
        assert_eq!(
            Ipv4Setting::from_state(&Ipv4State::default()),
            Err("DHCP is off, but the adapter has no static address".to_owned())
        );
    }

    #[test]
    fn invalid_and_duplicate_entries_are_left_out() {
        let state = Ipv4State {
            dhcp: false,
            addresses: vec![entry("192.168.0.10/24")],
            gateways: vec![
                Gateway::new(ip("192.168.0.1")),
                Gateway {
                    address: ip("192.168.0.1"),
                    metric: Some(5),
                },
                Gateway::new(ip("0.0.0.0")),
                Gateway {
                    address: ip("192.168.0.2"),
                    metric: Some(10_000),
                },
            ],
            dns_servers: vec![ip("0.0.0.0"), ip("192.168.0.1"), ip("192.168.0.1")],
            wins_servers: vec![
                ip("192.168.0.5"),
                ip("127.0.0.1"),
                ip("192.168.0.6"),
                ip("192.168.0.7"),
            ],
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(
            setting.gateways,
            [
                Gateway::new(ip("192.168.0.1")),
                Gateway::new(ip("192.168.0.2"))
            ]
        );
        assert_eq!(setting.dns_servers, [ip("192.168.0.1")]);
        assert_eq!(setting.wins_servers, [ip("192.168.0.5"), ip("192.168.0.6")]);
        assert_eq!(
            dropped,
            [
                "second gateway 192.168.0.1 (metric 5) left out",
                "invalid gateway 0.0.0.0 left out",
                "gateway 192.168.0.2: metric 10000 is above 9999, captured as automatic",
                "invalid DNS server entry 0.0.0.0 left out",
                "DNS server 192.168.0.1 listed twice, second left out",
                "invalid WINS server entry 127.0.0.1 left out",
                "at most 2 WINS servers are possible, left out: 192.168.0.7",
            ]
        );
        assert!(setting.validate().iter().all(|issue| !issue.is_error()));
    }

    #[test]
    fn only_invalid_dns_entries_mean_dns_from_dhcp() {
        let state = Ipv4State {
            dns_servers: vec![ip("0.0.0.0")],
            ..state()
        };
        let (setting, dropped) = captured(&state);
        assert_eq!(setting.dns_mode, Mode::Dhcp);
        assert_eq!(dropped, ["invalid DNS server entry 0.0.0.0 left out"]);
    }

    #[test]
    fn state_with_an_error_cannot_be_captured() {
        let state = Ipv4State {
            dhcp: false,
            addresses: vec![entry("192.168.0.0/24")],
            ..Ipv4State::default()
        };
        assert_eq!(
            Ipv4Setting::from_state(&state),
            Err("192.168.0.0/24 is the address of the network itself".to_owned())
        );
    }

    /// Adapter in memory that records the changes written to it.
    struct FakeInterface {
        state: Result<Ipv4State, String>,
        write: Result<(), String>,
        written: RefCell<Vec<Ipv4Changes>>,
    }

    impl FakeInterface {
        fn new(state: Ipv4State) -> Self {
            Self {
                state: Ok(state),
                write: Ok(()),
                written: RefCell::new(Vec::new()),
            }
        }
    }

    impl Ipv4Interface for FakeInterface {
        fn read(&self) -> Result<Ipv4State, String> {
            self.state.clone()
        }

        fn write(&self, changes: &Ipv4Changes) -> Result<(), String> {
            self.written.borrow_mut().push(changes.clone());
            self.write.clone()
        }
    }

    #[test]
    fn unchanged_configuration_is_skipped() {
        let interface = FakeInterface::new(state());
        let outcome = apply(&setting_of(&state()), &interface);
        assert_eq!(outcome, StepOutcome::skipped());
        assert!(interface.written.borrow().is_empty());
    }

    #[test]
    fn changes_are_written_and_named() {
        let interface = FakeInterface::new(Ipv4State {
            dhcp: true,
            ..Ipv4State::default()
        });
        let outcome = apply(&static_setting(&["192.168.0.10/24"]), &interface);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.as_deref(),
            Some("DHCP off; added 192.168.0.10/24")
        );
        assert_eq!(interface.written.borrow().len(), 1);
    }

    #[test]
    fn warnings_are_reported_also_when_skipped() {
        let mut state = state();
        state.gateways = vec![Gateway::new(ip("172.16.0.1"))];
        let setting = setting_of(&state);
        let outcome = apply(&setting, &FakeInterface::new(state.clone()));
        assert_eq!(outcome.status, StepStatus::Skipped);
        assert_eq!(
            outcome.message.as_deref(),
            Some("gateway 172.16.0.1 is outside the networks of the addresses")
        );

        state.dns_servers.clear();
        let outcome = apply(&setting, &FakeInterface::new(state));
        assert_eq!(outcome.status, StepStatus::Warning);
        assert_eq!(
            outcome.message.as_deref(),
            Some(
                "DNS servers 192.168.0.1, 10.0.0.1; \
                 gateway 172.16.0.1 is outside the networks of the addresses"
            )
        );
    }

    #[test]
    fn errors_fail_the_step() {
        let interface = FakeInterface::new(state());
        let outcome = apply(&static_setting(&[]), &interface);
        assert_eq!(
            outcome,
            StepOutcome::failed("static addresses need at least one address")
        );

        let interface = FakeInterface {
            state: Err("access denied".to_owned()),
            ..FakeInterface::new(state())
        };
        assert_eq!(
            apply(&Ipv4Setting::default(), &interface),
            StepOutcome::failed("cannot read the IPv4 configuration: access denied")
        );

        let interface = FakeInterface {
            write: Err("adding 192.168.0.10/24: in use".to_owned()),
            ..FakeInterface::new(Ipv4State::default())
        };
        assert_eq!(
            apply(&static_setting(&["192.168.0.10/24"]), &interface),
            StepOutcome::failed(
                "changing the IPv4 configuration failed: adding 192.168.0.10/24: in use"
            )
        );
    }
}
