// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Capturing the current state of the computer as settings.
//!
//! - [`capture_setting`] reads one setting of a subprofile; the caller
//!   replaces it.
//! - [`capture_profile`] replaces every setting of a profile with the
//!   current state.
//! - [`new_profile`] creates a profile with one subprofile per adapter.
//!
//! Nothing here saves a profile. The state is read through a
//! [`StateReader`], which `netmorph-platform` implements; reading needs no
//! administrator rights and no service. Design:
//! `docs/network.md#capturing-the-current-settings`.

use std::collections::BTreeSet;
use std::fmt;

use netmorph_i18n::tr;

use crate::adapter::{
    AdapterId, AdapterKind, AdapterReference, AdapterStatus, FixedAdapter, NetworkAdapter,
    find_usable_adapter,
};
use crate::bindings::{Binding, BindingsSetting};
use crate::default_printer::{DefaultPrinterSetting, PrinterState};
use crate::dns::{
    DnsSearchListSetting, DnsSuffixSetting, DnsSuffixState, PrimaryDnsSuffixSetting, SystemDnsState,
};
use crate::driver::{DriverPropertiesSetting, DriverProperty};
use crate::hosts::HostsSetting;
use crate::interface_metric::{InterfaceMetricSetting, InterfaceMetricState};
use crate::ipv4::{Ipv4Setting, Ipv4State};
use crate::ipv6::{Ipv6Setting, Ipv6State};
use crate::mac_address::{MacAddressSetting, MacAddressState};
use crate::netbios::{NetbiosMode, NetbiosSetting};
use crate::network_category::{NetworkCategorySetting, NetworkProfile};
use crate::network_drives::{MappedDrive, NetworkDrivesSetting};
use crate::profile::{Profile, Subprofile};
use crate::proxy::{ProxySetting, WinhttpProxySetting};
use crate::routes::{Route, RoutesSetting};
use crate::setting::{Setting, SettingKind};
use crate::wifi_connection::{WifiConnectionSetting, WifiState};

/// Reads the current state of the computer.
pub trait StateReader {
    /// The network adapters, sorted by name.
    fn adapters(&self) -> Result<Vec<NetworkAdapter>, String>;

    /// The IPv4 configuration of an adapter that Windows restores after a
    /// restart.
    fn ipv4(&self, adapter: AdapterId) -> Result<Ipv4State, String>;

    /// The IPv6 configuration of an adapter that Windows restores after a
    /// restart.
    fn ipv6(&self, adapter: AdapterId) -> Result<Ipv6State, String>;

    /// DNS suffix and registration of an adapter.
    fn dns_suffix(&self, adapter: AdapterId) -> Result<DnsSuffixState, String>;

    /// NetBIOS over TCP/IP of an adapter.
    fn netbios(&self, adapter: AdapterId) -> Result<NetbiosMode, String>;

    /// The interface metric of an adapter.
    fn interface_metric(&self, adapter: AdapterId) -> Result<InterfaceMetricState, String>;

    /// The static routes of an adapter, without default routes.
    fn routes(&self, adapter: AdapterId) -> Result<Vec<Route>, String>;

    /// The DNS settings of the computer.
    fn system_dns(&self) -> Result<SystemDnsState, String>;

    /// The content of the hosts file; empty if there is none.
    fn hosts(&self) -> Result<Vec<u8>, String>;

    /// The network drives of the user session, connected or remembered.
    fn network_drives(&self) -> Result<Vec<MappedDrive>, String>;

    /// The printers of the user session, the default printer and who
    /// manages it.
    fn printers(&self) -> Result<PrinterState, String>;

    /// The proxy of the user session; parts that are off are empty.
    fn proxy(&self) -> Result<ProxySetting, String>;

    /// The proxy of WinHTTP for the computer.
    fn winhttp_proxy(&self) -> Result<WinhttpProxySetting, String>;

    /// The advanced properties the driver of an adapter offers.
    fn driver_properties(&self, adapter: AdapterId) -> Result<Vec<DriverProperty>, String>;

    /// The own and the current MAC address of an adapter.
    fn mac_address(&self, adapter: AdapterId) -> Result<MacAddressState, String>;

    /// The bindings of an adapter, without hidden components.
    fn bindings(&self, adapter: AdapterId) -> Result<Vec<Binding>, String>;

    /// The networks Windows identified at an adapter.
    fn networks(&self, adapter: AdapterId) -> Result<Vec<NetworkProfile>, String>;

    /// The WLAN profiles and the connection of a Wi-Fi adapter. Fails for
    /// an adapter that is none.
    fn wifi(&self, adapter: AdapterId) -> Result<WifiState, String>;
}

/// How capturing a setting went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureStatus {
    /// The setting describes the current state.
    Captured,
    /// The setting describes the current state except for parts it cannot
    /// express; the message names them.
    Warning,
    /// The state could not be read or not be stored as a valid setting.
    Failed,
    /// The kind cannot be captured.
    NotSupported,
}

impl fmt::Display for CaptureStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Captured => tr!("capture.captured"),
            Self::Warning => tr!("capture.warning"),
            Self::Failed => tr!("capture.failed"),
            Self::NotSupported => tr!("common.not-supported"),
        })
    }
}

/// Result of capturing one setting.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingCapture {
    /// How it went.
    pub status: CaptureStatus,
    /// The captured content, with [`CaptureStatus::Captured`] and
    /// [`CaptureStatus::Warning`].
    pub kind: Option<SettingKind>,
    /// For the user. Starts with the adapter for settings of an adapter.
    pub message: Option<String>,
}

impl SettingCapture {
    fn captured(kind: SettingKind, label: String, dropped: &[String]) -> Self {
        if dropped.is_empty() {
            Self {
                status: CaptureStatus::Captured,
                kind: Some(kind),
                message: Some(label),
            }
        } else {
            Self {
                status: CaptureStatus::Warning,
                kind: Some(kind),
                message: Some(format!("{label}: {}", dropped.join("; "))),
            }
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            status: CaptureStatus::Failed,
            kind: None,
            message: Some(message.into()),
        }
    }

    fn not_supported(kind: &SettingKind) -> Self {
        Self {
            status: CaptureStatus::NotSupported,
            kind: None,
            message: Some(tr!(
                "capture.settings-of-kind-cannot-be",
                kind = kind.name()
            )),
        }
    }
}

/// Result of capturing one setting of a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureEntry {
    /// Name of the subprofile.
    pub subprofile: String,
    /// Kind of the setting, as `kind` in the file.
    pub kind: &'static str,
    /// How it went.
    pub status: CaptureStatus,
    /// For the user.
    pub message: Option<String>,
}

/// Empty settings of the kinds that [`new_profile`] captures for every
/// adapter: those that apply to an adapter and can be captured.
pub fn adapter_kinds() -> Vec<SettingKind> {
    vec![
        SettingKind::Ipv4(Ipv4Setting::default()),
        SettingKind::Ipv6(Ipv6Setting::default()),
        SettingKind::DnsSuffix(DnsSuffixSetting::default()),
        SettingKind::Netbios(NetbiosSetting::default()),
        SettingKind::InterfaceMetric(InterfaceMetricSetting::default()),
        SettingKind::Routes(RoutesSetting::default()),
    ]
}

/// Empty settings of the kinds of the driver and the network of an adapter,
/// which "Read current settings" captures besides [`adapter_kinds`], but a
/// new profile does not: it would force the bindings and the network
/// category of the place where it was made.
pub fn driver_kinds() -> Vec<SettingKind> {
    vec![
        SettingKind::DriverProperties(DriverPropertiesSetting::default()),
        SettingKind::MacAddress(MacAddressSetting::default()),
        SettingKind::Bindings(BindingsSetting::default()),
        SettingKind::NetworkCategory(NetworkCategorySetting::default()),
    ]
}

/// Reads the current state for one setting of a subprofile.
///
/// Only the variant of `kind` matters, not its content. `adapter` is the
/// adapter of the subprofile; it is found with the rules of an activation
/// ([`find_usable_adapter`]). The subprofile is not changed: the caller
/// replaces the setting, keeping its `apply` flag and delay.
pub fn capture_setting(
    kind: &SettingKind,
    adapter: Option<&AdapterReference>,
    reader: &impl StateReader,
) -> SettingCapture {
    let adapters = if kind.uses_adapter() {
        reader.adapters()
    } else {
        Ok(Vec::new())
    };
    capture_with(kind, adapter, &adapters, reader)
}

/// Replaces every setting of every subprofile with the current state,
/// applied or not. A setting that cannot be captured stays as it is. Returns
/// one entry per setting, in the order of the profile.
pub fn capture_profile(profile: &mut Profile, reader: &impl StateReader) -> Vec<CaptureEntry> {
    let needs_adapters = profile
        .subprofiles
        .iter()
        .flat_map(|subprofile| &subprofile.settings)
        .any(|setting| setting.kind.uses_adapter());
    let adapters = if needs_adapters {
        reader.adapters()
    } else {
        Ok(Vec::new())
    };
    let mut entries = Vec::new();
    for subprofile in &mut profile.subprofiles {
        for setting in &mut subprofile.settings {
            let capture = capture_with(
                &setting.kind,
                subprofile.adapter.as_ref(),
                &adapters,
                reader,
            );
            entries.push(CaptureEntry {
                subprofile: subprofile.name.clone(),
                kind: setting.kind.name(),
                status: capture.status,
                message: capture.message,
            });
            if let Some(kind) = capture.kind {
                setting.kind = kind;
            }
        }
    }
    entries
}

/// Creates a profile from the current state.
///
/// One subprofile per adapter, named like the adapter and bound to it, with
/// one setting per kind of [`adapter_kinds`]. A subprofile without any
/// captured setting is left out. New settings are applied and have no
/// delay. Returns one entry per setting tried.
pub fn new_profile(
    name: impl Into<String>,
    adapters: &[NetworkAdapter],
    reader: &impl StateReader,
) -> (Profile, Vec<CaptureEntry>) {
    let mut profile = Profile::new(name);
    let mut entries = Vec::new();
    let list = Ok(adapters.to_vec());
    for adapter in adapters {
        let mut subprofile = Subprofile::new(adapter.name.clone());
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(adapter));
        for kind in adapter_kinds() {
            let capture = capture_with(&kind, Some(&reference), &list, reader);
            entries.push(CaptureEntry {
                subprofile: subprofile.name.clone(),
                kind: kind.name(),
                status: capture.status,
                message: capture.message,
            });
            if let Some(kind) = capture.kind {
                subprofile.settings.push(Setting::new(kind));
            }
        }
        if !subprofile.settings.is_empty() {
            subprofile.adapter = Some(reference);
            profile.subprofiles.push(subprofile);
        }
    }
    (profile, entries)
}

/// The adapters a new profile takes when the user names none: the
/// connected LAN and WLAN adapters that are not hidden.
pub fn default_adapters(
    adapters: &[NetworkAdapter],
    hidden: &BTreeSet<AdapterId>,
) -> Vec<NetworkAdapter> {
    adapters
        .iter()
        .filter(|adapter| {
            matches!(adapter.kind, AdapterKind::Lan | AdapterKind::Wlan)
                && adapter.status == AdapterStatus::Connected
                && !hidden.contains(&adapter.id)
        })
        .cloned()
        .collect()
}

fn capture_with(
    kind: &SettingKind,
    adapter: Option<&AdapterReference>,
    adapters: &Result<Vec<NetworkAdapter>, String>,
    reader: &impl StateReader,
) -> SettingCapture {
    match *kind {
        SettingKind::Ipv4(_) => on_adapter(adapter, adapters, |found| {
            let state = reader
                .ipv4(found.id)
                .map_err(|error| tr!("common.cannot-read-the-ipv4-configuration", error))?;
            let (setting, dropped) = Ipv4Setting::from_state(&state)?;
            Ok((SettingKind::Ipv4(setting), dropped))
        }),
        SettingKind::Ipv6(_) => on_adapter(adapter, adapters, |found| {
            let state = reader
                .ipv6(found.id)
                .map_err(|error| tr!("common.cannot-read-the-ipv6-configuration", error))?;
            let (setting, dropped) = Ipv6Setting::from_state(&state)?;
            Ok((SettingKind::Ipv6(setting), dropped))
        }),
        SettingKind::DnsSuffix(_) => on_adapter(adapter, adapters, |found| {
            let state = reader
                .dns_suffix(found.id)
                .map_err(|error| tr!("capture.cannot-read-the-dns-suffix", error))?;
            let (setting, dropped) = DnsSuffixSetting::from_state(&state)?;
            Ok((SettingKind::DnsSuffix(setting), dropped))
        }),
        SettingKind::Netbios(_) => on_adapter(adapter, adapters, |found| {
            let mode = reader
                .netbios(found.id)
                .map_err(|error| tr!("capture.cannot-read-netbios-over-tcp", error))?;
            Ok((SettingKind::Netbios(NetbiosSetting::new(mode)), Vec::new()))
        }),
        SettingKind::InterfaceMetric(_) => on_adapter(adapter, adapters, |found| {
            let state = reader
                .interface_metric(found.id)
                .map_err(|error| tr!("capture.cannot-read-the-interface-metric", error))?;
            let (setting, dropped) = InterfaceMetricSetting::from_state(&state)?;
            Ok((SettingKind::InterfaceMetric(setting), dropped))
        }),
        SettingKind::Routes(_) => on_adapter(adapter, adapters, |found| {
            let routes = reader
                .routes(found.id)
                .map_err(|error| tr!("common.cannot-read-the-routes", error))?;
            let (setting, dropped) = RoutesSetting::from_state(&routes)?;
            Ok((SettingKind::Routes(setting), dropped))
        }),
        SettingKind::PrimaryDnsSuffix(_) => on_computer(
            reader.system_dns(),
            tr!("capture.the-dns-settings"),
            |state| {
                let (setting, dropped) = PrimaryDnsSuffixSetting::from_state(state)?;
                Ok((SettingKind::PrimaryDnsSuffix(setting), dropped))
            },
        ),
        SettingKind::DnsSearchList(_) => on_computer(
            reader.system_dns(),
            tr!("capture.the-dns-settings"),
            |state| {
                let (setting, dropped) = DnsSearchListSetting::from_state(state)?;
                Ok((SettingKind::DnsSearchList(setting), dropped))
            },
        ),
        SettingKind::Hosts(_) => {
            on_computer(reader.hosts(), tr!("common.the-hosts-file"), |content| {
                let (setting, dropped) = HostsSetting::from_file(content)
                    .map_err(|error| tr!("capture.the-hosts-file-cannot-be", error))?;
                Ok((SettingKind::Hosts(setting), dropped))
            })
        }
        SettingKind::NetworkDrives(_) => without_adapter(
            tr!("capture.user-session"),
            reader.network_drives(),
            tr!("capture.the-network-drives"),
            |drives| {
                let (setting, dropped) = NetworkDrivesSetting::from_state(drives);
                Ok((SettingKind::NetworkDrives(setting), dropped))
            },
        ),
        SettingKind::DefaultPrinter(_) => without_adapter(
            tr!("capture.user-session"),
            reader.printers(),
            tr!("capture.the-printers"),
            |state| {
                let setting = DefaultPrinterSetting::from_state(state)?;
                Ok((SettingKind::DefaultPrinter(setting), Vec::new()))
            },
        ),
        SettingKind::Proxy(_) => without_adapter(
            tr!("capture.user-session"),
            reader.proxy(),
            tr!("common.the-proxy"),
            |state| Ok((SettingKind::Proxy(state.normalized()), Vec::new())),
        ),
        SettingKind::WinhttpProxy(_) => on_computer(
            reader.winhttp_proxy(),
            tr!("common.the-proxy-of-winhttp"),
            |state| Ok((SettingKind::WinhttpProxy(state.normalized()), Vec::new())),
        ),
        SettingKind::DriverProperties(_) => on_adapter(adapter, adapters, |found| {
            let properties = reader
                .driver_properties(found.id)
                .map_err(|error| tr!("common.cannot-read-the-properties-of", error))?;
            let (setting, dropped) = DriverPropertiesSetting::from_driver(&properties)?;
            Ok((SettingKind::DriverProperties(setting), dropped))
        }),
        SettingKind::MacAddress(_) => on_adapter(adapter, adapters, |found| {
            let state = reader
                .mac_address(found.id)
                .map_err(|error| tr!("common.cannot-read-the-mac-address", error))?;
            let (setting, dropped) = MacAddressSetting::from_state(&state)?;
            Ok((SettingKind::MacAddress(setting), dropped))
        }),
        SettingKind::Bindings(_) => on_adapter(adapter, adapters, |found| {
            let bindings = reader
                .bindings(found.id)
                .map_err(|error| tr!("common.cannot-read-the-bindings", error))?;
            Ok((
                SettingKind::Bindings(BindingsSetting::from_state(&bindings)),
                Vec::new(),
            ))
        }),
        SettingKind::NetworkCategory(_) => on_adapter(adapter, adapters, |found| {
            let networks = reader
                .networks(found.id)
                .map_err(|error| tr!("common.cannot-read-the-network", error))?;
            let (setting, dropped) = NetworkCategorySetting::from_state(&networks)?;
            Ok((SettingKind::NetworkCategory(setting), dropped))
        }),
        SettingKind::WifiConnection(_) => on_adapter(adapter, adapters, |found| {
            let state = reader
                .wifi(found.id)
                .map_err(|error| tr!("common.cannot-read-the-wi-fi", error))?;
            Ok((
                SettingKind::WifiConnection(WifiConnectionSetting::from_state(&state)),
                Vec::new(),
            ))
        }),
        // What the adapter shall do on activation is no state to read, and
        // neither are scripts and programs to run.
        SettingKind::AdapterState(_)
        | SettingKind::ScriptBefore(_)
        | SettingKind::ScriptAfter(_)
        | SettingKind::StopPrograms(_)
        | SettingKind::StartPrograms(_) => SettingCapture::not_supported(kind),
        #[cfg(any(test, feature = "test-kinds"))]
        SettingKind::Test(_) | SettingKind::TestUser(_) => SettingCapture::not_supported(kind),
    }
}

/// Captures a setting of the computer from a state of the computer, named
/// by `what` in failures; messages start with "Computer".
fn on_computer<S>(
    state: Result<S, String>,
    what: &str,
    read: impl FnOnce(&S) -> Result<(SettingKind, Vec<String>), String>,
) -> SettingCapture {
    without_adapter(tr!("capture.computer"), state, what, read)
}

/// Captures a setting that concerns no adapter from a state named by `what`
/// in failures; messages start with `label`, e.g. "User session".
fn without_adapter<S>(
    label: &str,
    state: Result<S, String>,
    what: &str,
    read: impl FnOnce(&S) -> Result<(SettingKind, Vec<String>), String>,
) -> SettingCapture {
    let state = match state {
        Ok(state) => state,
        Err(error) => {
            return SettingCapture::failed(tr!("capture.cannot-read", label, what, error));
        }
    };
    match read(&state) {
        Ok((kind, dropped)) => SettingCapture::captured(kind, label.to_owned(), &dropped),
        Err(error) => SettingCapture::failed(format!("{label}: {error}")),
    }
}

/// Captures a setting of the adapter of its subprofile; messages start with
/// the adapter.
fn on_adapter(
    reference: Option<&AdapterReference>,
    adapters: &Result<Vec<NetworkAdapter>, String>,
    read: impl FnOnce(&NetworkAdapter) -> Result<(SettingKind, Vec<String>), String>,
) -> SettingCapture {
    if reference.is_none() {
        return SettingCapture::failed(tr!("common.the-subprofile-has-no-network"));
    }
    let adapters = match adapters {
        Ok(adapters) => adapters,
        Err(error) => {
            return SettingCapture::failed(tr!("common.cannot-read-the-network-adapters", error));
        }
    };
    let found = match find_usable_adapter(reference, adapters) {
        Ok(found) => found,
        Err(error) => return SettingCapture::failed(error),
    };
    let label = found.label();
    match read(found.adapter) {
        Ok((kind, dropped)) => SettingCapture::captured(kind, label, &dropped),
        Err(error) => SettingCapture::failed(format!("{label}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::net::Ipv4Addr;

    use uuid::Uuid;

    use super::*;
    use crate::interface_metric::FamilyMetric;
    use crate::ipv4::{AddressEntry, Gateway};
    use crate::ipv6::Mode as Ipv6Mode;
    use crate::setting::TestSetting;

    fn adapter(name: &str, kind: AdapterKind, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: AdapterId::from_uuid(Uuid::new_v4()),
            name: name.to_owned(),
            description: String::new(),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn reference(adapter: &NetworkAdapter) -> AdapterReference {
        AdapterReference::Fixed(FixedAdapter::from_adapter(adapter))
    }

    fn static_state(address: [u8; 4]) -> Ipv4State {
        Ipv4State {
            dhcp: false,
            addresses: vec![AddressEntry::new(Ipv4Addr::from(address), 24)],
            ..Ipv4State::default()
        }
    }

    fn dhcp_state() -> Ipv4State {
        Ipv4State {
            dhcp: true,
            ..Ipv4State::default()
        }
    }

    /// Computer in memory.
    struct FakeReader {
        adapters: Result<Vec<NetworkAdapter>, String>,
        states: HashMap<AdapterId, Result<Ipv4State, String>>,
        ipv6_states: HashMap<AdapterId, Result<Ipv6State, String>>,
    }

    impl FakeReader {
        fn new(adapters: Vec<(NetworkAdapter, Result<Ipv4State, String>)>) -> Self {
            Self {
                states: adapters
                    .iter()
                    .map(|(adapter, state)| (adapter.id, state.clone()))
                    .collect(),
                ipv6_states: HashMap::new(),
                adapters: Ok(adapters.into_iter().map(|(adapter, _)| adapter).collect()),
            }
        }
    }

    impl StateReader for FakeReader {
        fn adapters(&self) -> Result<Vec<NetworkAdapter>, String> {
            self.adapters.clone()
        }

        fn ipv4(&self, adapter: AdapterId) -> Result<Ipv4State, String> {
            self.states
                .get(&adapter)
                .cloned()
                .unwrap_or_else(|| Err("no IPv4".to_owned()))
        }

        fn ipv6(&self, adapter: AdapterId) -> Result<Ipv6State, String> {
            self.ipv6_states
                .get(&adapter)
                .cloned()
                .unwrap_or_else(|| Err("no IPv6 binding".to_owned()))
        }

        // The further kinds can be read where IPv4 can.
        fn dns_suffix(&self, adapter: AdapterId) -> Result<DnsSuffixState, String> {
            self.ipv4(adapter).map(|_| DnsSuffixState {
                suffix: "plant.example".to_owned(),
                register_addresses: true,
                use_suffix_when_registering: false,
            })
        }

        fn netbios(&self, adapter: AdapterId) -> Result<NetbiosMode, String> {
            self.ipv4(adapter).map(|_| NetbiosMode::Disabled)
        }

        fn interface_metric(&self, adapter: AdapterId) -> Result<InterfaceMetricState, String> {
            // IPv4 only where IPv6 can be read too.
            self.ipv4(adapter).map(|_| InterfaceMetricState {
                ipv4: self.ipv6(adapter).ok().map(|_| FamilyMetric {
                    automatic: true,
                    metric: 25,
                }),
                ipv6: None,
            })
        }

        fn routes(&self, adapter: AdapterId) -> Result<Vec<Route>, String> {
            self.ipv4(adapter).map(|_| Vec::new())
        }

        fn system_dns(&self) -> Result<SystemDnsState, String> {
            Ok(SystemDnsState {
                primary_suffix: "corp.example".to_owned(),
                search_list: vec!["corp.example".to_owned(), "corp.example".to_owned()],
                domain: None,
            })
        }

        fn hosts(&self) -> Result<Vec<u8>, String> {
            Ok(b"10.0.0.1 foreign
# BEGIN netmorph
192.168.0.10 plc1 # line 1
# END netmorph
"
            .to_vec())
        }

        fn network_drives(&self) -> Result<Vec<MappedDrive>, String> {
            Ok(vec![MappedDrive {
                letter: "S".parse().unwrap(),
                path: r"\\fileserver\service".to_owned(),
                connected: true,
                reconnect: true,
            }])
        }

        fn printers(&self) -> Result<PrinterState, String> {
            Ok(PrinterState {
                printers: vec!["Office".to_owned(), "Label".to_owned()],
                default: Some("Label".to_owned()),
                managed_by_windows: false,
            })
        }

        fn proxy(&self) -> Result<ProxySetting, String> {
            Ok(ProxySetting {
                auto_detect: true,
                ..ProxySetting::server(" proxy.example:8080 ")
            })
        }

        fn winhttp_proxy(&self) -> Result<WinhttpProxySetting, String> {
            Ok(WinhttpProxySetting {
                bypass_local: true,
                ..WinhttpProxySetting::default()
            })
        }

        fn driver_properties(&self, adapter: AdapterId) -> Result<Vec<DriverProperty>, String> {
            self.ipv4(adapter).map(|_| {
                vec![DriverProperty {
                    keyword: "*JumboPacket".to_owned(),
                    name: "Jumbo Packet".to_owned(),
                    value: Some("9014".to_owned()),
                    default: Some("1514".to_owned()),
                    range: crate::driver::ValueRange::Text,
                }]
            })
        }

        fn mac_address(&self, adapter: AdapterId) -> Result<MacAddressState, String> {
            self.ipv4(adapter).map(|_| MacAddressState::default())
        }

        fn bindings(&self, adapter: AdapterId) -> Result<Vec<Binding>, String> {
            self.ipv4(adapter).map(|_| {
                vec![Binding {
                    component: "ms_tcpip6".to_owned(),
                    name: "IPv6".to_owned(),
                    enabled: false,
                }]
            })
        }

        fn networks(&self, adapter: AdapterId) -> Result<Vec<NetworkProfile>, String> {
            self.ipv4(adapter).map(|_| {
                vec![NetworkProfile {
                    name: "Plant".to_owned(),
                    category: crate::network_category::ProfileCategory::Public,
                }]
            })
        }

        fn wifi(&self, adapter: AdapterId) -> Result<WifiState, String> {
            let wlan = self.adapters.as_ref().is_ok_and(|adapters| {
                adapters
                    .iter()
                    .any(|known| known.id == adapter && known.kind == AdapterKind::Wlan)
            });
            if !wlan {
                return Err("the adapter is not a Wi-Fi adapter".to_owned());
            }
            Ok(WifiState {
                profiles: vec!["Plant".to_owned()],
                connection: Some(crate::wifi_connection::WifiConnection {
                    profile: "Plant".to_owned(),
                    bssid: None,
                }),
            })
        }
    }

    fn automatic_ipv6() -> Ipv6State {
        Ipv6State {
            dhcp: true,
            router_discovery: true,
            ..Ipv6State::default()
        }
    }

    fn ipv4_kind() -> SettingKind {
        SettingKind::Ipv4(Ipv4Setting::default())
    }

    fn static_kind(address: [u8; 4]) -> SettingKind {
        SettingKind::Ipv4(Ipv4Setting::from_state(&static_state(address)).unwrap().0)
    }

    #[test]
    fn setting_of_the_adapter_is_captured() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Disconnected);
        let reader = FakeReader::new(vec![(lan.clone(), Ok(static_state([10, 0, 0, 5])))]);
        let capture = capture_setting(&ipv4_kind(), Some(&reference(&lan)), &reader);
        assert_eq!(
            capture,
            SettingCapture {
                status: CaptureStatus::Captured,
                kind: Some(static_kind([10, 0, 0, 5])),
                message: Some("Ethernet".to_owned()),
            }
        );
    }

    #[test]
    fn ipv6_of_the_adapter_is_captured() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let mut reader = FakeReader::new(vec![(lan.clone(), Ok(dhcp_state()))]);
        let kind = SettingKind::Ipv6(Ipv6Setting::default());
        let capture = capture_setting(&kind, Some(&reference(&lan)), &reader);
        assert_eq!(capture.status, CaptureStatus::Failed);
        assert_eq!(
            capture.message.as_deref(),
            Some("Ethernet: cannot read the IPv6 configuration: no IPv6 binding")
        );
        reader.ipv6_states.insert(
            lan.id,
            Ok(Ipv6State {
                dns_servers: vec!["fd00::53".parse().unwrap()],
                ..automatic_ipv6()
            }),
        );
        let capture = capture_setting(&kind, Some(&reference(&lan)), &reader);
        assert_eq!(capture.status, CaptureStatus::Captured);
        let Some(SettingKind::Ipv6(setting)) = capture.kind else {
            panic!("not an IPv6 setting: {capture:?}");
        };
        assert_eq!(setting.address_mode, Ipv6Mode::Automatic);
        assert_eq!(setting.dns_mode, Ipv6Mode::Static);
    }

    #[test]
    fn left_out_parts_are_a_warning() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let state = Ipv4State {
            gateways: vec![Gateway::new(Ipv4Addr::new(10, 0, 0, 1))],
            ..dhcp_state()
        };
        let reader = FakeReader::new(vec![(lan.clone(), Ok(state))]);
        let capture = capture_setting(&ipv4_kind(), Some(&reference(&lan)), &reader);
        assert_eq!(capture.status, CaptureStatus::Warning);
        assert_eq!(capture.kind, Some(ipv4_kind()));
        assert_eq!(
            capture.message.as_deref(),
            Some("Ethernet: static entries next to DHCP left out: gateway 10.0.0.1")
        );
    }

    #[test]
    fn missing_adapter_or_unreadable_state_fails() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let off = adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Disabled);
        let mut reader = FakeReader::new(vec![
            (lan.clone(), Err("no IPv4 binding".to_owned())),
            (off.clone(), Ok(dhcp_state())),
        ]);
        let message = |reader: &FakeReader, adapter: Option<&AdapterReference>| {
            let capture = capture_setting(&ipv4_kind(), adapter, reader);
            assert_eq!(capture.status, CaptureStatus::Failed);
            assert_eq!(capture.kind, None);
            capture.message.unwrap()
        };
        assert_eq!(
            message(&reader, None),
            "the subprofile has no network adapter"
        );
        assert_eq!(
            message(&reader, Some(&reference(&lan))),
            "Ethernet: cannot read the IPv4 configuration: no IPv4 binding"
        );
        assert_eq!(
            message(&reader, Some(&reference(&off))),
            "Ethernet 2: the adapter is disabled"
        );
        reader.states.insert(lan.id, Ok(Ipv4State::default()));
        assert_eq!(
            message(&reader, Some(&reference(&lan))),
            "Ethernet: DHCP is off, but the adapter has no static address"
        );
        reader.adapters = Err("access denied".to_owned());
        assert_eq!(
            message(&reader, Some(&reference(&lan))),
            "cannot read the network adapters: access denied"
        );
    }

    #[test]
    fn kinds_without_reader_are_not_supported() {
        let reader = FakeReader::new(Vec::new());
        let capture = capture_setting(&SettingKind::Test(TestSetting::new(1)), None, &reader);
        assert_eq!(capture.status, CaptureStatus::NotSupported);
        assert_eq!(
            capture.message.as_deref(),
            Some("settings of kind 'test' cannot be captured")
        );
    }

    #[test]
    fn profile_settings_are_replaced_and_keep_flag_and_delay() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let wlan = adapter("WLAN", AdapterKind::Wlan, AdapterStatus::Connected);
        let reader = FakeReader::new(vec![
            (lan.clone(), Ok(static_state([10, 0, 0, 5]))),
            (wlan.clone(), Err("no IPv4 binding".to_owned())),
        ]);
        let mut profile = Profile::new("Machine");
        let mut first = Subprofile::new("LAN");
        first.adapter = Some(reference(&lan));
        first.settings = vec![
            Setting {
                apply: false,
                delay_seconds: 5,
                ..Setting::new(ipv4_kind())
            },
            Setting::new(SettingKind::Test(TestSetting::new(7))),
        ];
        let mut second = Subprofile::new("WLAN");
        second.apply = false;
        second.adapter = Some(reference(&wlan));
        second.settings = vec![Setting::new(static_kind([192, 168, 0, 5]))];
        profile.subprofiles = vec![first, second];
        let before = profile.clone();

        let entries = capture_profile(&mut profile, &reader);

        let statuses: Vec<(&str, &str, CaptureStatus)> = entries
            .iter()
            .map(|entry| (entry.subprofile.as_str(), entry.kind, entry.status))
            .collect();
        assert_eq!(
            statuses,
            [
                ("LAN", "ipv4", CaptureStatus::Captured),
                ("LAN", "test", CaptureStatus::NotSupported),
                ("WLAN", "ipv4", CaptureStatus::Failed),
            ]
        );
        let lan_settings = &profile.subprofiles[0].settings;
        assert_eq!(
            lan_settings[0],
            Setting {
                apply: false,
                delay_seconds: 5,
                ..Setting::new(static_kind([10, 0, 0, 5]))
            }
        );
        assert_eq!(lan_settings[1], before.subprofiles[0].settings[1]);
        assert_eq!(profile.subprofiles[1], before.subprofiles[1]);
    }

    #[test]
    fn new_profile_has_one_subprofile_per_adapter_with_a_setting() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let wlan = adapter("WLAN", AdapterKind::Wlan, AdapterStatus::Connected);
        let usb = adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Connected);
        let mut reader = FakeReader::new(vec![
            (lan.clone(), Ok(static_state([10, 0, 0, 5]))),
            (wlan.clone(), Ok(dhcp_state())),
            (usb.clone(), Err("no IPv4 binding".to_owned())),
        ]);
        reader.ipv6_states.insert(lan.id, Ok(automatic_ipv6()));
        let (profile, entries) = new_profile(
            "Machine",
            &[lan.clone(), usb.clone(), wlan.clone()],
            &reader,
        );

        assert_eq!(profile.name, "Machine");
        let names: Vec<&str> = profile
            .subprofiles
            .iter()
            .map(|subprofile| subprofile.name.as_str())
            .collect();
        assert_eq!(names, ["Ethernet", "WLAN"]);
        let first = &profile.subprofiles[0];
        assert_eq!(first.adapter, Some(reference(&lan)));
        assert!(first.apply);
        assert_eq!(
            first.settings[..2],
            [
                Setting::new(static_kind([10, 0, 0, 5])),
                Setting::new(SettingKind::Ipv6(Ipv6Setting::default()))
            ]
        );
        let kinds: Vec<&str> = first
            .settings
            .iter()
            .map(|setting| setting.kind.name())
            .collect();
        assert_eq!(
            kinds,
            [
                "ipv4",
                "ipv6",
                "dns-suffix",
                "netbios",
                "interface-metric",
                "routes"
            ]
        );
        assert_eq!(
            profile.subprofiles[1].settings[0],
            Setting::new(ipv4_kind())
        );
        assert_eq!(profile.subprofiles[1].settings.len(), 4);
        let statuses: Vec<(&str, &str, CaptureStatus)> = entries
            .iter()
            .filter(|entry| entry.kind.starts_with("ipv"))
            .map(|entry| (entry.subprofile.as_str(), entry.kind, entry.status))
            .collect();
        assert_eq!(
            statuses,
            [
                ("Ethernet", "ipv4", CaptureStatus::Captured),
                ("Ethernet", "ipv6", CaptureStatus::Captured),
                ("Ethernet 2", "ipv4", CaptureStatus::Failed),
                ("Ethernet 2", "ipv6", CaptureStatus::Failed),
                ("WLAN", "ipv4", CaptureStatus::Captured),
                ("WLAN", "ipv6", CaptureStatus::Failed),
            ]
        );
        assert_eq!(entries.len(), 18);
        assert_eq!(
            entries[16].message.as_deref(),
            Some("WLAN: the adapter has no IPv4 or IPv6 interface")
        );
        assert_eq!(
            entries[6].message.as_deref(),
            Some("Ethernet 2: cannot read the IPv4 configuration: no IPv4 binding")
        );
        assert_eq!(
            entries[13].message.as_deref(),
            Some("WLAN: cannot read the IPv6 configuration: no IPv6 binding")
        );
        assert!(
            crate::profile::ProfileDocument {
                groups: Vec::new(),
                profiles: vec![profile],
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn settings_of_the_computer_need_no_adapter() {
        let reader = FakeReader::new(Vec::new());
        let capture = capture_setting(
            &SettingKind::PrimaryDnsSuffix(PrimaryDnsSuffixSetting::default()),
            None,
            &reader,
        );
        assert_eq!(
            capture,
            SettingCapture {
                status: CaptureStatus::Captured,
                kind: Some(SettingKind::PrimaryDnsSuffix(PrimaryDnsSuffixSetting {
                    suffix: "corp.example".to_owned()
                })),
                message: Some("Computer".to_owned()),
            }
        );
        let capture = capture_setting(
            &SettingKind::DnsSearchList(DnsSearchListSetting::default()),
            None,
            &reader,
        );
        assert_eq!(capture.status, CaptureStatus::Warning);
        assert_eq!(
            capture.message.as_deref(),
            Some("Computer: corp.example listed twice in the search list, second left out")
        );
        let capture = capture_setting(&SettingKind::Hosts(HostsSetting::default()), None, &reader);
        assert_eq!(capture.status, CaptureStatus::Captured);
        assert_eq!(
            capture.kind,
            Some(SettingKind::Hosts(HostsSetting {
                entries: vec![crate::hosts::HostsEntry {
                    comment: "line 1".to_owned(),
                    ..crate::hosts::HostsEntry::new(
                        Ipv4Addr::new(192, 168, 0, 10).into(),
                        &["plc1"]
                    )
                }],
            }))
        );
        let capture = capture_setting(
            &SettingKind::NetworkDrives(NetworkDrivesSetting::default()),
            None,
            &reader,
        );
        assert_eq!(capture.message.as_deref(), Some("User session"));
        assert_eq!(
            capture.kind,
            Some(SettingKind::NetworkDrives(NetworkDrivesSetting {
                drives: vec![crate::network_drives::NetworkDrive {
                    reconnect: true,
                    ..crate::network_drives::NetworkDrive::new(
                        "S".parse().unwrap(),
                        r"\\fileserver\service"
                    )
                }],
            }))
        );
        let capture = capture_setting(
            &SettingKind::DefaultPrinter(DefaultPrinterSetting::default()),
            None,
            &reader,
        );
        assert_eq!(capture.message.as_deref(), Some("User session"));
        assert_eq!(
            capture.kind,
            Some(SettingKind::DefaultPrinter(DefaultPrinterSetting::printer(
                "Label"
            )))
        );
        let capture = capture_setting(&SettingKind::Proxy(ProxySetting::default()), None, &reader);
        assert_eq!(capture.message.as_deref(), Some("User session"));
        assert_eq!(
            capture.kind,
            Some(SettingKind::Proxy(ProxySetting {
                auto_detect: true,
                ..ProxySetting::server("proxy.example:8080")
            }))
        );
        let capture = capture_setting(
            &SettingKind::WinhttpProxy(WinhttpProxySetting::server("old:80")),
            None,
            &reader,
        );
        assert_eq!(capture.message.as_deref(), Some("Computer"));
        assert_eq!(
            capture.kind,
            Some(SettingKind::WinhttpProxy(WinhttpProxySetting::default()))
        );
    }

    #[test]
    fn further_settings_of_the_adapter_are_captured() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let reader = FakeReader::new(vec![(lan.clone(), Ok(dhcp_state()))]);
        let capture = capture_setting(
            &SettingKind::Netbios(NetbiosSetting::default()),
            Some(&reference(&lan)),
            &reader,
        );
        assert_eq!(
            capture.kind,
            Some(SettingKind::Netbios(NetbiosSetting::new(
                NetbiosMode::Disabled
            )))
        );
        let capture = capture_setting(
            &SettingKind::InterfaceMetric(InterfaceMetricSetting::default()),
            Some(&reference(&lan)),
            &reader,
        );
        assert_eq!(capture.status, CaptureStatus::Failed);
        assert_eq!(
            capture.message.as_deref(),
            Some("Ethernet: the adapter has no IPv4 or IPv6 interface")
        );
    }

    #[test]
    fn the_wifi_connection_of_a_wifi_adapter_is_captured() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let wlan = adapter("WLAN", AdapterKind::Wlan, AdapterStatus::Connected);
        let reader = FakeReader::new(vec![
            (lan.clone(), Ok(dhcp_state())),
            (wlan.clone(), Ok(dhcp_state())),
        ]);
        let kind = SettingKind::WifiConnection(WifiConnectionSetting::default());
        let capture = capture_setting(&kind, Some(&reference(&wlan)), &reader);
        assert_eq!(capture.status, CaptureStatus::Captured);
        assert_eq!(capture.message.as_deref(), Some("WLAN"));
        assert_eq!(
            capture.kind,
            Some(SettingKind::WifiConnection(WifiConnectionSetting::connect(
                "Plant"
            )))
        );
        let capture = capture_setting(&kind, Some(&reference(&lan)), &reader);
        assert_eq!(capture.status, CaptureStatus::Failed);
        assert_eq!(
            capture.message.as_deref(),
            Some("Ethernet: cannot read the Wi-Fi: the adapter is not a Wi-Fi adapter")
        );
        // A new profile does not force the network of the place it was made.
        assert!(!adapter_kinds().contains(&kind) && !driver_kinds().contains(&kind));
    }

    #[test]
    fn driver_and_network_of_the_adapter_are_captured() {
        let lan = adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected);
        let reader = FakeReader::new(vec![(lan.clone(), Ok(dhcp_state()))]);
        let kinds: Vec<Option<SettingKind>> = driver_kinds()
            .iter()
            .map(|kind| capture_setting(kind, Some(&reference(&lan)), &reader).kind)
            .collect();
        let Some(SettingKind::DriverProperties(driver)) = &kinds[0] else {
            panic!("{kinds:?}");
        };
        assert_eq!(driver.properties[0].label(), "Jumbo Packet 9014");
        assert_eq!(
            kinds[1],
            Some(SettingKind::MacAddress(MacAddressSetting::default()))
        );
        let Some(SettingKind::Bindings(bindings)) = &kinds[2] else {
            panic!("{kinds:?}");
        };
        assert_eq!(bindings.bindings[0].label(), "IPv6 off");
        assert_eq!(
            kinds[3],
            Some(SettingKind::NetworkCategory(NetworkCategorySetting::new(
                crate::network_category::NetworkCategory::Public
            )))
        );
        assert!(
            adapter_kinds()
                .iter()
                .all(|kind| !driver_kinds().contains(kind))
        );
    }

    #[test]
    fn default_adapters_are_connected_lan_and_wlan_not_hidden() {
        let adapters = vec![
            adapter("Ethernet", AdapterKind::Lan, AdapterStatus::Connected),
            adapter("Ethernet 2", AdapterKind::Lan, AdapterStatus::Disconnected),
            adapter("Hidden", AdapterKind::Lan, AdapterStatus::Connected),
            adapter("vEthernet", AdapterKind::Virtual, AdapterStatus::Connected),
            adapter("VPN", AdapterKind::Vpn, AdapterStatus::Connected),
            adapter("WLAN", AdapterKind::Wlan, AdapterStatus::Connected),
        ];
        let hidden = BTreeSet::from([adapters[2].id]);
        let names: Vec<String> = default_adapters(&adapters, &hidden)
            .into_iter()
            .map(|adapter| adapter.name)
            .collect();
        assert_eq!(names, ["Ethernet", "WLAN"]);
    }
}
