// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The kinds of conditions of the automatic activation besides the adapter:
//! Wi-Fi network, network of Windows, gateway, ping, VPN, time and user,
//! and what has to be read from the computer to check them.
//!
//! [`Observed`] holds what a program read, [`Needs`] tells it what the
//! conditions of the profiles ask for, so that nothing is read, scanned or
//! pinged without a condition that uses it. Details in
//! `docs/automation.md#condition-types`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use netmorph_i18n::tr;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::adapter::{AdapterKind, AdapterStatus, MacAddress};
use crate::automation::{Condition, Facts, LinkState, SignedIn, Verdict};
use crate::network_category::{NetworkProfile, ProfileCategory};
use crate::profile::ProfileDocument;
use crate::wifi::AccessPoint;
use crate::wifi_options::WifiLink;
use crate::wifi_profile::MAX_SSID_LEN;

/// Longest name of a host of a ping, as DNS allows.
pub const MAX_HOST_LEN: usize = 253;

/// Longest name of a network, a VPN connection or a user.
pub const MAX_NAME_LEN: usize = 256;

/// Weakest and strongest signal a condition can ask for, in dBm.
pub const DBM_RANGE: std::ops::RangeInclusive<i32> = -120..=0;

/// The kinds of conditions, for the choice in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConditionKind {
    /// [`Condition::Adapter`].
    Adapter,
    /// [`Condition::Wifi`].
    Wifi,
    /// [`Condition::Network`].
    Network,
    /// [`Condition::Gateway`].
    Gateway,
    /// [`Condition::Ping`].
    Ping,
    /// [`Condition::Vpn`].
    Vpn,
    /// [`Condition::Time`].
    Time,
    /// [`Condition::User`].
    User,
}

impl ConditionKind {
    /// All kinds, in the order of the choice.
    pub const ALL: [Self; 8] = [
        Self::Adapter,
        Self::Wifi,
        Self::Network,
        Self::Gateway,
        Self::Ping,
        Self::Vpn,
        Self::Time,
        Self::User,
    ];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Adapter => tr!("common.adapter"),
            Self::Wifi => tr!("condition.wi-fi-network"),
            Self::Network => tr!("common.network"),
            Self::Gateway => tr!("common.gateway"),
            Self::Ping => tr!("common.ping"),
            Self::Vpn => "VPN",
            Self::Time => tr!("condition.time"),
            Self::User => tr!("condition.user"),
        }
    }
}

/// Condition on a Wi-Fi network, named by its SSID, by the MAC address of
/// an access point, or both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WifiCondition {
    /// Name of the network, exactly as the access points send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssid: Option<String>,
    /// MAC address of one access point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bssid: Option<MacAddress>,
    /// What has to hold for the network.
    pub state: WifiTest,
    /// Signal strength in dBm the tests [`WifiTest::Stronger`] and
    /// [`WifiTest::Weaker`] compare with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dbm: Option<i32>,
}

/// What a [`WifiCondition`] asks of its network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WifiTest {
    /// An access point of the network is received.
    #[default]
    InRange,
    /// No access point of the network is received.
    OutOfRange,
    /// An access point of the network is received with at least the signal
    /// strength of the condition.
    Stronger,
    /// No access point of the network is received that strong, also if
    /// none is received at all.
    Weaker,
    /// A Wi-Fi adapter is connected with the network.
    Connected,
    /// No Wi-Fi adapter is connected with the network.
    Disconnected,
}

impl WifiTest {
    /// All tests, in the order of the choice.
    pub const ALL: [Self; 6] = [
        Self::InRange,
        Self::OutOfRange,
        Self::Stronger,
        Self::Weaker,
        Self::Connected,
        Self::Disconnected,
    ];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::InRange => tr!("condition.in-range"),
            Self::OutOfRange => tr!("condition.out-of-range"),
            Self::Stronger => tr!("condition.at-least-as-strong-as"),
            Self::Weaker => tr!("condition.weaker-than"),
            Self::Connected => tr!("common.connected-lower"),
            Self::Disconnected => tr!("common.not-connected"),
        }
    }

    /// Whether the test compares with a signal strength.
    pub fn needs_dbm(self) -> bool {
        matches!(self, Self::Stronger | Self::Weaker)
    }

    /// Whether the test needs the list of the access points in range, kept
    /// fresh with scans.
    pub fn needs_scan(self) -> bool {
        !matches!(self, Self::Connected | Self::Disconnected)
    }
}

impl WifiCondition {
    fn matches(&self, access_point: &AccessPoint) -> bool {
        self.ssid
            .as_ref()
            .is_none_or(|ssid| *ssid == access_point.ssid)
            && self.bssid.is_none_or(|bssid| bssid == access_point.bssid)
    }

    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        let Some(wifi) = &facts.observed.wifi else {
            return Verdict::Unknown;
        };
        let seen = |at_least: Option<i32>| {
            wifi.access_points.iter().any(|access_point| {
                self.matches(access_point)
                    && at_least.is_none_or(|dbm| access_point.rssi_dbm >= dbm)
            })
        };
        // The list of access points names the one an adapter is connected
        // with; without it the WLAN profile stands for the network.
        let connected = || {
            wifi.access_points
                .iter()
                .any(|access_point| access_point.connected && self.matches(access_point))
                || wifi.links.iter().any(|link| {
                    link.profile.is_some()
                        && self
                            .ssid
                            .as_ref()
                            .is_none_or(|ssid| link.profile.as_ref() == Some(ssid))
                        && self.bssid.is_none_or(|bssid| link.bssid == Some(bssid))
                })
        };
        match self.state {
            WifiTest::InRange => seen(None),
            WifiTest::OutOfRange => !seen(None),
            WifiTest::Stronger | WifiTest::Weaker => {
                let Some(dbm) = self.dbm else {
                    return Verdict::Unknown;
                };
                seen(Some(dbm)) == (self.state == WifiTest::Stronger)
            }
            WifiTest::Connected => connected(),
            WifiTest::Disconnected => !connected(),
        }
        .into()
    }

    /// The network as text: `"Plant"`, `00-11-22-33-44-55` or both.
    fn network_text(&self) -> String {
        match (&self.ssid, self.bssid) {
            (Some(ssid), Some(bssid)) => format!("\"{ssid}\" ({bssid})"),
            (Some(ssid), None) => format!("\"{ssid}\""),
            (None, Some(bssid)) => bssid.to_string(),
            (None, None) => tr!("condition.no-network").to_owned(),
        }
    }

    pub(crate) fn describe(&self) -> String {
        let network = self.network_text();
        let dbm = self.dbm.unwrap_or_default();
        match self.state {
            WifiTest::Stronger => tr!("condition.wi-fi-at-dbm-or", network, dbm),
            WifiTest::Weaker => tr!("condition.wi-fi-weaker-than-dbm", network, dbm),
            state => tr!("condition.wi-fi", network, state = state.label()),
        }
    }

    pub(crate) fn problem(&self) -> Option<String> {
        match &self.ssid {
            None if self.bssid.is_none() => {
                return Some(tr!("condition.a-wi-fi-condition-names").to_owned());
            }
            Some(ssid) if ssid.is_empty() || ssid.len() > MAX_SSID_LEN => {
                return Some(tr!(
                    "condition.the-name-of-a-wi",
                    max_ssid_len = MAX_SSID_LEN
                ));
            }
            _ => {}
        }
        match self.dbm {
            None if self.state.needs_dbm() => {
                Some(tr!("condition.a-wi-fi-condition-on").to_owned())
            }
            Some(dbm) if !DBM_RANGE.contains(&dbm) => Some(tr!(
                "condition.the-signal-strength-dbm-is",
                dbm,
                start = DBM_RANGE.start(),
                end = DBM_RANGE.end()
            )),
            _ => None,
        }
    }
}

/// Why a name cannot be stored, `None` if it can. `what` starts the
/// message, e.g. `the name of a network`.
fn name_problem(name: &str, what: &str) -> Option<String> {
    if name.trim().is_empty() {
        Some(tr!("condition.is-empty", what))
    } else if name.chars().count() > MAX_NAME_LEN {
        Some(tr!(
            "condition.has-more-than-characters",
            what,
            max_name_len = MAX_NAME_LEN
        ))
    } else if name.chars().any(char::is_control) {
        Some(tr!("condition.has-control-characters", what))
    } else {
        None
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Condition on the networks Windows identified at the connected adapters
/// (network location awareness): by name, by category, or both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkCondition {
    /// Name of the network as Windows shows it, e.g. `plant.example`. Case
    /// is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Category of the network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<ProfileCategory>,
    /// Whether an adapter has to be connected with such a network or none.
    pub state: LinkState,
}

impl NetworkCondition {
    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        let Some(networks) = &facts.observed.networks else {
            return Verdict::Unknown;
        };
        let connected = networks.iter().any(|network| {
            self.name
                .as_ref()
                .is_none_or(|name| same_name(name, &network.name))
                && self
                    .category
                    .is_none_or(|category| category == network.category)
        });
        (connected == (self.state == LinkState::Connected)).into()
    }

    pub(crate) fn describe(&self) -> String {
        let category = self.category.map(category_label);
        let network = match (&self.name, category) {
            (Some(name), Some(category)) => tr!("condition.network-with-category", name, category),
            (Some(name), None) => tr!("condition.network-with-name", name),
            (None, Some(category)) => tr!("condition.a-network", category),
            (None, None) => tr!("condition.no-network").to_owned(),
        };
        format!("{network} {}", self.state.label())
    }

    pub(crate) fn problem(&self) -> Option<String> {
        match &self.name {
            None if self.category.is_none() => {
                Some(tr!("condition.a-network-condition-names-neither").to_owned())
            }
            Some(name) => name_problem(name, tr!("condition.the-name-of-a-network")),
            None => None,
        }
    }
}

/// Text of a category in a choice and in descriptions.
pub fn category_label(category: ProfileCategory) -> &'static str {
    match category {
        ProfileCategory::Private => tr!("common.private"),
        ProfileCategory::Public => tr!("common.public"),
        ProfileCategory::Domain => tr!("condition.domain"),
    }
}

/// Condition on the MAC address of a default gateway, which tells apart
/// networks with the same addresses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayCondition {
    /// MAC address of the gateway.
    pub mac: MacAddress,
    /// Whether a connected adapter has to have this gateway or none.
    pub state: LinkState,
}

impl GatewayCondition {
    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        match &facts.observed.gateways {
            Some(gateways) => {
                (gateways.contains(&self.mac) == (self.state == LinkState::Connected)).into()
            }
            None => Verdict::Unknown,
        }
    }

    pub(crate) fn describe(&self) -> String {
        tr!(
            "condition.gateway",
            mac = self.mac,
            state = self.state.label()
        )
    }
}

/// Whether a host answers a ping.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reachability {
    /// It answers.
    #[default]
    Reachable,
    /// It does not answer, or its name cannot be resolved.
    Unreachable,
}

impl Reachability {
    /// Both states, in the order of the choice.
    pub const ALL: [Self; 2] = [Self::Reachable, Self::Unreachable];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::Reachable => tr!("condition.answers"),
            Self::Unreachable => tr!("condition.does-not-answer"),
        }
    }
}

/// Condition on the answer of a host to a ping (ICMP echo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PingCondition {
    /// IP address or name of the host.
    pub host: String,
    /// Whether the host has to answer or not.
    pub state: Reachability,
}

/// The form of a host under which its answer is kept in
/// [`Observed::pings`]: without spaces around it, in lower case.
pub fn ping_key(host: &str) -> String {
    host.trim().to_lowercase()
}

/// Why a host cannot be pinged, `None` if it can be tried.
pub fn host_problem(host: &str) -> Option<String> {
    let host = host.trim();
    if host.is_empty() {
        Some(tr!("condition.a-ping-names-no-host").to_owned())
    } else if host.len() > MAX_HOST_LEN {
        Some(tr!(
            "condition.the-host-of-a-ping",
            max_host_len = MAX_HOST_LEN
        ))
    } else if host
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '/')
    {
        Some(tr!("condition.is-no-host-an-ip", host))
    } else {
        None
    }
}

impl PingCondition {
    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        match facts.observed.pings.get(&ping_key(&self.host)) {
            Some(&answers) => (answers == (self.state == Reachability::Reachable)).into(),
            None => Verdict::Unknown,
        }
    }

    pub(crate) fn describe(&self) -> String {
        match self.state {
            Reachability::Reachable => tr!("condition.answers-a-ping", host = self.host.trim()),
            Reachability::Unreachable => {
                tr!("condition.does-not-answer-a-ping", host = self.host.trim())
            }
        }
    }
}

/// Condition on VPN connections: the adapters of VPN clients in the
/// adapter list and the VPN connections of Windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VpnCondition {
    /// Name of the adapter or of the connection, case is ignored. Without,
    /// any VPN counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the VPN has to be connected or not.
    pub state: LinkState,
}

impl VpnCondition {
    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        let (Some(adapters), Some(connections)) = (facts.adapters, &facts.observed.vpn) else {
            return Verdict::Unknown;
        };
        // Like any adapter of a kind, any VPN does not count hidden
        // adapters; a named one does.
        let connected = adapters
            .iter()
            .filter(|adapter| {
                adapter.kind == AdapterKind::Vpn
                    && adapter.status == AdapterStatus::Connected
                    && (self.name.is_some() || !facts.hidden.contains(&adapter.id))
            })
            .map(|adapter| adapter.name.as_str())
            .chain(connections.iter().map(String::as_str))
            .any(|name| {
                self.name
                    .as_ref()
                    .is_none_or(|wanted| same_name(wanted, name))
            });
        (connected == (self.state == LinkState::Connected)).into()
    }

    pub(crate) fn describe(&self) -> String {
        match &self.name {
            Some(name) => tr!("condition.vpn", name, state = self.state.label()),
            None => tr!("condition.any-vpn", state = self.state.label()),
        }
    }

    pub(crate) fn problem(&self) -> Option<String> {
        self.name
            .as_ref()
            .and_then(|name| name_problem(name, tr!("condition.the-name-of-a-vpn")))
    }
}

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weekday {
    /// Monday.
    Mon,
    /// Tuesday.
    Tue,
    /// Wednesday.
    Wed,
    /// Thursday.
    Thu,
    /// Friday.
    Fri,
    /// Saturday.
    Sat,
    /// Sunday.
    Sun,
}

impl Weekday {
    /// The days from Monday to Sunday.
    pub const ALL: [Self; 7] = [
        Self::Mon,
        Self::Tue,
        Self::Wed,
        Self::Thu,
        Self::Fri,
        Self::Sat,
        Self::Sun,
    ];

    /// The day that many days after a Sunday, as most systems count.
    pub fn from_days_since_sunday(days: u32) -> Self {
        Self::ALL[((days % 7) as usize + 6) % 7]
    }

    /// The day before.
    pub fn previous(self) -> Self {
        Self::ALL[(self as usize + 6) % 7]
    }

    /// Three letters, e.g. `Mon`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mon => tr!("condition.mon"),
            Self::Tue => tr!("condition.tue"),
            Self::Wed => tr!("condition.wed"),
            Self::Thu => tr!("condition.thu"),
            Self::Fri => tr!("condition.fri"),
            Self::Sat => tr!("condition.sat"),
            Self::Sun => tr!("condition.sun"),
        }
    }
}

/// A time of the day to the minute, written `08:30`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimeOfDay(u16);

impl TimeOfDay {
    /// The time, `None` for an hour above 23 or a minute above 59.
    pub fn new(hour: u16, minute: u16) -> Option<Self> {
        (hour < 24 && minute < 60).then_some(Self(hour * 60 + minute))
    }

    /// Minutes since midnight, 0 to 1439.
    pub fn minutes(self) -> u16 {
        self.0
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.0 / 60, self.0 % 60)
    }
}

/// Text that is no time of the day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidTime(String);

impl fmt::Display for InvalidTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&tr!("condition.is-no-time-expected-e", value = self.0))
    }
}

impl std::error::Error for InvalidTime {}

impl FromStr for TimeOfDay {
    type Err = InvalidTime;

    /// Reads `8:30` or `08:30`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let number = |part: &str, digits: std::ops::RangeInclusive<usize>| {
            (digits.contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse::<u16>().ok())
                .flatten()
        };
        text.split_once(':')
            .and_then(|(hour, minute)| Self::new(number(hour, 1..=2)?, number(minute, 2..=2)?))
            .ok_or_else(|| InvalidTime(text.to_owned()))
    }
}

impl Serialize for TimeOfDay {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TimeOfDay {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Day and time of the computer in its time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LocalTime {
    /// The day of the week.
    pub weekday: Weekday,
    /// The time of the day.
    pub time: TimeOfDay,
}

/// Condition on the local time: a window on chosen days of the week.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimeCondition {
    /// The days on which the window starts.
    pub days: BTreeSet<Weekday>,
    /// Start of the window.
    pub from: TimeOfDay,
    /// End of the window, not part of it. Before `from` the window ends on
    /// the next day; equal to `from` it is the whole day.
    pub to: TimeOfDay,
}

impl TimeCondition {
    /// Whether the window is open at that time.
    pub fn contains(&self, now: LocalTime) -> bool {
        let today = self.days.contains(&now.weekday);
        let yesterday = self.days.contains(&now.weekday.previous());
        match self.from.cmp(&self.to) {
            std::cmp::Ordering::Equal => today,
            std::cmp::Ordering::Less => today && self.from <= now.time && now.time < self.to,
            std::cmp::Ordering::Greater => {
                (today && now.time >= self.from) || (yesterday && now.time < self.to)
            }
        }
    }

    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        match facts.time {
            Some(now) => self.contains(now).into(),
            None => Verdict::Unknown,
        }
    }

    pub(crate) fn describe(&self) -> String {
        let days = if self.days.len() == Weekday::ALL.len() {
            tr!("condition.every-day").to_owned()
        } else {
            self.days
                .iter()
                .map(|day| day.label())
                .collect::<Vec<_>>()
                .join(", ")
        };
        if self.from == self.to {
            days
        } else {
            format!("{days} {}–{}", self.from, self.to)
        }
    }

    pub(crate) fn problem(&self) -> Option<String> {
        self.days
            .is_empty()
            .then(|| tr!("condition.a-time-condition-names-no").to_owned())
    }
}

/// Condition on the user who is signed in, that is the one whose app
/// checks the conditions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UserCondition {
    /// Name of the user, with the domain or computer in front
    /// (`PLANT\operator`) or without. Case is ignored.
    pub name: String,
}

impl UserCondition {
    /// Whether `user`, written `DOMAIN\name`, is the user of the condition.
    pub fn is_user(&self, user: &str) -> bool {
        let wanted = self.name.trim();
        if wanted.contains('\\') {
            same_name(wanted, user)
        } else {
            same_name(wanted, user.rsplit('\\').next().unwrap_or(user))
        }
    }

    pub(crate) fn evaluate(&self, facts: &Facts<'_>) -> Verdict {
        match facts.user {
            SignedIn::User(user) => self.is_user(user).into(),
            SignedIn::Nobody => Verdict::NotMet,
            SignedIn::Unknown => Verdict::Unknown,
        }
    }

    pub(crate) fn describe(&self) -> String {
        tr!("condition.user-signed-in", name = self.name.trim())
    }

    pub(crate) fn problem(&self) -> Option<String> {
        name_problem(&self.name, tr!("condition.the-name-of-a-user"))
    }
}

/// The Wi-Fi adapters and the access points they receive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiSeen {
    /// The Wi-Fi adapters with what they are connected to.
    pub links: Vec<WifiLink>,
    /// The access points in range Windows knows.
    pub access_points: Vec<AccessPoint>,
}

/// What a program read from the computer for the conditions. A part that
/// was not read, because no condition needs it or reading failed, is
/// `None`; conditions on it cannot be told then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observed {
    /// Wi-Fi adapters and access points.
    pub wifi: Option<WifiSeen>,
    /// The networks Windows identified at the connected adapters.
    pub networks: Option<Vec<NetworkProfile>>,
    /// MAC addresses of the default gateways of the connected interfaces.
    pub gateways: Option<Vec<MacAddress>>,
    /// Names of the connected VPN connections of Windows. Adapters of VPN
    /// clients are in the adapter list instead.
    pub vpn: Option<Vec<String>>,
    /// Whether a host answered the last ping, by [`ping_key`].
    pub pings: BTreeMap<String, bool>,
    /// Why parts could not be read, for the log.
    pub problems: Vec<String>,
}

impl Observed {
    /// Nothing read yet.
    pub const fn new() -> Self {
        Self {
            wifi: None,
            networks: None,
            gateways: None,
            vpn: None,
            pings: BTreeMap::new(),
            problems: Vec::new(),
        }
    }
}

/// What the conditions of the profiles need from the computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Needs {
    /// Wi-Fi adapters and the access points Windows knows.
    pub wifi: bool,
    /// Scans that keep the list of access points fresh.
    pub wifi_scan: bool,
    /// The networks Windows identified.
    pub networks: bool,
    /// The MAC addresses of the default gateways.
    pub gateways: bool,
    /// The VPN connections of Windows.
    pub vpn: bool,
    /// The hosts to ping, by [`ping_key`].
    pub pings: BTreeSet<String>,
}

impl Needs {
    /// What the profiles the automation considers need.
    pub fn of(document: &ProfileDocument) -> Self {
        let mut needs = Self::default();
        for automation in document
            .all_profiles()
            .into_iter()
            .filter_map(|profile| profile.automation.as_ref())
            .filter(|automation| automation.is_active())
        {
            for condition in &automation.conditions {
                needs.add(condition);
            }
        }
        needs
    }

    /// Adds what one condition needs.
    pub fn add(&mut self, condition: &Condition) {
        match condition {
            Condition::Adapter(_) | Condition::Time(_) | Condition::User(_) => {}
            Condition::Wifi(condition) => {
                self.wifi = true;
                self.wifi_scan |= condition.state.needs_scan();
            }
            Condition::Network(_) => self.networks = true,
            Condition::Gateway(_) => self.gateways = true,
            Condition::Ping(condition) => {
                self.pings.insert(ping_key(&condition.host));
            }
            Condition::Vpn(_) => self.vpn = true,
        }
    }

    /// Whether nothing has to be read.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{AdapterId, NetworkAdapter};
    use crate::automation::{Automation, MatchMode};
    use crate::profile::Profile;
    use crate::wifi::{Security, Standard};
    use crate::wifi_options::Radio;

    fn mac(last: u8) -> MacAddress {
        MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, last])
    }

    fn access_point(ssid: &str, last: u8, dbm: i32, connected: bool) -> AccessPoint {
        AccessPoint {
            interface: AdapterId::from_u128(3),
            ssid: ssid.to_owned(),
            bssid: mac(last),
            signal_quality: 50,
            rssi_dbm: dbm,
            frequency_khz: 2_412_000,
            standard: Standard::of_elements(&[]),
            security: Security::of_beacon(false, &[]),
            connected,
        }
    }

    fn link(profile: Option<&str>, bssid: Option<MacAddress>) -> WifiLink {
        WifiLink {
            id: AdapterId::from_u128(3),
            description: "Wi-Fi card".to_owned(),
            radio: Radio::On,
            profile: profile.map(str::to_owned),
            bssid,
        }
    }

    fn check(condition: Condition, observed: &Observed) -> Verdict {
        condition.evaluate(&Facts {
            observed,
            ..Facts::UNKNOWN
        })
    }

    fn wifi(ssid: Option<&str>, bssid: Option<MacAddress>, state: WifiTest) -> WifiCondition {
        WifiCondition {
            ssid: ssid.map(str::to_owned),
            bssid,
            state,
            dbm: None,
        }
    }

    #[test]
    fn conditions_are_written_with_their_kind() {
        let conditions = vec![
            Condition::Wifi(WifiCondition {
                ssid: Some("Plant".to_owned()),
                bssid: Some(mac(1)),
                state: WifiTest::Stronger,
                dbm: Some(-65),
            }),
            Condition::Wifi(wifi(Some("Plant"), None, WifiTest::OutOfRange)),
            Condition::Network(NetworkCondition {
                name: Some("plant.example".to_owned()),
                category: Some(ProfileCategory::Domain),
                state: LinkState::Connected,
            }),
            Condition::Gateway(GatewayCondition {
                mac: mac(9),
                state: LinkState::Disconnected,
            }),
            Condition::Ping(PingCondition {
                host: "192.168.0.1".to_owned(),
                state: Reachability::Unreachable,
            }),
            Condition::Vpn(VpnCondition {
                name: None,
                state: LinkState::Connected,
            }),
            Condition::Time(TimeCondition {
                days: BTreeSet::from([Weekday::Fri, Weekday::Mon]),
                from: TimeOfDay::new(8, 0).unwrap(),
                to: TimeOfDay::new(17, 30).unwrap(),
            }),
            Condition::User(UserCondition {
                name: r"PLANT\operator".to_owned(),
            }),
        ];
        let json = serde_json::to_value(&conditions).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                { "kind": "wifi", "ssid": "Plant", "bssid": "00-11-22-33-44-01",
                  "state": "stronger", "dbm": -65 },
                { "kind": "wifi", "ssid": "Plant", "state": "out-of-range" },
                { "kind": "network", "name": "plant.example", "category": "domain",
                  "state": "connected" },
                { "kind": "gateway", "mac": "00-11-22-33-44-09", "state": "disconnected" },
                { "kind": "ping", "host": "192.168.0.1", "state": "unreachable" },
                { "kind": "vpn", "state": "connected" },
                { "kind": "time", "days": ["mon", "fri"], "from": "08:00", "to": "17:30" },
                { "kind": "user", "name": "PLANT\\operator" }
            ])
        );
        assert_eq!(
            serde_json::from_value::<Vec<Condition>>(json).unwrap(),
            conditions
        );
        for text in [
            r#"{"kind": "wifi", "ssid": "Plant", "state": "near"}"#,
            r#"{"kind": "wifi", "ssid": "Plant", "state": "in-range", "extra": 1}"#,
            r#"{"kind": "gateway", "mac": "nonsense", "state": "connected"}"#,
            r#"{"kind": "time", "days": ["monday"], "from": "08:00", "to": "17:00"}"#,
            r#"{"kind": "time", "days": ["mon"], "from": "24:00", "to": "17:00"}"#,
            r#"{"kind": "ping", "host": "a"}"#,
        ] {
            assert!(serde_json::from_str::<Condition>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn wifi_conditions_follow_the_access_points() {
        let observed = Observed {
            wifi: Some(WifiSeen {
                links: vec![link(Some("Plant"), Some(mac(1)))],
                access_points: vec![
                    access_point("Plant", 1, -60, true),
                    access_point("Plant", 2, -80, false),
                    access_point("Guest", 3, -50, false),
                ],
            }),
            ..Observed::default()
        };
        let met = |condition: WifiCondition| check(Condition::Wifi(condition), &observed);
        assert_eq!(
            met(wifi(Some("Plant"), None, WifiTest::InRange)),
            Verdict::Met
        );
        // The name is compared exactly.
        assert_eq!(
            met(wifi(Some("plant"), None, WifiTest::InRange)),
            Verdict::NotMet
        );
        assert_eq!(
            met(wifi(Some("Office"), None, WifiTest::OutOfRange)),
            Verdict::Met
        );
        assert_eq!(
            met(wifi(None, Some(mac(2)), WifiTest::InRange)),
            Verdict::Met
        );
        // Network and access point have to fit both.
        assert_eq!(
            met(wifi(Some("Guest"), Some(mac(2)), WifiTest::InRange)),
            Verdict::NotMet
        );
        let signal = |ssid, bssid, state, dbm| {
            met(WifiCondition {
                dbm: Some(dbm),
                ..wifi(ssid, bssid, state)
            })
        };
        // The strongest access point of the network counts.
        assert_eq!(
            signal(Some("Plant"), None, WifiTest::Stronger, -60),
            Verdict::Met
        );
        assert_eq!(
            signal(Some("Plant"), None, WifiTest::Stronger, -59),
            Verdict::NotMet
        );
        assert_eq!(
            signal(Some("Plant"), None, WifiTest::Weaker, -59),
            Verdict::Met
        );
        assert_eq!(
            signal(None, Some(mac(2)), WifiTest::Weaker, -70),
            Verdict::Met
        );
        // A network that is not received is weaker than anything.
        assert_eq!(
            signal(Some("Office"), None, WifiTest::Weaker, -90),
            Verdict::Met
        );
        assert_eq!(
            met(wifi(Some("Plant"), None, WifiTest::Connected)),
            Verdict::Met
        );
        assert_eq!(
            met(wifi(None, Some(mac(2)), WifiTest::Connected)),
            Verdict::NotMet
        );
        assert_eq!(
            met(wifi(Some("Guest"), None, WifiTest::Disconnected)),
            Verdict::Met
        );
    }

    #[test]
    fn a_connection_counts_without_the_list_of_access_points() {
        let observed = Observed {
            wifi: Some(WifiSeen {
                links: vec![link(Some("Plant"), Some(mac(1))), link(None, None)],
                access_points: Vec::new(),
            }),
            ..Observed::default()
        };
        let met = |condition: WifiCondition| check(Condition::Wifi(condition), &observed);
        assert_eq!(
            met(wifi(Some("Plant"), None, WifiTest::Connected)),
            Verdict::Met
        );
        assert_eq!(
            met(wifi(Some("Plant"), Some(mac(1)), WifiTest::Connected)),
            Verdict::Met
        );
        assert_eq!(
            met(wifi(Some("Plant"), Some(mac(2)), WifiTest::Connected)),
            Verdict::NotMet
        );
        assert_eq!(
            met(wifi(Some("Guest"), None, WifiTest::Connected)),
            Verdict::NotMet
        );
        // Before the adapters are read nothing is known.
        assert_eq!(
            check(
                Condition::Wifi(wifi(Some("Plant"), None, WifiTest::OutOfRange)),
                &Observed::default()
            ),
            Verdict::Unknown
        );
    }

    #[test]
    fn network_gateway_and_ping_follow_what_was_read() {
        let observed = Observed {
            networks: Some(vec![NetworkProfile {
                name: "plant.example".to_owned(),
                category: ProfileCategory::Domain,
            }]),
            gateways: Some(vec![mac(9)]),
            pings: BTreeMap::from([("plc.plant.example".to_owned(), true)]),
            ..Observed::default()
        };
        let network = |name: Option<&str>, category, state| {
            check(
                Condition::Network(NetworkCondition {
                    name: name.map(str::to_owned),
                    category,
                    state,
                }),
                &observed,
            )
        };
        assert_eq!(
            network(Some("Plant.Example"), None, LinkState::Connected),
            Verdict::Met
        );
        assert_eq!(
            network(None, Some(ProfileCategory::Domain), LinkState::Connected),
            Verdict::Met
        );
        assert_eq!(
            network(
                Some("plant.example"),
                Some(ProfileCategory::Public),
                LinkState::Connected
            ),
            Verdict::NotMet
        );
        assert_eq!(
            network(Some("home"), None, LinkState::Disconnected),
            Verdict::Met
        );
        let gateway = |last, state| {
            check(
                Condition::Gateway(GatewayCondition {
                    mac: mac(last),
                    state,
                }),
                &observed,
            )
        };
        assert_eq!(gateway(9, LinkState::Connected), Verdict::Met);
        assert_eq!(gateway(8, LinkState::Connected), Verdict::NotMet);
        assert_eq!(gateway(8, LinkState::Disconnected), Verdict::Met);
        let ping = |host: &str, state| {
            check(
                Condition::Ping(PingCondition {
                    host: host.to_owned(),
                    state,
                }),
                &observed,
            )
        };
        assert_eq!(
            ping(" PLC.plant.example ", Reachability::Reachable),
            Verdict::Met
        );
        assert_eq!(
            ping("plc.plant.example", Reachability::Unreachable),
            Verdict::NotMet
        );
        // A host that was not pinged yet.
        assert_eq!(
            ping("10.0.0.1", Reachability::Unreachable),
            Verdict::Unknown
        );
        let nothing = Observed::default();
        for condition in [
            Condition::Network(NetworkCondition {
                name: Some("x".to_owned()),
                category: None,
                state: LinkState::Disconnected,
            }),
            Condition::Gateway(GatewayCondition {
                mac: mac(1),
                state: LinkState::Disconnected,
            }),
        ] {
            assert_eq!(check(condition, &nothing), Verdict::Unknown);
        }
    }

    #[test]
    fn vpn_counts_adapters_of_clients_and_connections_of_windows() {
        let adapter = |number: u128, name: &str, kind, status| NetworkAdapter {
            id: AdapterId::from_u128(number),
            name: name.to_owned(),
            description: String::new(),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        };
        let adapters = vec![
            adapter(1, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected),
            adapter(2, "Tunnel", AdapterKind::Vpn, AdapterStatus::Connected),
            adapter(3, "Idle", AdapterKind::Vpn, AdapterStatus::Disconnected),
        ];
        let hidden = BTreeSet::from([adapters[1].id]);
        let none = BTreeSet::new();
        let check = |name: Option<&str>, hidden, connections: &[&str]| {
            let observed = Observed {
                vpn: Some(connections.iter().map(|&name| name.to_owned()).collect()),
                ..Observed::default()
            };
            Condition::Vpn(VpnCondition {
                name: name.map(str::to_owned),
                state: LinkState::Connected,
            })
            .evaluate(&Facts {
                adapters: Some(&adapters),
                hidden,
                observed: &observed,
                ..Facts::UNKNOWN
            })
        };
        assert_eq!(check(None, &none, &[]), Verdict::Met);
        assert_eq!(check(Some("tunnel"), &none, &[]), Verdict::Met);
        assert_eq!(check(Some("Idle"), &none, &[]), Verdict::NotMet);
        assert_eq!(check(Some("Ethernet"), &none, &[]), Verdict::NotMet);
        assert_eq!(check(Some("Company"), &none, &["company"]), Verdict::Met);
        // A hidden adapter counts only by its name.
        assert_eq!(check(None, &hidden, &[]), Verdict::NotMet);
        assert_eq!(check(Some("Tunnel"), &hidden, &[]), Verdict::Met);
        assert_eq!(check(None, &hidden, &["Company"]), Verdict::Met);
        // Without the adapters or the connections nothing is known.
        let vpn = Condition::Vpn(VpnCondition {
            name: None,
            state: LinkState::Disconnected,
        });
        assert_eq!(
            vpn.evaluate(&Facts {
                adapters: Some(&adapters),
                ..Facts::UNKNOWN
            }),
            Verdict::Unknown
        );
    }

    #[test]
    fn a_time_window_can_end_on_the_next_day() {
        let at = |weekday, hour, minute| LocalTime {
            weekday,
            time: TimeOfDay::new(hour, minute).unwrap(),
        };
        let window = |days: &[Weekday], from: &str, to: &str| TimeCondition {
            days: days.iter().copied().collect(),
            from: from.parse().unwrap(),
            to: to.parse().unwrap(),
        };
        let office = window(&[Weekday::Mon, Weekday::Fri], "08:00", "17:00");
        assert!(office.contains(at(Weekday::Mon, 8, 0)));
        assert!(office.contains(at(Weekday::Fri, 16, 59)));
        assert!(!office.contains(at(Weekday::Fri, 17, 0)));
        assert!(!office.contains(at(Weekday::Mon, 7, 59)));
        assert!(!office.contains(at(Weekday::Tue, 12, 0)));
        // The night shift of Sunday ends on Monday morning.
        let night = window(&[Weekday::Sun], "22:00", "6:00");
        assert!(night.contains(at(Weekday::Sun, 22, 0)));
        assert!(night.contains(at(Weekday::Mon, 5, 59)));
        assert!(!night.contains(at(Weekday::Mon, 6, 0)));
        assert!(!night.contains(at(Weekday::Sun, 5, 0)));
        assert!(!night.contains(at(Weekday::Mon, 23, 0)));
        // The same start and end: the whole day.
        let day = window(&[Weekday::Sat], "00:00", "00:00");
        assert!(day.contains(at(Weekday::Sat, 0, 0)));
        assert!(day.contains(at(Weekday::Sat, 23, 59)));
        assert!(!day.contains(at(Weekday::Sun, 0, 0)));

        let condition = Condition::Time(office.clone());
        assert_eq!(condition.evaluate(&Facts::UNKNOWN), Verdict::Unknown);
        assert_eq!(
            condition.evaluate(&Facts {
                time: Some(at(Weekday::Mon, 9, 0)),
                ..Facts::UNKNOWN
            }),
            Verdict::Met
        );
        assert_eq!(office.describe(), "Mon, Fri 08:00–17:00");
        assert_eq!(day.describe(), "Sat");
        assert_eq!(
            window(&Weekday::ALL, "22:00", "06:00").describe(),
            "every day 22:00–06:00"
        );
        assert_eq!(
            window(&[], "08:00", "09:00").problem().as_deref(),
            Some("a time condition names no day")
        );
    }

    #[test]
    fn times_and_days_are_read_strictly() {
        assert_eq!("8:05".parse::<TimeOfDay>().unwrap().minutes(), 485);
        assert_eq!("23:59".parse::<TimeOfDay>().unwrap().to_string(), "23:59");
        for text in ["", "8", "24:00", "12:60", "1:5", "012:00", "ab:cd", "-1:00"] {
            assert!(text.parse::<TimeOfDay>().is_err(), "{text}");
        }
        assert_eq!(
            "8.30".parse::<TimeOfDay>().unwrap_err().to_string(),
            "'8.30' is no time, expected e.g. 08:30"
        );
        assert_eq!(Weekday::from_days_since_sunday(0), Weekday::Sun);
        assert_eq!(Weekday::from_days_since_sunday(1), Weekday::Mon);
        assert_eq!(Weekday::from_days_since_sunday(6), Weekday::Sat);
        assert_eq!(Weekday::Mon.previous(), Weekday::Sun);
        assert_eq!(Weekday::Sun.previous(), Weekday::Sat);
    }

    #[test]
    fn a_user_is_named_with_or_without_domain() {
        let user = |name: &str| UserCondition {
            name: name.to_owned(),
        };
        assert!(user("operator").is_user(r"PLANT\Operator"));
        assert!(user(r"plant\operator").is_user(r"PLANT\Operator"));
        assert!(!user(r"OFFICE\operator").is_user(r"PLANT\Operator"));
        assert!(!user("admin").is_user(r"PLANT\Operator"));
        assert!(user("operator").is_user("operator"));
        let condition = Condition::User(user("operator"));
        assert_eq!(condition.evaluate(&Facts::UNKNOWN), Verdict::Unknown);
        assert_eq!(
            condition.evaluate(&Facts {
                user: SignedIn::User(r"PLANT\operator"),
                ..Facts::UNKNOWN
            }),
            Verdict::Met
        );
        // Before sign-in nobody is that user.
        assert_eq!(
            condition.evaluate(&Facts {
                user: SignedIn::Nobody,
                ..Facts::UNKNOWN
            }),
            Verdict::NotMet
        );
        assert_eq!(condition.describe(), "user operator signed in");
    }

    #[test]
    fn conditions_are_described_and_checked() {
        let describe = |condition: Condition| condition.describe();
        assert_eq!(
            describe(Condition::Wifi(WifiCondition {
                dbm: Some(-65),
                ..wifi(Some("Plant"), Some(mac(1)), WifiTest::Stronger)
            })),
            "Wi-Fi \"Plant\" (00-11-22-33-44-01) at -65 dBm or stronger"
        );
        assert_eq!(
            describe(Condition::Wifi(WifiCondition {
                dbm: Some(-80),
                ..wifi(None, Some(mac(1)), WifiTest::Weaker)
            })),
            "Wi-Fi 00-11-22-33-44-01 weaker than -80 dBm"
        );
        assert_eq!(
            describe(Condition::Wifi(wifi(
                Some("Plant"),
                None,
                WifiTest::Disconnected
            ))),
            "Wi-Fi \"Plant\" not connected"
        );
        assert_eq!(
            describe(Condition::Network(NetworkCondition {
                name: None,
                category: Some(ProfileCategory::Public),
                state: LinkState::Connected,
            })),
            "a public network connected"
        );
        assert_eq!(
            describe(Condition::Network(NetworkCondition {
                name: Some("plant.example".to_owned()),
                category: Some(ProfileCategory::Domain),
                state: LinkState::Disconnected,
            })),
            "network \"plant.example\" (domain) not connected"
        );
        assert_eq!(
            describe(Condition::Gateway(GatewayCondition {
                mac: mac(9),
                state: LinkState::Connected,
            })),
            "gateway 00-11-22-33-44-09 connected"
        );
        assert_eq!(
            describe(Condition::Ping(PingCondition {
                host: "10.0.0.1".to_owned(),
                state: Reachability::Unreachable,
            })),
            "10.0.0.1 does not answer a ping"
        );
        assert_eq!(
            describe(Condition::Vpn(VpnCondition {
                name: Some("Company".to_owned()),
                state: LinkState::Connected,
            })),
            "VPN \"Company\" connected"
        );

        let problem = |condition: Condition| condition.problem();
        assert_eq!(
            problem(Condition::Wifi(wifi(None, None, WifiTest::InRange))).as_deref(),
            Some("a Wi-Fi condition names neither network nor access point")
        );
        assert_eq!(
            problem(Condition::Wifi(wifi(Some("Plant"), None, WifiTest::Weaker))).as_deref(),
            Some("a Wi-Fi condition on the signal names no signal strength")
        );
        assert_eq!(
            problem(Condition::Wifi(WifiCondition {
                dbm: Some(5),
                ..wifi(Some("Plant"), None, WifiTest::Weaker)
            }))
            .as_deref(),
            Some("the signal strength 5 dBm is outside -120 to 0 dBm")
        );
        assert!(
            problem(Condition::Wifi(wifi(
                Some(&"x".repeat(33)),
                None,
                WifiTest::InRange
            )))
            .is_some()
        );
        assert_eq!(
            problem(Condition::Network(NetworkCondition {
                name: None,
                category: None,
                state: LinkState::Connected,
            }))
            .as_deref(),
            Some("a network condition names neither name nor category")
        );
        for host in ["", "two words", "http://plc/"] {
            assert!(
                problem(Condition::Ping(PingCondition {
                    host: host.to_owned(),
                    state: Reachability::Reachable,
                }))
                .is_some(),
                "{host}"
            );
        }
        assert_eq!(
            problem(Condition::User(UserCondition {
                name: " ".to_owned()
            }))
            .as_deref(),
            Some("the name of a user is empty")
        );
        assert_eq!(
            problem(Condition::Vpn(VpnCondition {
                name: None,
                state: LinkState::Connected,
            })),
            None
        );
    }

    #[test]
    fn needs_name_what_the_active_profiles_ask_for() {
        let profile = |apply, conditions: Vec<Condition>| {
            let mut profile = Profile::new("P");
            profile.automation = Some(Automation {
                apply,
                match_mode: MatchMode::All,
                conditions,
            });
            profile
        };
        let ping = |host: &str| {
            Condition::Ping(PingCondition {
                host: host.to_owned(),
                state: Reachability::Reachable,
            })
        };
        let mut document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                profile(
                    true,
                    vec![
                        Condition::Wifi(wifi(Some("Plant"), None, WifiTest::Connected)),
                        ping(" PLC "),
                        ping("plc"),
                        Condition::User(UserCondition {
                            name: "operator".to_owned(),
                        }),
                    ],
                ),
                // Switched off: asks for nothing.
                profile(
                    false,
                    vec![
                        Condition::Gateway(GatewayCondition {
                            mac: mac(1),
                            state: LinkState::Connected,
                        }),
                        ping("other"),
                    ],
                ),
            ],
        };
        let needs = Needs::of(&document);
        assert_eq!(
            needs,
            Needs {
                wifi: true,
                pings: BTreeSet::from(["plc".to_owned()]),
                ..Needs::default()
            }
        );
        assert!(!needs.is_empty());
        document.profiles[0].automation = Some(Automation {
            apply: true,
            match_mode: MatchMode::Any,
            conditions: vec![
                Condition::Wifi(wifi(Some("Plant"), None, WifiTest::InRange)),
                Condition::Network(NetworkCondition {
                    name: Some("x".to_owned()),
                    category: None,
                    state: LinkState::Connected,
                }),
                Condition::Vpn(VpnCondition {
                    name: None,
                    state: LinkState::Connected,
                }),
            ],
        });
        assert_eq!(
            Needs::of(&document),
            Needs {
                wifi: true,
                wifi_scan: true,
                networks: true,
                vpn: true,
                ..Needs::default()
            }
        );
        assert!(Needs::of(&ProfileDocument::default()).is_empty());
    }
}
