// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Network adapters: what the system reports about them and how a
//! subprofile refers to one.
//!
//! The platform reads the adapters and fills [`NetworkAdapter`] with the help
//! of [`classify`] and [`AdapterStatus::from_interface_status`]. A subprofile
//! stores an [`AdapterReference`], which [`AdapterReference::resolve`] finds
//! again in the current list, after a driver update or on another computer.
//! The rules are described in `docs/network.md#adapter-list`.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::activation::StepOutcome;

/// Stable ID of a network adapter: the interface GUID under Windows.
///
/// It stays the same as long as the adapter is installed, usually also
/// across driver updates, but differs on every computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AdapterId(Uuid);

impl AdapterId {
    /// The ID with the given GUID.
    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    /// The ID with the GUID given as a number, see [`Self::as_u128`].
    pub const fn from_u128(value: u128) -> Self {
        Self(Uuid::from_u128(value))
    }

    /// The GUID as a number, most significant byte first as in its text.
    pub const fn as_u128(&self) -> u128 {
        self.0.as_u128()
    }
}

impl fmt::Display for AdapterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

impl FromStr for AdapterId {
    type Err = uuid::Error;

    /// Reads the GUID with or without braces, e.g. as Windows writes it:
    /// `{2B3C4D5E-0000-4000-8000-000000000001}`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// MAC address of an Ethernet or WLAN adapter (EUI-48).
///
/// Written as six pairs of upper case hex digits separated by hyphens,
/// `00-11-22-33-44-55`, as Windows shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MacAddress([u8; 6]);

impl MacAddress {
    /// The address with the given bytes.
    pub const fn new(bytes: [u8; 6]) -> Self {
        Self(bytes)
    }

    /// The bytes of the address.
    pub const fn bytes(&self) -> [u8; 6] {
        self.0
    }

    /// Whether all bytes are zero, which adapters report when they have no
    /// address.
    pub fn is_zero(&self) -> bool {
        self.0 == [0; 6]
    }
}

impl fmt::Display for MacAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02X}-{b:02X}-{c:02X}-{d:02X}-{e:02X}-{g:02X}")
    }
}

/// Text that is not a MAC address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidMacAddress(String);

impl fmt::Display for InvalidMacAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&tr!("adapter.is-not-a-mac-address", value = self.0))
    }
}

impl std::error::Error for InvalidMacAddress {}

impl FromStr for MacAddress {
    type Err = InvalidMacAddress;

    /// Reads six pairs of hex digits, separated all by `-` or all by `:`,
    /// or without separator (`001122334455`, as CIM reports it).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidMacAddress(s.to_owned());
        let digits: String = match s.len() {
            12 => s.to_owned(),
            17 => {
                let separator = s.as_bytes()[2];
                if separator != b'-' && separator != b':' {
                    return Err(invalid());
                }
                let mut digits = String::with_capacity(12);
                for (index, c) in s.chars().enumerate() {
                    if index % 3 == 2 {
                        if c != char::from(separator) {
                            return Err(invalid());
                        }
                    } else {
                        digits.push(c);
                    }
                }
                digits
            }
            _ => return Err(invalid()),
        };
        let mut bytes = [0u8; 6];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let pair = digits.get(index * 2..index * 2 + 2).ok_or_else(invalid)?;
            if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid());
            }
            *byte = u8::from_str_radix(pair, 16).map_err(|_| invalid())?;
        }
        Ok(Self(bytes))
    }
}

impl Serialize for MacAddress {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for MacAddress {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Kind of a network adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterKind {
    /// Wired Ethernet.
    Lan,
    /// Wireless LAN.
    Wlan,
    /// Virtual adapter without hardware, e.g. of Hyper-V or VMware.
    Virtual,
    /// Adapter of a VPN client or a tunnel.
    Vpn,
    /// Anything else, e.g. Bluetooth or mobile broadband.
    Other,
}

impl fmt::Display for AdapterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Lan => "LAN",
            Self::Wlan => "WLAN",
            Self::Virtual => tr!("adapter.virtual"),
            Self::Vpn => "VPN",
            Self::Other => tr!("common.other"),
        })
    }
}

/// Connection state of a network adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterStatus {
    /// Connected to a network.
    Connected,
    /// Enabled, but without connection, e.g. no cable.
    Disconnected,
    /// Disabled by the user.
    Disabled,
    /// Installed, but the device is not present, e.g. an unplugged USB
    /// adapter.
    NotPresent,
    /// Any other state.
    Unknown,
}

impl AdapterStatus {
    /// The state from the administrative and the operational status of the
    /// interface (`ifAdminStatus`, `ifOperStatus` of RFC 2863), mapped as
    /// `Get-NetAdapter` shows it in its `Status` column.
    pub fn from_interface_status(admin: u32, operational: u32) -> Self {
        /// `ifAdminStatus` down
        const ADMIN_DOWN: u32 = 2;
        match operational {
            1 => Self::Connected,
            2 if admin == ADMIN_DOWN => Self::Disabled,
            // down, dormant, lower layer down
            2 | 5 | 7 => Self::Disconnected,
            6 => Self::NotPresent,
            _ => Self::Unknown,
        }
    }
}

impl fmt::Display for AdapterStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Connected => tr!("adapter.connected"),
            Self::Disconnected => tr!("common.disconnected"),
            Self::Disabled => tr!("common.disabled"),
            Self::NotPresent => tr!("adapter.not-present"),
            Self::Unknown => tr!("common.unknown"),
        })
    }
}

/// A network adapter as the system reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAdapter {
    /// Stable ID.
    pub id: AdapterId,
    /// Name of the connection, e.g. `Ethernet 2`. The user can change it.
    pub name: String,
    /// Description, usually the name of the driver.
    pub description: String,
    /// Kind.
    pub kind: AdapterKind,
    /// Connection state.
    pub status: AdapterStatus,
    /// Current MAC address, if the adapter has one.
    pub mac_address: Option<MacAddress>,
    /// MAC address burnt into the hardware, if known. Differs from the
    /// current one when the address was changed.
    pub permanent_mac_address: Option<MacAddress>,
}

impl NetworkAdapter {
    /// Whether the adapter has the given address as its current or its
    /// permanent MAC address.
    pub fn has_mac_address(&self, address: MacAddress) -> bool {
        self.mac_address == Some(address) || self.permanent_mac_address == Some(address)
    }
}

/// Sorts adapters by name, ignoring case, as lists show them.
pub fn sort_by_name(adapters: &mut [NetworkAdapter]) {
    adapters.sort_by(|a, b| compare_names(&a.name, &b.name));
}

fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn names_equal(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// What the system reports about an adapter, as far as [`classify`] needs it.
///
/// The numbers are those of the CIM class `MSFT_NetAdapter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterTraits<'a> {
    /// `InterfaceType`: IANA ifType, e.g. 6 Ethernet, 71 IEEE 802.11, 23
    /// PPP, 131 tunnel.
    pub interface_type: u32,
    /// `NdisPhysicalMedium`, e.g. 14 IEEE 802.3, 9 native 802.11, 10
    /// Bluetooth, 8 wireless WAN.
    pub physical_medium: u32,
    /// `Virtual`: the adapter is virtual.
    pub is_virtual: bool,
    /// `HardwareInterface`: the adapter belongs to a hardware device.
    pub hardware: bool,
    /// `InterfaceDescription`, usually the name of the driver.
    pub description: &'a str,
    /// `ComponentID` of the driver, e.g. `tap0901`.
    pub component_id: &'a str,
}

/// Terms in the driver name or component ID that mark the adapter of a VPN
/// client. Many VPN clients install a virtual Ethernet adapter that differs
/// from other virtual adapters only by its driver.
pub const VPN_TERMS: &[&str] = &[
    "vpn",
    "tunnel",
    "tap-windows",
    "tap0901",
    "wintun",
    "wireguard",
    "openvpn",
    "anyconnect",
    "pangp",
    "zerotier",
    "tailscale",
];

/// Determines the kind of an adapter. The first matching rule wins:
///
/// 1. VPN: interface type PPP or tunnel, or a term of [`VPN_TERMS`] in the
///    driver name or component ID
/// 2. WLAN: native 802.11 or interface type 802.11, not virtual
/// 3. Other: Bluetooth or mobile broadband
/// 4. Virtual: virtual or without hardware
/// 5. LAN: IEEE 802.3 or interface type Ethernet
/// 6. Other
pub fn classify(traits: &AdapterTraits<'_>) -> AdapterKind {
    const IF_TYPE_ETHERNET: u32 = 6;
    const IF_TYPE_PPP: u32 = 23;
    const IF_TYPE_IEEE80211: u32 = 71;
    const IF_TYPE_TUNNEL: u32 = 131;
    const MEDIUM_WIRELESS_WAN: u32 = 8;
    const MEDIUM_NATIVE_802_11: u32 = 9;
    const MEDIUM_BLUETOOTH: u32 = 10;
    const MEDIUM_802_3: u32 = 14;

    let description = traits.description.to_lowercase();
    let component_id = traits.component_id.to_lowercase();
    let vpn_term = VPN_TERMS
        .iter()
        .any(|term| description.contains(term) || component_id.contains(term));

    if matches!(traits.interface_type, IF_TYPE_PPP | IF_TYPE_TUNNEL) || vpn_term {
        AdapterKind::Vpn
    } else if (traits.physical_medium == MEDIUM_NATIVE_802_11
        || traits.interface_type == IF_TYPE_IEEE80211)
        && !traits.is_virtual
    {
        AdapterKind::Wlan
    } else if matches!(
        traits.physical_medium,
        MEDIUM_BLUETOOTH | MEDIUM_WIRELESS_WAN
    ) {
        AdapterKind::Other
    } else if traits.is_virtual || !traits.hardware {
        AdapterKind::Virtual
    } else if traits.physical_medium == MEDIUM_802_3 || traits.interface_type == IF_TYPE_ETHERNET {
        AdapterKind::Lan
    } else {
        AdapterKind::Other
    }
}

/// Kind of adapter that "first connected adapter" looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionKind {
    /// [`AdapterKind::Lan`]
    Lan,
    /// [`AdapterKind::Wlan`]
    Wlan,
}

impl ConnectionKind {
    /// The adapter kind it stands for.
    pub fn adapter_kind(self) -> AdapterKind {
        match self {
            Self::Lan => AdapterKind::Lan,
            Self::Wlan => AdapterKind::Wlan,
        }
    }
}

impl fmt::Display for ConnectionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.adapter_kind().fmt(f)
    }
}

/// A chosen adapter as a subprofile stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedAdapter {
    /// Interface GUID on the computer where the adapter was chosen.
    pub id: AdapterId,
    /// Name of the connection when it was chosen.
    pub name: String,
    /// Description when it was chosen.
    pub description: Option<String>,
    /// Permanent MAC address, without one the current address.
    pub mac_address: Option<MacAddress>,
}

impl FixedAdapter {
    /// The reference to an adapter of the current list.
    pub fn from_adapter(adapter: &NetworkAdapter) -> Self {
        Self {
            id: adapter.id,
            name: adapter.name.clone(),
            description: Some(adapter.description.clone()).filter(|text| !text.is_empty()),
            mac_address: adapter.permanent_mac_address.or(adapter.mac_address),
        }
    }
}

/// The adapter a subprofile applies to.
///
/// In the profile file it is the property `adapter` of a subprofile, in one
/// of two forms:
///
/// ```json
/// { "id": "2b3c4d5e-…", "name": "Ethernet 2", "description": "…", "macAddress": "00-11-22-33-44-55" }
/// { "firstConnected": ["lan", "wlan"] }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "AdapterReferenceFile", into = "AdapterReferenceFile")]
pub enum AdapterReference {
    /// A chosen adapter.
    Fixed(FixedAdapter),
    /// The first connected adapter of the first kind in the list that has
    /// one: `[Lan, Wlan]` prefers LAN. Never empty, no kind twice.
    FirstConnected(Vec<ConnectionKind>),
}

/// Why an adapter reference was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchedBy {
    /// Same interface GUID.
    Id,
    /// Same MAC address.
    MacAddress,
    /// Same name, ignoring case.
    Name,
    /// First connected adapter of a kind.
    FirstConnected(ConnectionKind),
}

/// Result of [`AdapterReference::resolve`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution<'a> {
    /// The adapter was found.
    Found {
        /// The adapter.
        adapter: &'a NetworkAdapter,
        /// How it was found.
        by: MatchedBy,
    },
    /// Several adapters match equally well; none is chosen.
    Ambiguous,
    /// No adapter matches.
    NotFound,
}

impl AdapterReference {
    /// Finds the adapter in the current list, which is in the order of the
    /// adapter list (by name).
    ///
    /// A fixed adapter is looked for by interface GUID, then by MAC address
    /// (current or permanent; if several adapters have it, the one with the
    /// same name), then by name. "First connected" takes the first connected
    /// adapter of the first kind that has one.
    pub fn resolve<'a>(&self, adapters: &'a [NetworkAdapter]) -> Resolution<'a> {
        match self {
            Self::Fixed(fixed) => resolve_fixed(fixed, adapters),
            Self::FirstConnected(kinds) => kinds
                .iter()
                .find_map(|&kind| {
                    adapters
                        .iter()
                        .find(|adapter| {
                            adapter.kind == kind.adapter_kind()
                                && adapter.status == AdapterStatus::Connected
                        })
                        .map(|adapter| Resolution::Found {
                            adapter,
                            by: MatchedBy::FirstConnected(kind),
                        })
                })
                .unwrap_or(Resolution::NotFound),
        }
    }

    /// Short text for lists and logs, e.g. `Ethernet 2` or
    /// `first connected LAN or WLAN adapter`.
    pub fn describe(&self) -> String {
        match self {
            Self::Fixed(fixed) => fixed.name.clone(),
            Self::FirstConnected(kinds) => {
                let kinds: Vec<String> = kinds.iter().map(ToString::to_string).collect();
                tr!(
                    "adapter.first-connected-adapter",
                    kinds = kinds.join(tr!("common.or"))
                )
            }
        }
    }
}

fn resolve_fixed<'a>(fixed: &FixedAdapter, adapters: &'a [NetworkAdapter]) -> Resolution<'a> {
    let found = |adapter, by| Resolution::Found { adapter, by };
    if let Some(adapter) = adapters.iter().find(|adapter| adapter.id == fixed.id) {
        return found(adapter, MatchedBy::Id);
    }
    if let Some(address) = fixed.mac_address {
        let same_address: Vec<&NetworkAdapter> = adapters
            .iter()
            .filter(|adapter| adapter.has_mac_address(address))
            .collect();
        match same_address.as_slice() {
            [] => {}
            [adapter] => return found(adapter, MatchedBy::MacAddress),
            several => {
                let mut same_name = several
                    .iter()
                    .filter(|adapter| names_equal(&adapter.name, &fixed.name));
                return match (same_name.next(), same_name.next()) {
                    (Some(adapter), None) => found(adapter, MatchedBy::MacAddress),
                    _ => Resolution::Ambiguous,
                };
            }
        }
    }
    let mut same_name = adapters
        .iter()
        .filter(|adapter| names_equal(&adapter.name, &fixed.name));
    match (same_name.next(), same_name.next()) {
        (Some(adapter), None) => found(adapter, MatchedBy::Name),
        (Some(_), Some(_)) => Resolution::Ambiguous,
        (None, _) => Resolution::NotFound,
    }
}

/// The adapter of a subprofile, found by [`find_usable_adapter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundAdapter<'a> {
    /// The adapter.
    pub adapter: &'a NetworkAdapter,
    /// How it was found.
    pub by: MatchedBy,
}

impl FoundAdapter<'_> {
    /// Name of the adapter for messages. Says how it was found unless by its
    /// ID, because then it may be another adapter than the chosen one, e.g.
    /// `Ethernet 6 (found by MAC address)`.
    pub fn label(&self) -> String {
        let name = &self.adapter.name;
        match self.by {
            MatchedBy::Id => name.clone(),
            MatchedBy::MacAddress => tr!("adapter.found-by-mac-address", name),
            MatchedBy::Name => tr!("adapter.found-by-name", name),
            MatchedBy::FirstConnected(kind) => tr!("adapter.found-as-first-connected", name, kind),
        }
    }
}

/// Finds the adapter of a subprofile in the current list, for a setting that
/// applies to it or reads from it.
///
/// Fails if the subprofile has no adapter, the adapter is not found or not
/// unique, disabled or not present. A disconnected adapter is usable. The
/// error of a found but unusable adapter starts with its
/// [label](FoundAdapter::label).
pub fn find_usable_adapter<'a>(
    reference: Option<&AdapterReference>,
    adapters: &'a [NetworkAdapter],
) -> Result<FoundAdapter<'a>, String> {
    let found = find_present_adapter(reference, adapters)?;
    match found.adapter.status {
        AdapterStatus::Disabled => Err(tr!(
            "adapter.the-adapter-is-disabled",
            found = found.label()
        )),
        _ => Ok(found),
    }
}

/// Finds the adapter of a subprofile in the current list like
/// [`find_usable_adapter`], but also if it is disabled, for a setting that
/// switches the adapter on or off.
pub fn find_present_adapter<'a>(
    reference: Option<&AdapterReference>,
    adapters: &'a [NetworkAdapter],
) -> Result<FoundAdapter<'a>, String> {
    let Some(reference) = reference else {
        return Err(tr!("common.the-subprofile-has-no-network").to_owned());
    };
    let found = match reference.resolve(adapters) {
        Resolution::Found { adapter, by } => FoundAdapter { adapter, by },
        Resolution::Ambiguous => {
            return Err(tr!(
                "adapter.several-network-adapters-match",
                reference = reference.describe()
            ));
        }
        Resolution::NotFound => {
            return Err(match reference {
                AdapterReference::Fixed(fixed) => {
                    tr!("adapter.network-adapter-not-found", name = fixed.name)
                }
                AdapterReference::FirstConnected(kinds) => {
                    let kinds: Vec<String> = kinds.iter().map(ToString::to_string).collect();
                    tr!(
                        "adapter.no-connected-adapter-found",
                        kinds = kinds.join(tr!("common.or"))
                    )
                }
            });
        }
    };
    match found.adapter.status {
        AdapterStatus::NotPresent => Err(tr!(
            "adapter.the-adapter-is-not-present",
            found = found.label()
        )),
        AdapterStatus::Connected
        | AdapterStatus::Disconnected
        | AdapterStatus::Disabled
        | AdapterStatus::Unknown => Ok(found),
    }
}

/// Applies a setting to the adapter of its subprofile.
///
/// Finds the adapter in the current list with [`find_usable_adapter`] and
/// calls `apply` with it. The step fails without calling `apply` if the list
/// cannot be read or no usable adapter is found. The message of the step
/// starts with the [label](FoundAdapter::label) of the adapter.
pub fn apply_to_adapter(
    reference: Option<&AdapterReference>,
    adapters: Result<Vec<NetworkAdapter>, String>,
    apply: impl FnOnce(&NetworkAdapter) -> StepOutcome,
) -> StepOutcome {
    apply_to_found(reference, adapters, find_usable_adapter, apply)
}

/// Applies a setting that switches the adapter of its subprofile on or off,
/// like [`apply_to_adapter`] but with [`find_present_adapter`]: a disabled
/// adapter is passed on as well.
pub fn apply_to_present_adapter(
    reference: Option<&AdapterReference>,
    adapters: Result<Vec<NetworkAdapter>, String>,
    apply: impl FnOnce(&NetworkAdapter) -> StepOutcome,
) -> StepOutcome {
    apply_to_found(reference, adapters, find_present_adapter, apply)
}

fn apply_to_found(
    reference: Option<&AdapterReference>,
    adapters: Result<Vec<NetworkAdapter>, String>,
    find: for<'a> fn(
        Option<&AdapterReference>,
        &'a [NetworkAdapter],
    ) -> Result<FoundAdapter<'a>, String>,
    apply: impl FnOnce(&NetworkAdapter) -> StepOutcome,
) -> StepOutcome {
    if reference.is_none() {
        return StepOutcome::failed(tr!("common.the-subprofile-has-no-network"));
    }
    let adapters = match adapters {
        Ok(adapters) => adapters,
        Err(error) => {
            return StepOutcome::failed(tr!("common.cannot-read-the-network-adapters", error));
        }
    };
    let found = match find(reference, &adapters) {
        Ok(found) => found,
        Err(error) => return StepOutcome::failed(error),
    };
    let label = found.label();
    let mut outcome = apply(found.adapter);
    outcome.message = Some(match outcome.message {
        Some(message) => format!("{label}: {message}"),
        None => label,
    });
    outcome
}

/// [`AdapterReference`] as it stands in the file: one object for both forms.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AdapterReferenceFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<AdapterId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mac_address: Option<MacAddress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_connected: Option<Vec<ConnectionKind>>,
}

impl TryFrom<AdapterReferenceFile> for AdapterReference {
    type Error = String;

    fn try_from(file: AdapterReferenceFile) -> Result<Self, Self::Error> {
        match file {
            AdapterReferenceFile {
                id: None,
                name: None,
                description: None,
                mac_address: None,
                first_connected: Some(kinds),
            } => {
                if kinds.is_empty() {
                    return Err(tr!("adapter.firstconnected-needs-at-least-one").to_owned());
                }
                if kinds
                    .iter()
                    .enumerate()
                    .any(|(index, kind)| kinds[..index].contains(kind))
                {
                    return Err(tr!("adapter.firstconnected-names-an-adapter-kind").to_owned());
                }
                Ok(Self::FirstConnected(kinds))
            }
            AdapterReferenceFile {
                first_connected: Some(_),
                ..
            } => Err(tr!("adapter.an-adapter-has-either-firstconnected").to_owned()),
            AdapterReferenceFile {
                id: Some(id),
                name: Some(name),
                description,
                mac_address,
                first_connected: None,
            } => Ok(Self::Fixed(FixedAdapter {
                id,
                name,
                description,
                mac_address,
            })),
            AdapterReferenceFile { .. } => Err(tr!("adapter.an-adapter-needs-id-and").to_owned()),
        }
    }
}

impl From<AdapterReference> for AdapterReferenceFile {
    fn from(reference: AdapterReference) -> Self {
        match reference {
            AdapterReference::Fixed(fixed) => Self {
                id: Some(fixed.id),
                name: Some(fixed.name),
                description: fixed.description,
                mac_address: fixed.mac_address,
                first_connected: None,
            },
            AdapterReference::FirstConnected(kinds) => Self {
                id: None,
                name: None,
                description: None,
                mac_address: None,
                first_connected: Some(kinds),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC_A: MacAddress = MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
    const MAC_B: MacAddress = MacAddress::new([0x02, 0x00, 0x4c, 0x4f, 0x4f, 0x50]);

    fn adapter(name: &str, kind: AdapterKind, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: AdapterId::from_uuid(Uuid::new_v4()),
            name: name.to_owned(),
            description: format!("{name} driver"),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn lan(name: &str) -> NetworkAdapter {
        adapter(name, AdapterKind::Lan, AdapterStatus::Connected)
    }

    fn traits(interface_type: u32, physical_medium: u32) -> AdapterTraits<'static> {
        AdapterTraits {
            interface_type,
            physical_medium,
            is_virtual: false,
            hardware: true,
            description: "Some Controller",
            component_id: "PCI\\VEN_8086",
        }
    }

    #[test]
    fn mac_address_is_read_in_common_notations() {
        for text in ["00-11-22-33-44-55", "00:11:22:33:44:55", "001122334455"] {
            assert_eq!(text.parse::<MacAddress>(), Ok(MAC_A), "{text}");
        }
        assert_eq!(
            "02004c4f4f50".parse::<MacAddress>().unwrap().to_string(),
            "02-00-4C-4F-4F-50"
        );
        for text in [
            "",
            "00-11-22-33-44",
            "00-11-22-33-44-5G",
            "00-11:22-33-44-55",
            "00_11_22_33_44_55",
            "0011223344556677",
            "+0+1+2+3+4+5",
        ] {
            assert!(text.parse::<MacAddress>().is_err(), "{text}");
        }
        assert!(MacAddress::new([0; 6]).is_zero());
    }

    #[test]
    fn adapter_id_reads_windows_guid_with_braces() {
        let id: AdapterId = "{2B3C4D5E-0000-4000-8000-000000000001}".parse().unwrap();
        assert_eq!(id.to_string(), "2b3c4d5e-0000-4000-8000-000000000001");
        assert_eq!(id.to_string().parse::<AdapterId>().unwrap(), id);
    }

    #[test]
    fn status_follows_get_net_adapter() {
        let status = AdapterStatus::from_interface_status;
        assert_eq!(status(1, 1), AdapterStatus::Connected);
        assert_eq!(status(1, 2), AdapterStatus::Disconnected);
        assert_eq!(status(2, 2), AdapterStatus::Disabled);
        assert_eq!(status(1, 5), AdapterStatus::Disconnected);
        assert_eq!(status(1, 7), AdapterStatus::Disconnected);
        assert_eq!(status(1, 6), AdapterStatus::NotPresent);
        assert_eq!(status(1, 3), AdapterStatus::Unknown);
        assert_eq!(status(1, 4), AdapterStatus::Unknown);
    }

    #[test]
    fn ethernet_and_wlan_hardware_are_classified() {
        assert_eq!(classify(&traits(6, 14)), AdapterKind::Lan);
        assert_eq!(classify(&traits(71, 9)), AdapterKind::Wlan);
        // Loopback test adapter: Ethernet type, unspecified medium.
        assert_eq!(classify(&traits(6, 0)), AdapterKind::Lan);
        assert_eq!(classify(&traits(53, 0)), AdapterKind::Other);
    }

    #[test]
    fn virtual_adapters_are_classified() {
        let hyper_v = AdapterTraits {
            is_virtual: true,
            hardware: false,
            description: "Hyper-V Virtual Ethernet Adapter",
            ..traits(6, 14)
        };
        assert_eq!(classify(&hyper_v), AdapterKind::Virtual);
        let no_hardware = AdapterTraits {
            hardware: false,
            ..traits(6, 14)
        };
        assert_eq!(classify(&no_hardware), AdapterKind::Virtual);
        let wifi_direct = AdapterTraits {
            is_virtual: true,
            hardware: false,
            description: "Microsoft Wi-Fi Direct Virtual Adapter",
            ..traits(71, 9)
        };
        assert_eq!(classify(&wifi_direct), AdapterKind::Virtual);
    }

    #[test]
    fn vpn_adapters_are_classified() {
        assert_eq!(classify(&traits(23, 0)), AdapterKind::Vpn);
        assert_eq!(classify(&traits(131, 0)), AdapterKind::Vpn);
        let tap = AdapterTraits {
            is_virtual: true,
            hardware: false,
            description: "TAP-Windows Adapter V9",
            component_id: "tap0901",
            ..traits(6, 14)
        };
        assert_eq!(classify(&tap), AdapterKind::Vpn);
        let wireguard = AdapterTraits {
            description: "WireGuard Tunnel",
            component_id: "wintun",
            ..traits(53, 0)
        };
        assert_eq!(classify(&wireguard), AdapterKind::Vpn);
    }

    #[test]
    fn bluetooth_and_mobile_broadband_are_other() {
        assert_eq!(classify(&traits(6, 10)), AdapterKind::Other);
        assert_eq!(classify(&traits(243, 8)), AdapterKind::Other);
    }

    #[test]
    fn adapters_are_sorted_by_name_ignoring_case() {
        let mut adapters = vec![lan("WLAN"), lan("ethernet 2"), lan("Ethernet")];
        sort_by_name(&mut adapters);
        let names: Vec<&str> = adapters.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Ethernet", "ethernet 2", "WLAN"]);
    }

    #[test]
    fn fixed_adapter_keeps_permanent_address() {
        let mut adapter = lan("Ethernet");
        adapter.mac_address = Some(MAC_B);
        adapter.permanent_mac_address = Some(MAC_A);
        let fixed = FixedAdapter::from_adapter(&adapter);
        assert_eq!(fixed.mac_address, Some(MAC_A));
        assert_eq!(fixed.description.as_deref(), Some("Ethernet driver"));
        adapter.permanent_mac_address = None;
        adapter.description.clear();
        let fixed = FixedAdapter::from_adapter(&adapter);
        assert_eq!(fixed.mac_address, Some(MAC_B));
        assert_eq!(fixed.description, None);
    }

    #[test]
    fn fixed_adapter_is_found_by_id_first() {
        let mut chosen = lan("Ethernet");
        chosen.permanent_mac_address = Some(MAC_A);
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&chosen));
        // After a rename and with another adapter of the old name.
        chosen.name = "Machine".to_owned();
        let adapters = [lan("Ethernet"), chosen.clone()];
        assert_eq!(
            reference.resolve(&adapters),
            Resolution::Found {
                adapter: &adapters[1],
                by: MatchedBy::Id
            }
        );
    }

    #[test]
    fn fixed_adapter_is_found_by_mac_address_after_reinstall() {
        let mut chosen = lan("Ethernet");
        chosen.permanent_mac_address = Some(MAC_A);
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&chosen));
        let mut reinstalled = lan("Ethernet 3");
        reinstalled.mac_address = Some(MAC_A);
        let adapters = [lan("Ethernet"), reinstalled];
        assert_eq!(
            reference.resolve(&adapters),
            Resolution::Found {
                adapter: &adapters[1],
                by: MatchedBy::MacAddress
            }
        );
    }

    #[test]
    fn shared_mac_address_is_decided_by_name() {
        let mut chosen = lan("Ethernet");
        chosen.permanent_mac_address = Some(MAC_A);
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&chosen));
        // An external Hyper-V switch takes the address of its adapter.
        let mut physical = lan("ethernet");
        physical.permanent_mac_address = Some(MAC_A);
        let mut switch = adapter(
            "vEthernet (External)",
            AdapterKind::Virtual,
            AdapterStatus::Connected,
        );
        switch.mac_address = Some(MAC_A);
        let adapters = [physical, switch];
        assert_eq!(
            reference.resolve(&adapters),
            Resolution::Found {
                adapter: &adapters[0],
                by: MatchedBy::MacAddress
            }
        );

        let mut renamed = adapters.clone();
        renamed[0].name = "Machine".to_owned();
        assert_eq!(reference.resolve(&renamed), Resolution::Ambiguous);
    }

    #[test]
    fn fixed_adapter_is_found_by_name_on_another_computer() {
        let mut chosen = lan("Machine");
        chosen.permanent_mac_address = Some(MAC_A);
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&chosen));
        let adapters = [lan("Ethernet"), lan("MACHINE")];
        assert_eq!(
            reference.resolve(&adapters),
            Resolution::Found {
                adapter: &adapters[1],
                by: MatchedBy::Name
            }
        );
        assert_eq!(reference.resolve(&adapters[..1]), Resolution::NotFound);
    }

    #[test]
    fn first_connected_prefers_kinds_in_order() {
        let adapters = [
            adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Disconnected),
            adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Connected),
            adapter("VMnet1", AdapterKind::Virtual, AdapterStatus::Connected),
            adapter("WLAN", AdapterKind::Wlan, AdapterStatus::Connected),
        ];
        let lan_first =
            AdapterReference::FirstConnected(vec![ConnectionKind::Lan, ConnectionKind::Wlan]);
        assert_eq!(
            lan_first.resolve(&adapters),
            Resolution::Found {
                adapter: &adapters[1],
                by: MatchedBy::FirstConnected(ConnectionKind::Lan)
            }
        );
        let wlan_first =
            AdapterReference::FirstConnected(vec![ConnectionKind::Wlan, ConnectionKind::Lan]);
        assert_eq!(
            wlan_first.resolve(&adapters),
            Resolution::Found {
                adapter: &adapters[3],
                by: MatchedBy::FirstConnected(ConnectionKind::Wlan)
            }
        );
        let only_wlan = AdapterReference::FirstConnected(vec![ConnectionKind::Wlan]);
        assert_eq!(only_wlan.resolve(&adapters[..3]), Resolution::NotFound);
        assert_eq!(lan_first.describe(), "first connected LAN or WLAN adapter");
    }

    #[test]
    fn references_are_written_in_both_forms() {
        let fixed = AdapterReference::Fixed(FixedAdapter {
            id: "2b3c4d5e-0000-4000-8000-000000000001".parse().unwrap(),
            name: "Ethernet 2".to_owned(),
            description: None,
            mac_address: Some(MAC_A),
        });
        let text = serde_json::to_string(&fixed).unwrap();
        assert_eq!(
            text,
            r#"{"id":"2b3c4d5e-0000-4000-8000-000000000001","name":"Ethernet 2","macAddress":"00-11-22-33-44-55"}"#
        );
        assert_eq!(
            serde_json::from_str::<AdapterReference>(&text).unwrap(),
            fixed
        );

        let first =
            AdapterReference::FirstConnected(vec![ConnectionKind::Lan, ConnectionKind::Wlan]);
        let text = serde_json::to_string(&first).unwrap();
        assert_eq!(text, r#"{"firstConnected":["lan","wlan"]}"#);
        assert_eq!(
            serde_json::from_str::<AdapterReference>(&text).unwrap(),
            first
        );
    }

    #[test]
    fn invalid_references_are_rejected() {
        let error = |text: &str| {
            serde_json::from_str::<AdapterReference>(text)
                .unwrap_err()
                .to_string()
        };
        assert!(error(r#"{"firstConnected":[]}"#).contains("at least one"));
        assert!(error(r#"{"firstConnected":["lan","lan"]}"#).contains("twice"));
        assert!(error(r#"{"firstConnected":["bluetooth"]}"#).contains("unknown variant"));
        assert!(error(r#"{"firstConnected":["lan"],"name":"Ethernet"}"#).contains("not both"));
        assert!(error(r#"{"name":"Ethernet"}"#).contains("needs `id` and `name`"));
        assert!(error(r#"{}"#).contains("needs `id` and `name`"));
        assert!(error(r#"{"id":"x","name":"E"}"#).contains("invalid"));
        assert!(
            error(r#"{"id":"2b3c4d5e-0000-4000-8000-000000000001","name":"E","macAddress":"1"}"#)
                .contains("not a MAC address")
        );
        assert!(error(r#"{"index":3}"#).contains("unknown field `index`"));
    }

    fn reference(adapter: &NetworkAdapter) -> AdapterReference {
        AdapterReference::Fixed(FixedAdapter::from_adapter(adapter))
    }

    #[test]
    fn setting_is_applied_to_the_found_adapter() {
        let adapters = vec![lan("Ethernet 1"), lan("Ethernet 2")];
        let wanted = reference(&adapters[1]);
        let outcome = apply_to_adapter(Some(&wanted), Ok(adapters.clone()), |adapter| {
            assert_eq!(adapter.name, "Ethernet 2");
            StepOutcome::succeeded()
        });
        assert_eq!(outcome.message.as_deref(), Some("Ethernet 2"));

        let mut renamed = wanted.clone();
        if let AdapterReference::Fixed(fixed) = &mut renamed {
            fixed.id = AdapterId::from_uuid(Uuid::new_v4());
        }
        let outcome = apply_to_adapter(Some(&renamed), Ok(adapters.clone()), |_| {
            StepOutcome::warning("check the gateway")
        });
        assert_eq!(
            outcome,
            StepOutcome::warning("Ethernet 2 (found by name): check the gateway")
        );

        let first = AdapterReference::FirstConnected(vec![ConnectionKind::Lan]);
        let outcome = apply_to_adapter(Some(&first), Ok(adapters), |_| StepOutcome::skipped());
        assert_eq!(
            outcome.message.as_deref(),
            Some("Ethernet 1 (first connected LAN adapter)")
        );
    }

    #[test]
    fn missing_or_unusable_adapter_fails_the_step() {
        let never = |_: &NetworkAdapter| -> StepOutcome { panic!("must not be applied") };
        let adapters = vec![
            lan("Ethernet 1"),
            adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Disabled),
            adapter("Ethernet 3", AdapterKind::Lan, AdapterStatus::NotPresent),
            adapter("Ethernet 4", AdapterKind::Lan, AdapterStatus::Disconnected),
        ];
        let failed = |reference: Option<&AdapterReference>, list: Result<_, String>| {
            apply_to_adapter(reference, list, never).message.unwrap()
        };
        assert_eq!(
            failed(None, Ok(adapters.clone())),
            "the subprofile has no network adapter"
        );
        let first = reference(&adapters[0]);
        assert_eq!(
            failed(Some(&first), Err("access denied".to_owned())),
            "cannot read the network adapters: access denied"
        );
        assert_eq!(
            failed(Some(&first), Ok(Vec::new())),
            "network adapter 'Ethernet 1' not found"
        );
        let wlan =
            AdapterReference::FirstConnected(vec![ConnectionKind::Wlan, ConnectionKind::Lan]);
        assert_eq!(
            failed(Some(&wlan), Ok(adapters[1..].to_vec())),
            "no connected WLAN or LAN adapter found"
        );
        assert_eq!(
            failed(Some(&reference(&adapters[1])), Ok(adapters.clone())),
            "Ethernet 2: the adapter is disabled"
        );
        assert_eq!(
            failed(Some(&reference(&adapters[2])), Ok(adapters.clone())),
            "Ethernet 3: the adapter is not present"
        );
        let twice = vec![lan("Ethernet"), lan("ethernet")];
        let by_name = AdapterReference::Fixed(FixedAdapter {
            id: AdapterId::from_uuid(Uuid::new_v4()),
            name: "Ethernet".to_owned(),
            description: None,
            mac_address: None,
        });
        assert_eq!(
            failed(Some(&by_name), Ok(twice)),
            "several network adapters match 'Ethernet'"
        );

        let outcome =
            apply_to_adapter(Some(&reference(&adapters[3])), Ok(adapters.clone()), |_| {
                StepOutcome::succeeded()
            });
        assert_eq!(outcome.status, crate::activation::StepStatus::Succeeded);
    }

    #[test]
    fn switching_settings_get_a_disabled_adapter_too() {
        let adapters = vec![
            adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Disabled),
            adapter("Ethernet 3", AdapterKind::Lan, AdapterStatus::NotPresent),
        ];
        let outcome = apply_to_present_adapter(
            Some(&reference(&adapters[0])),
            Ok(adapters.clone()),
            |adapter| {
                assert_eq!(adapter.status, AdapterStatus::Disabled);
                StepOutcome::warning("done")
            },
        );
        assert_eq!(outcome, StepOutcome::warning("Ethernet 2: done"));
        let outcome =
            apply_to_present_adapter(Some(&reference(&adapters[1])), Ok(adapters.clone()), |_| {
                panic!("must not be applied")
            });
        assert_eq!(
            outcome,
            StepOutcome::failed("Ethernet 3: the adapter is not present")
        );
        let outcome =
            apply_to_present_adapter(None, Ok(adapters), |_| panic!("must not be applied"));
        assert_eq!(
            outcome,
            StepOutcome::failed("the subprofile has no network adapter")
        );
    }

    #[test]
    fn adapter_id_as_number_follows_its_text() {
        let id: AdapterId = "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap();
        assert_eq!(id.as_u128(), 0x1a2b_3c4d_0000_4000_8000_0000_0000_0079);
    }
}
