// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Fields of the further TCP/IP settings of a tab under "Further settings":
//! DNS suffix, NetBIOS, interface metric, routes, primary DNS suffix, DNS
//! search list, hosts file and proxy of WinHTTP, and of the network drives,
//! the default printer and the proxy of the user session; the scripts and
//! programs are in [`RunForm`]. Design:
//! `docs/network.md#setting-types`,
//! `docs/network.md#setting-hosts`, `docs/workplace.md#setting-network-drives`,
//! `docs/workplace.md#setting-default-printer`, `docs/workplace.md#setting-proxy`.

use std::fmt;
use std::net::IpAddr;

use netmorph_core::default_printer::DefaultPrinterSetting;
use netmorph_core::dns::{
    DnsSearchListSetting, DnsSuffixSetting, PrimaryDnsSuffixSetting, split_list,
};
use netmorph_core::hosts::{HostsEntry, HostsSetting};
use netmorph_core::interface_metric::InterfaceMetricSetting;
use netmorph_core::netbios::{NetbiosMode, NetbiosSetting};
use netmorph_core::network_drives::{DriveLetter, NetworkDrive, NetworkDrivesSetting};
use netmorph_core::profile::Subprofile;
use netmorph_core::programs::{StartProgramsSetting, StopProgramsSetting};
use netmorph_core::proxy::{ProxySetting, WinhttpProxySetting, join_server, split_server};
use netmorph_core::routes::{IpNetwork, Route, RoutesSetting};
use netmorph_core::script::ScriptSetting;
use netmorph_core::setting::{SettingIssue, SettingKind};
use netmorph_i18n::tr;

use crate::ip_form::RowKey;
use crate::run_form::{RunField, RunForm, RunSetting};

/// Most routes of a tab.
pub const MAX_ROUTES: usize = 64;

/// Most entries of the hosts file in a tab.
pub const MAX_HOSTS_ENTRIES: usize = 256;

/// Most network drives in a tab: one per letter.
pub const MAX_DRIVES: usize = 26;

/// One of the further TCP/IP settings, the network drives, the default
/// printer, a proxy, a script or programs to stop or start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TcpipSetting {
    /// `dns-suffix`: suffix and DNS registration of the adapter.
    DnsSuffix,
    /// `netbios`: NetBIOS over TCP/IP.
    Netbios,
    /// `interface-metric`.
    InterfaceMetric,
    /// `routes`.
    Routes,
    /// `primary-dns-suffix`, for the computer.
    PrimaryDnsSuffix,
    /// `dns-search-list`, for the computer.
    DnsSearchList,
    /// `hosts`: entries of the hosts file, for the computer.
    Hosts,
    /// `network-drives`: network drives, for the session of the user.
    NetworkDrives,
    /// `default-printer`: default printer, for the session of the user.
    DefaultPrinter,
    /// `proxy`: proxy of Windows, for the session of the user.
    Proxy,
    /// `winhttp-proxy`: proxy of WinHTTP, for the computer.
    WinhttpProxy,
    /// `script-before`: script before the changes, in the session of the
    /// user.
    ScriptBefore,
    /// `stop-programs`: programs to stop, in the session of the user.
    StopPrograms,
    /// `start-programs`: programs to start, in the session of the user.
    StartPrograms,
    /// `script-after`: script after the changes, in the session of the
    /// user.
    ScriptAfter,
}

impl TcpipSetting {
    /// All, in the order of their rows.
    pub const ALL: [Self; 15] = [
        Self::Routes,
        Self::InterfaceMetric,
        Self::DnsSuffix,
        Self::Netbios,
        Self::PrimaryDnsSuffix,
        Self::DnsSearchList,
        Self::Hosts,
        Self::NetworkDrives,
        Self::DefaultPrinter,
        Self::Proxy,
        Self::WinhttpProxy,
        Self::ScriptBefore,
        Self::StopPrograms,
        Self::StartPrograms,
        Self::ScriptAfter,
    ];

    /// Name of the row.
    pub fn label(self) -> &'static str {
        match self {
            Self::DnsSuffix => tr!("common.dns-suffix"),
            Self::Netbios => tr!("common.netbios-over-tcp-ip"),
            Self::InterfaceMetric => tr!("common.interface-metric"),
            Self::Routes => tr!("common.routes"),
            Self::PrimaryDnsSuffix => tr!("common.primary-dns-suffix"),
            Self::DnsSearchList => tr!("common.dns-search-list"),
            Self::Hosts => tr!("common.hosts-file"),
            Self::NetworkDrives => tr!("common.network-drives"),
            Self::DefaultPrinter => tr!("common.default-printer"),
            Self::Proxy => tr!("common.proxy"),
            Self::WinhttpProxy => tr!("common.winhttp-proxy"),
            Self::ScriptBefore => tr!("common.script-before"),
            Self::StopPrograms => tr!("common.stop-programs"),
            Self::StartPrograms => tr!("common.start-programs"),
            Self::ScriptAfter => tr!("common.script-after"),
        }
    }

    /// Name of its setting kind in the profile file, e.g. for "Copy
    /// setting".
    pub fn kind_name(self) -> &'static str {
        self.default_kind().name()
    }

    /// Whether the setting is for the whole computer, not for the adapter.
    pub fn is_computer_wide(self) -> bool {
        matches!(
            self,
            Self::PrimaryDnsSuffix | Self::DnsSearchList | Self::Hosts | Self::WinhttpProxy
        )
    }

    /// Whether the setting is for the session of the user who activates,
    /// not for the adapter or the computer.
    pub fn is_user_session(self) -> bool {
        matches!(
            self,
            Self::NetworkDrives | Self::DefaultPrinter | Self::Proxy
        ) || self.run_setting().is_some()
    }

    /// The setting as one that runs something, if it is one.
    pub fn run_setting(self) -> Option<RunSetting> {
        Some(match self {
            Self::ScriptBefore => RunSetting::ScriptBefore,
            Self::StopPrograms => RunSetting::StopPrograms,
            Self::StartPrograms => RunSetting::StartPrograms,
            Self::ScriptAfter => RunSetting::ScriptAfter,
            _ => return None,
        })
    }

    /// Mark behind the name of the row for settings that are not for the
    /// adapter of the tab.
    pub fn mark(self) -> Option<&'static str> {
        if self.is_computer_wide() {
            Some(tr!("tcpip-form.computer"))
        } else if self.is_user_session() {
            Some(tr!("tcpip-form.user"))
        } else {
            None
        }
    }

    /// Whether the setting is edited in the side panel; the others are
    /// edited in their row.
    pub fn has_panel(self) -> bool {
        matches!(
            self,
            Self::DnsSuffix
                | Self::Routes
                | Self::Hosts
                | Self::NetworkDrives
                | Self::Proxy
                | Self::WinhttpProxy
        ) || self.run_setting().is_some()
    }

    fn index(self) -> usize {
        match self {
            Self::DnsSuffix => 0,
            Self::Netbios => 1,
            Self::InterfaceMetric => 2,
            Self::Routes => 3,
            Self::PrimaryDnsSuffix => 4,
            Self::DnsSearchList => 5,
            Self::Hosts => 6,
            Self::NetworkDrives => 7,
            Self::DefaultPrinter => 8,
            Self::Proxy => 9,
            Self::WinhttpProxy => 10,
            Self::ScriptBefore => 11,
            Self::StopPrograms => 12,
            Self::StartPrograms => 13,
            Self::ScriptAfter => 14,
        }
    }

    /// The setting of a kind, if it is one of these.
    pub(crate) fn of(kind: &SettingKind) -> Option<Self> {
        Some(match kind {
            SettingKind::DnsSuffix(_) => Self::DnsSuffix,
            SettingKind::Netbios(_) => Self::Netbios,
            SettingKind::InterfaceMetric(_) => Self::InterfaceMetric,
            SettingKind::Routes(_) => Self::Routes,
            SettingKind::PrimaryDnsSuffix(_) => Self::PrimaryDnsSuffix,
            SettingKind::DnsSearchList(_) => Self::DnsSearchList,
            SettingKind::Hosts(_) => Self::Hosts,
            SettingKind::NetworkDrives(_) => Self::NetworkDrives,
            SettingKind::DefaultPrinter(_) => Self::DefaultPrinter,
            SettingKind::Proxy(_) => Self::Proxy,
            SettingKind::WinhttpProxy(_) => Self::WinhttpProxy,
            SettingKind::ScriptBefore(_) => Self::ScriptBefore,
            SettingKind::StopPrograms(_) => Self::StopPrograms,
            SettingKind::StartPrograms(_) => Self::StartPrograms,
            SettingKind::ScriptAfter(_) => Self::ScriptAfter,
            _ => return None,
        })
    }

    /// The kind with its default content.
    fn default_kind(self) -> SettingKind {
        match self {
            Self::DnsSuffix => SettingKind::DnsSuffix(DnsSuffixSetting::default()),
            Self::Netbios => SettingKind::Netbios(NetbiosSetting::default()),
            Self::InterfaceMetric => {
                SettingKind::InterfaceMetric(InterfaceMetricSetting::default())
            }
            Self::Routes => SettingKind::Routes(RoutesSetting::default()),
            Self::PrimaryDnsSuffix => {
                SettingKind::PrimaryDnsSuffix(PrimaryDnsSuffixSetting::default())
            }
            Self::DnsSearchList => SettingKind::DnsSearchList(DnsSearchListSetting::default()),
            Self::Hosts => SettingKind::Hosts(HostsSetting::default()),
            Self::NetworkDrives => SettingKind::NetworkDrives(NetworkDrivesSetting::default()),
            Self::DefaultPrinter => SettingKind::DefaultPrinter(DefaultPrinterSetting::default()),
            Self::Proxy => SettingKind::Proxy(ProxySetting::default()),
            Self::WinhttpProxy => SettingKind::WinhttpProxy(WinhttpProxySetting::default()),
            Self::ScriptBefore => SettingKind::ScriptBefore(ScriptSetting::default()),
            Self::StopPrograms => SettingKind::StopPrograms(StopProgramsSetting::default()),
            Self::StartPrograms => SettingKind::StartPrograms(StartProgramsSetting::default()),
            Self::ScriptAfter => SettingKind::ScriptAfter(ScriptSetting::default()),
        }
    }
}

impl fmt::Display for TcpipSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A text field of the further TCP/IP settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TcpipField {
    /// The suffix of the adapter.
    DnsSuffix,
    /// The interface metric, empty for automatic.
    InterfaceMetric,
    /// The primary DNS suffix.
    PrimaryDnsSuffix,
    /// The suffixes of the search list.
    DnsSearchList,
    /// Destination of a route, e.g. `10.10.0.0/16`.
    RouteDestination(RowKey),
    /// Next router of a route, empty for on-link.
    RouteGateway(RowKey),
    /// Metric of a route, empty for automatic.
    RouteMetric(RowKey),
    /// Address of an entry of the hosts file.
    HostsAddress(RowKey),
    /// Names of an entry of the hosts file, separated by spaces or commas.
    HostsNames(RowKey),
    /// Comment of an entry of the hosts file.
    HostsComment(RowKey),
    /// Letter of a network drive.
    DriveLetter(RowKey),
    /// Shared folder of a network drive.
    DrivePath(RowKey),
    /// User name of a network drive, empty for the user of the session.
    DriveUser(RowKey),
    /// Address of the setup script of the proxy, empty for none.
    ProxyScript,
    /// Proxy server of the user, empty for none.
    ProxyAddress,
    /// Port of the proxy server of the user.
    ProxyPort,
    /// Exceptions of the proxy server of the user.
    ProxyExceptions,
    /// Proxy server of WinHTTP, empty for none.
    WinhttpAddress,
    /// Port of the proxy server of WinHTTP.
    WinhttpPort,
    /// Exceptions of the proxy server of WinHTTP.
    WinhttpExceptions,
    /// A field of the scripts and programs.
    Run(RunField),
}

/// A proxy server as typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ServerFields {
    address: String,
    port: String,
    exceptions: String,
    bypass_local: bool,
}

impl ServerFields {
    fn of(server: &str, exceptions: &[String], bypass_local: bool) -> Self {
        let (address, port) = split_server(server);
        Self {
            address,
            port,
            exceptions: exceptions.join("; "),
            bypass_local,
        }
    }

    fn port_error(&self) -> Option<String> {
        let port = self.port.trim();
        (!port.is_empty() && !port.parse::<u16>().is_ok_and(|port| port != 0))
            .then(|| tr!("tcpip-form.enter-a-port-from-1").to_owned())
    }

    fn server(&self) -> String {
        join_server(&self.address, &self.port)
    }

    fn exceptions(&self) -> Vec<String> {
        split_list(&self.exceptions)
    }
}

/// A route as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRow {
    /// Key of the row, stays while the row exists.
    pub key: RowKey,
    /// Destination as typed.
    pub destination: String,
    /// Gateway as typed.
    pub gateway: String,
    /// Metric as typed.
    pub metric: String,
    /// Whether the route stays after a restart of the computer.
    pub persistent: bool,
}

/// An entry of the hosts file as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostsRow {
    /// Key of the row, stays while the row exists.
    pub key: RowKey,
    /// Address as typed.
    pub address: String,
    /// Names as typed.
    pub names: String,
    /// Comment as typed.
    pub comment: String,
}

/// A network drive as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveRow {
    /// Key of the row, stays while the row exists.
    pub key: RowKey,
    /// Letter as typed.
    pub letter: String,
    /// Shared folder as typed.
    pub path: String,
    /// User name as typed.
    pub user_name: String,
    /// Whether Windows connects the drive again at every sign-in.
    pub reconnect: bool,
}

/// Why a field or setting cannot be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcpipError {
    /// The setting.
    pub setting: TcpipSetting,
    /// What is wrong, with the name of the field if it is one, e.g.
    /// `Route 2, destination: Not a network`.
    pub message: String,
}

/// The further TCP/IP settings of a tab as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct TcpipForm {
    apply: [bool; 15],
    dns_suffix: String,
    register_addresses: bool,
    use_suffix_when_registering: bool,
    netbios: NetbiosMode,
    interface_metric: String,
    routes: Vec<RouteRow>,
    next_key: RowKey,
    primary_dns_suffix: String,
    dns_search_list: String,
    hosts: Vec<HostsRow>,
    drives: Vec<DriveRow>,
    default_printer: String,
    proxy_auto_detect: bool,
    proxy_script: String,
    proxy: ServerFields,
    winhttp: ServerFields,
    run: RunForm,
}

impl Default for TcpipForm {
    fn default() -> Self {
        let suffix = DnsSuffixSetting::default();
        Self {
            apply: [false; 15],
            dns_suffix: String::new(),
            register_addresses: suffix.register_addresses,
            use_suffix_when_registering: suffix.use_suffix_when_registering,
            netbios: NetbiosMode::default(),
            interface_metric: String::new(),
            routes: Vec::new(),
            next_key: 1,
            primary_dns_suffix: String::new(),
            dns_search_list: String::new(),
            hosts: Vec::new(),
            drives: Vec::new(),
            default_printer: String::new(),
            proxy_auto_detect: false,
            proxy_script: String::new(),
            proxy: ServerFields::default(),
            winhttp: ServerFields::default(),
            run: RunForm::default(),
        }
    }
}

impl TcpipForm {
    /// The fields of the first setting of each kind of the subprofile.
    pub fn from_subprofile(subprofile: &Subprofile) -> Self {
        let mut form = Self::default();
        let mut seen = [false; 15];
        for setting in &subprofile.settings {
            if let Some(which) = TcpipSetting::of(&setting.kind)
                && !seen[which.index()]
            {
                seen[which.index()] = true;
                form.set_content(&setting.kind);
                form.apply[which.index()] = setting.apply;
                form.set_delay_seconds(which, setting.delay_seconds);
            }
        }
        form
    }

    /// Replaces the content of the setting of this kind, keeping its switch.
    /// False for another kind.
    pub fn set_content(&mut self, kind: &SettingKind) -> bool {
        match kind {
            SettingKind::DnsSuffix(setting) => {
                self.dns_suffix.clone_from(&setting.suffix);
                self.register_addresses = setting.register_addresses;
                self.use_suffix_when_registering = setting.use_suffix_when_registering;
            }
            SettingKind::Netbios(setting) => self.netbios = setting.mode,
            SettingKind::InterfaceMetric(setting) => {
                self.interface_metric = setting
                    .metric
                    .map(|metric| metric.to_string())
                    .unwrap_or_default();
            }
            SettingKind::Routes(setting) => {
                self.routes.clear();
                for route in &setting.routes {
                    let key = self.take_key();
                    self.routes.push(RouteRow {
                        key,
                        destination: route.destination.to_string(),
                        gateway: route
                            .gateway
                            .map(|gateway| gateway.to_string())
                            .unwrap_or_default(),
                        metric: route
                            .metric
                            .map(|metric| metric.to_string())
                            .unwrap_or_default(),
                        persistent: route.persistent,
                    });
                }
            }
            SettingKind::PrimaryDnsSuffix(setting) => {
                self.primary_dns_suffix.clone_from(&setting.suffix);
            }
            SettingKind::DnsSearchList(setting) => self.dns_search_list = setting.to_string(),
            SettingKind::Hosts(setting) => {
                self.hosts.clear();
                for entry in &setting.entries {
                    let key = self.take_key();
                    self.hosts.push(HostsRow {
                        key,
                        address: entry.address.to_string(),
                        names: entry.names.join(" "),
                        comment: entry.comment.clone(),
                    });
                }
            }
            SettingKind::NetworkDrives(setting) => {
                self.drives.clear();
                for drive in &setting.drives {
                    let key = self.take_key();
                    self.drives.push(DriveRow {
                        key,
                        letter: drive.letter.as_char().to_string(),
                        path: drive.path.clone(),
                        user_name: drive.user_name.clone(),
                        reconnect: drive.reconnect,
                    });
                }
            }
            SettingKind::DefaultPrinter(setting) => {
                self.default_printer = setting.printer.trim().to_owned();
            }
            SettingKind::Proxy(setting) => {
                self.proxy_auto_detect = setting.auto_detect;
                self.proxy_script = setting.script.trim().to_owned();
                self.proxy =
                    ServerFields::of(&setting.server, &setting.exceptions, setting.bypass_local);
            }
            SettingKind::WinhttpProxy(setting) => {
                self.winhttp =
                    ServerFields::of(&setting.server, &setting.exceptions, setting.bypass_local);
            }
            _ => return self.run.set_content(kind),
        }
        true
    }

    /// The scripts and programs.
    pub fn run(&self) -> &RunForm {
        &self.run
    }

    /// The scripts and programs, to change them.
    pub fn run_mut(&mut self) -> &mut RunForm {
        &mut self.run
    }

    /// The delay the editor sets for the setting in seconds; None for the
    /// settings whose delay it leaves as saved.
    pub fn delay_seconds(&self, setting: TcpipSetting) -> Option<i32> {
        setting.run_setting().map(|run| self.run.delay_seconds(run))
    }

    /// Sets the delay of a setting the editor sets it for.
    pub fn set_delay_seconds(&mut self, setting: TcpipSetting, seconds: i32) {
        if let Some(run) = setting.run_setting() {
            self.run.set_delay_seconds(run, seconds);
        }
    }

    fn take_key(&mut self) -> RowKey {
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    // --- switches -----------------------------------------------------

    /// Whether the setting is applied.
    pub fn applies(&self, setting: TcpipSetting) -> bool {
        self.apply[setting.index()]
    }

    /// Switches the setting on or off; the content is kept.
    pub fn set_apply(&mut self, setting: TcpipSetting, apply: bool) {
        self.apply[setting.index()] = apply;
    }

    /// How many of the settings are applied.
    pub fn applied_count(&self) -> usize {
        self.apply.iter().filter(|apply| **apply).count()
    }

    // --- content ------------------------------------------------------

    /// The NetBIOS mode.
    pub fn netbios(&self) -> NetbiosMode {
        self.netbios
    }

    /// Chooses the NetBIOS mode.
    pub fn set_netbios(&mut self, mode: NetbiosMode) {
        self.netbios = mode;
    }

    /// Whether the adapter registers its addresses in DNS.
    pub fn register_addresses(&self) -> bool {
        self.register_addresses
    }

    /// Switches the registration of the addresses.
    pub fn set_register_addresses(&mut self, register: bool) {
        self.register_addresses = register;
    }

    /// Whether the registration also uses the suffix of the adapter.
    pub fn use_suffix_when_registering(&self) -> bool {
        self.use_suffix_when_registering
    }

    /// Switches the registration with the suffix of the adapter.
    pub fn set_use_suffix_when_registering(&mut self, use_suffix: bool) {
        self.use_suffix_when_registering = use_suffix;
    }

    /// The routes as typed.
    pub fn routes(&self) -> &[RouteRow] {
        &self.routes
    }

    /// Whether another route can be added.
    pub fn can_add_route(&self) -> bool {
        self.routes.len() < MAX_ROUTES
    }

    /// Adds an empty route and returns its key.
    pub fn add_route(&mut self) -> Option<RowKey> {
        if !self.can_add_route() {
            return None;
        }
        let key = self.take_key();
        self.routes.push(RouteRow {
            key,
            destination: String::new(),
            gateway: String::new(),
            metric: String::new(),
            persistent: true,
        });
        Some(key)
    }

    /// Removes a route.
    pub fn remove_route(&mut self, key: RowKey) {
        self.routes.retain(|row| row.key != key);
    }

    /// Whether a route stays after a restart of the computer.
    pub fn set_route_persistent(&mut self, key: RowKey, persistent: bool) {
        if let Some(row) = self.routes.iter_mut().find(|row| row.key == key) {
            row.persistent = persistent;
        }
    }

    /// The entries of the hosts file as typed.
    pub fn hosts(&self) -> &[HostsRow] {
        &self.hosts
    }

    /// Whether another entry of the hosts file can be added.
    pub fn can_add_hosts_entry(&self) -> bool {
        self.hosts.len() < MAX_HOSTS_ENTRIES
    }

    /// Adds an empty entry of the hosts file and returns its key.
    pub fn add_hosts_entry(&mut self) -> Option<RowKey> {
        if !self.can_add_hosts_entry() {
            return None;
        }
        let key = self.take_key();
        self.hosts.push(HostsRow {
            key,
            address: String::new(),
            names: String::new(),
            comment: String::new(),
        });
        Some(key)
    }

    /// Removes an entry of the hosts file.
    pub fn remove_hosts_entry(&mut self, key: RowKey) {
        self.hosts.retain(|row| row.key != key);
    }

    /// The network drives as typed.
    pub fn drives(&self) -> &[DriveRow] {
        &self.drives
    }

    /// Whether another network drive can be added.
    pub fn can_add_drive(&self) -> bool {
        self.drives.len() < MAX_DRIVES
    }

    /// Adds a network drive without path and returns its key. Its letter is
    /// the last one from Z down to D that no other drive of the tab has.
    pub fn add_drive(&mut self) -> Option<RowKey> {
        if !self.can_add_drive() {
            return None;
        }
        let letter = ('D'..='Z')
            .rev()
            .find(|letter| {
                self.drives
                    .iter()
                    .all(|row| !row.letter.trim().eq_ignore_ascii_case(&letter.to_string()))
            })
            .map(String::from)
            .unwrap_or_default();
        let key = self.take_key();
        self.drives.push(DriveRow {
            key,
            letter,
            path: String::new(),
            user_name: String::new(),
            reconnect: false,
        });
        Some(key)
    }

    /// Removes a network drive.
    pub fn remove_drive(&mut self, key: RowKey) {
        self.drives.retain(|row| row.key != key);
    }

    /// Whether Windows connects a network drive again at every sign-in.
    pub fn set_drive_reconnect(&mut self, key: RowKey, reconnect: bool) {
        if let Some(row) = self.drives.iter_mut().find(|row| row.key == key) {
            row.reconnect = reconnect;
        }
    }

    /// The printer that becomes the default; empty if Windows is to manage
    /// the default printer.
    pub fn default_printer(&self) -> &str {
        &self.default_printer
    }

    /// Chooses the default printer; an empty name leaves it to Windows.
    pub fn set_default_printer(&mut self, printer: &str) {
        printer.trim().clone_into(&mut self.default_printer);
    }

    /// Whether Windows looks for the proxy of the user itself.
    pub fn proxy_auto_detect(&self) -> bool {
        self.proxy_auto_detect
    }

    /// Switches the automatic detection of the proxy of the user.
    pub fn set_proxy_auto_detect(&mut self, auto_detect: bool) {
        self.proxy_auto_detect = auto_detect;
    }

    /// Whether names without a dot are reached without the proxy server of
    /// [`TcpipSetting::Proxy`] or [`TcpipSetting::WinhttpProxy`].
    pub fn bypass_local(&self, setting: TcpipSetting) -> bool {
        match setting {
            TcpipSetting::Proxy => self.proxy.bypass_local,
            TcpipSetting::WinhttpProxy => self.winhttp.bypass_local,
            _ => false,
        }
    }

    /// Switches whether names without a dot are reached without the proxy
    /// server of one of the two proxies.
    pub fn set_bypass_local(&mut self, setting: TcpipSetting, bypass_local: bool) {
        match setting {
            TcpipSetting::Proxy => self.proxy.bypass_local = bypass_local,
            TcpipSetting::WinhttpProxy => self.winhttp.bypass_local = bypass_local,
            _ => {}
        }
    }

    /// Every text field with its text, the fields of all routes, entries of
    /// the hosts file and network drives included.
    pub fn text_fields(&self) -> Vec<(TcpipField, &str)> {
        let mut fields = vec![
            (TcpipField::DnsSuffix, self.dns_suffix.as_str()),
            (TcpipField::InterfaceMetric, self.interface_metric.as_str()),
            (
                TcpipField::PrimaryDnsSuffix,
                self.primary_dns_suffix.as_str(),
            ),
            (TcpipField::DnsSearchList, self.dns_search_list.as_str()),
            (TcpipField::ProxyScript, self.proxy_script.as_str()),
            (TcpipField::ProxyAddress, self.proxy.address.as_str()),
            (TcpipField::ProxyPort, self.proxy.port.as_str()),
            (TcpipField::ProxyExceptions, self.proxy.exceptions.as_str()),
            (TcpipField::WinhttpAddress, self.winhttp.address.as_str()),
            (TcpipField::WinhttpPort, self.winhttp.port.as_str()),
            (
                TcpipField::WinhttpExceptions,
                self.winhttp.exceptions.as_str(),
            ),
        ];
        for row in &self.routes {
            fields.push((
                TcpipField::RouteDestination(row.key),
                row.destination.as_str(),
            ));
            fields.push((TcpipField::RouteGateway(row.key), row.gateway.as_str()));
            fields.push((TcpipField::RouteMetric(row.key), row.metric.as_str()));
        }
        for row in &self.hosts {
            fields.push((TcpipField::HostsAddress(row.key), row.address.as_str()));
            fields.push((TcpipField::HostsNames(row.key), row.names.as_str()));
            fields.push((TcpipField::HostsComment(row.key), row.comment.as_str()));
        }
        for row in &self.drives {
            fields.push((TcpipField::DriveLetter(row.key), row.letter.as_str()));
            fields.push((TcpipField::DrivePath(row.key), row.path.as_str()));
            fields.push((TcpipField::DriveUser(row.key), row.user_name.as_str()));
        }
        fields.extend(
            self.run
                .text_fields()
                .into_iter()
                .map(|(field, text)| (TcpipField::Run(field), text)),
        );
        fields
    }

    /// The text of a field; None for a removed route.
    pub fn value(&self, field: TcpipField) -> Option<&str> {
        self.text_fields()
            .into_iter()
            .find(|(candidate, _)| *candidate == field)
            .map(|(_, text)| text)
    }

    /// Changes the text of a field. False for a removed route.
    pub fn set_value(&mut self, field: TcpipField, text: &str) -> bool {
        let target = match field {
            TcpipField::Run(field) => return self.run.set_value(field, text),
            TcpipField::DnsSuffix => &mut self.dns_suffix,
            TcpipField::InterfaceMetric => &mut self.interface_metric,
            TcpipField::PrimaryDnsSuffix => &mut self.primary_dns_suffix,
            TcpipField::DnsSearchList => &mut self.dns_search_list,
            TcpipField::ProxyScript => &mut self.proxy_script,
            TcpipField::ProxyAddress => &mut self.proxy.address,
            TcpipField::ProxyPort => &mut self.proxy.port,
            TcpipField::ProxyExceptions => &mut self.proxy.exceptions,
            TcpipField::WinhttpAddress => &mut self.winhttp.address,
            TcpipField::WinhttpPort => &mut self.winhttp.port,
            TcpipField::WinhttpExceptions => &mut self.winhttp.exceptions,
            TcpipField::RouteDestination(key)
            | TcpipField::RouteGateway(key)
            | TcpipField::RouteMetric(key) => {
                let Some(row) = self.routes.iter_mut().find(|row| row.key == key) else {
                    return false;
                };
                match field {
                    TcpipField::RouteDestination(_) => &mut row.destination,
                    TcpipField::RouteGateway(_) => &mut row.gateway,
                    _ => &mut row.metric,
                }
            }
            TcpipField::HostsAddress(key)
            | TcpipField::HostsNames(key)
            | TcpipField::HostsComment(key) => {
                let Some(row) = self.hosts.iter_mut().find(|row| row.key == key) else {
                    return false;
                };
                match field {
                    TcpipField::HostsAddress(_) => &mut row.address,
                    TcpipField::HostsNames(_) => &mut row.names,
                    _ => &mut row.comment,
                }
            }
            TcpipField::DriveLetter(key)
            | TcpipField::DrivePath(key)
            | TcpipField::DriveUser(key) => {
                let Some(row) = self.drives.iter_mut().find(|row| row.key == key) else {
                    return false;
                };
                match field {
                    TcpipField::DriveLetter(_) => &mut row.letter,
                    TcpipField::DrivePath(_) => &mut row.path,
                    _ => &mut row.user_name,
                }
            }
        };
        text.clone_into(target);
        true
    }

    /// What is wrong with the text of a field, if it cannot be read at all.
    /// Values that can be read but are out of range are errors of the
    /// setting, see [`TcpipForm::issues`].
    pub fn field_error(&self, field: TcpipField) -> Option<String> {
        let text = self.value(field)?.trim();
        match field {
            TcpipField::InterfaceMetric => parse_optional::<u32>(text)
                .err()
                .map(|()| tr!("tcpip-form.enter-a-number-or-nothing").to_owned()),
            TcpipField::RouteDestination(_) => parse_destination(text).err(),
            TcpipField::RouteGateway(_) => parse_optional::<IpAddr>(text)
                .err()
                .map(|()| tr!("tcpip-form.not-a-valid-ip-address").to_owned()),
            TcpipField::RouteMetric(_) => parse_optional::<u16>(text)
                .err()
                .map(|()| tr!("tcpip-form.enter-a-number-or-nothing").to_owned()),
            TcpipField::HostsAddress(_) => {
                if text.is_empty() {
                    Some(tr!("tcpip-form.enter-an-ip-address").to_owned())
                } else {
                    text.parse::<IpAddr>()
                        .err()
                        .map(|_| tr!("tcpip-form.not-a-valid-ip-address").to_owned())
                }
            }
            TcpipField::DnsSuffix
            | TcpipField::PrimaryDnsSuffix
            | TcpipField::DnsSearchList
            | TcpipField::HostsNames(_)
            | TcpipField::HostsComment(_)
            | TcpipField::DriveUser(_)
            | TcpipField::ProxyScript
            | TcpipField::ProxyAddress
            | TcpipField::ProxyExceptions
            | TcpipField::WinhttpAddress
            | TcpipField::WinhttpExceptions => None,
            TcpipField::Run(run) => self.run.field_error(run, text),
            TcpipField::ProxyPort => self.proxy.port_error(),
            TcpipField::WinhttpPort => self.winhttp.port_error(),
            TcpipField::DriveLetter(_) => text
                .parse::<DriveLetter>()
                .err()
                .map(|_| tr!("tcpip-form.enter-a-letter-from-a").to_owned()),
            TcpipField::DrivePath(_) => text
                .is_empty()
                .then(|| tr!("tcpip-form.enter-a-shared-folder-e").to_owned()),
        }
    }

    /// The setting as stored, or the first field that cannot be read.
    pub fn to_kind(&self, setting: TcpipSetting) -> Result<SettingKind, TcpipError> {
        let error = |message: String| TcpipError { setting, message };
        Ok(match setting {
            TcpipSetting::DnsSuffix => SettingKind::DnsSuffix(DnsSuffixSetting {
                suffix: self.dns_suffix.trim().to_owned(),
                register_addresses: self.register_addresses,
                use_suffix_when_registering: self.use_suffix_when_registering,
            }),
            TcpipSetting::Netbios => SettingKind::Netbios(NetbiosSetting { mode: self.netbios }),
            TcpipSetting::InterfaceMetric => {
                let metric = parse_optional(self.interface_metric.trim()).map_err(|()| {
                    error(
                        self.field_error(TcpipField::InterfaceMetric)
                            .unwrap_or_default(),
                    )
                })?;
                SettingKind::InterfaceMetric(InterfaceMetricSetting { metric })
            }
            TcpipSetting::Routes => {
                let mut routes = Vec::with_capacity(self.routes.len());
                for (index, row) in self.routes.iter().enumerate() {
                    let number = index + 1;
                    let field_error = |field: TcpipField, name: &str| {
                        self.field_error(field)
                            .map(|message| error(tr!("tcpip-form.route", number, name, message)))
                    };
                    for (field, name) in [
                        (
                            TcpipField::RouteDestination(row.key),
                            tr!("tcpip-form.destination"),
                        ),
                        (
                            TcpipField::RouteGateway(row.key),
                            tr!("common.gateway-lower"),
                        ),
                        (TcpipField::RouteMetric(row.key), tr!("tcpip-form.metric")),
                    ] {
                        if let Some(error) = field_error(field, name) {
                            return Err(error);
                        }
                    }
                    let (Ok(destination), Ok(gateway), Ok(metric)) = (
                        parse_destination(row.destination.trim()),
                        parse_optional(row.gateway.trim()),
                        parse_optional(row.metric.trim()),
                    ) else {
                        unreachable!("the fields were checked");
                    };
                    routes.push(Route {
                        destination,
                        gateway,
                        metric,
                        persistent: row.persistent,
                    });
                }
                SettingKind::Routes(RoutesSetting { routes })
            }
            TcpipSetting::PrimaryDnsSuffix => {
                SettingKind::PrimaryDnsSuffix(PrimaryDnsSuffixSetting {
                    suffix: self.primary_dns_suffix.trim().to_owned(),
                })
            }
            TcpipSetting::DnsSearchList => SettingKind::DnsSearchList(DnsSearchListSetting {
                suffixes: split_list(&self.dns_search_list),
            }),
            TcpipSetting::Hosts => {
                let mut entries = Vec::with_capacity(self.hosts.len());
                for (index, row) in self.hosts.iter().enumerate() {
                    if let Some(message) = self.field_error(TcpipField::HostsAddress(row.key)) {
                        return Err(error(tr!(
                            "tcpip-form.entry-address",
                            index = index + 1,
                            message
                        )));
                    }
                    let Ok(address) = row.address.trim().parse() else {
                        unreachable!("the address was checked");
                    };
                    entries.push(HostsEntry {
                        address,
                        names: split_list(&row.names),
                        comment: row.comment.trim().to_owned(),
                    });
                }
                SettingKind::Hosts(HostsSetting { entries })
            }
            TcpipSetting::NetworkDrives => {
                let mut drives = Vec::with_capacity(self.drives.len());
                for (index, row) in self.drives.iter().enumerate() {
                    for (field, name) in [
                        (TcpipField::DriveLetter(row.key), tr!("tcpip-form.letter")),
                        (TcpipField::DrivePath(row.key), tr!("common.path")),
                    ] {
                        if let Some(message) = self.field_error(field) {
                            return Err(error(tr!(
                                "tcpip-form.drive",
                                index = index + 1,
                                name,
                                message
                            )));
                        }
                    }
                    let Ok(letter) = row.letter.trim().parse() else {
                        unreachable!("the letter was checked");
                    };
                    drives.push(NetworkDrive {
                        letter,
                        path: row.path.trim().to_owned(),
                        user_name: row.user_name.trim().to_owned(),
                        reconnect: row.reconnect,
                    });
                }
                SettingKind::NetworkDrives(NetworkDrivesSetting { drives })
            }
            TcpipSetting::DefaultPrinter => SettingKind::DefaultPrinter(
                DefaultPrinterSetting::printer(self.default_printer.as_str()),
            ),
            TcpipSetting::Proxy => {
                if let Some(message) = self.proxy.port_error() {
                    return Err(error(tr!("common.port", message)));
                }
                SettingKind::Proxy(ProxySetting {
                    auto_detect: self.proxy_auto_detect,
                    script: self.proxy_script.trim().to_owned(),
                    server: self.proxy.server(),
                    exceptions: self.proxy.exceptions(),
                    bypass_local: self.proxy.bypass_local,
                })
            }
            TcpipSetting::WinhttpProxy => {
                if let Some(message) = self.winhttp.port_error() {
                    return Err(error(tr!("common.port", message)));
                }
                SettingKind::WinhttpProxy(WinhttpProxySetting {
                    server: self.winhttp.server(),
                    exceptions: self.winhttp.exceptions(),
                    bypass_local: self.winhttp.bypass_local,
                })
            }
            TcpipSetting::ScriptBefore
            | TcpipSetting::StopPrograms
            | TcpipSetting::StartPrograms
            | TcpipSetting::ScriptAfter => {
                let Some(run) = setting.run_setting() else {
                    unreachable!("these settings run something");
                };
                self.run.to_kind(run).map_err(error)?
            }
        })
    }

    /// Errors and warnings of the setting: a field that cannot be read, or
    /// the result of checking the setting.
    pub fn issues(&self, setting: TcpipSetting) -> Vec<SettingIssue> {
        match self.to_kind(setting) {
            Ok(kind) => kind.validate(),
            Err(error) => vec![SettingIssue::error(error.message)],
        }
    }

    /// Whether the setting holds its default content.
    pub fn is_default(&self, setting: TcpipSetting) -> bool {
        self.to_kind(setting)
            .is_ok_and(|kind| kind == setting.default_kind())
            && self.delay_seconds(setting).unwrap_or_default() == 0
    }

    /// Whether no setting is applied and all hold their default content.
    pub fn is_empty(&self) -> bool {
        TcpipSetting::ALL
            .iter()
            .all(|&setting| !self.applies(setting) && self.is_default(setting))
    }

    /// One line about the content, for the rows of the side panel, e.g.
    /// `2 routes` or `plant.local, registration on`.
    pub fn summary(&self, setting: TcpipSetting) -> String {
        match setting {
            TcpipSetting::Routes => match self.routes.len() {
                0 => tr!("tcpip-form.no-routes-removes-those-netmorph").to_owned(),
                1 => tr!("tcpip-form.1-route").to_owned(),
                count => tr!("tcpip-form.routes", count),
            },
            TcpipSetting::DnsSuffix => {
                let suffix = self.dns_suffix.trim();
                let suffix = if suffix.is_empty() {
                    tr!("tcpip-form.no-suffix")
                } else {
                    suffix
                };
                let registration = if self.register_addresses {
                    tr!("tcpip-form.registration-on")
                } else {
                    tr!("tcpip-form.registration-off")
                };
                format!("{suffix}, {registration}")
            }
            TcpipSetting::Netbios => self.netbios.to_string(),
            TcpipSetting::InterfaceMetric => match self.interface_metric.trim() {
                "" => tr!("common.automatic-lower").to_owned(),
                metric => metric.to_owned(),
            },
            TcpipSetting::PrimaryDnsSuffix => self.primary_dns_suffix.trim().to_owned(),
            TcpipSetting::DnsSearchList => self.dns_search_list.trim().to_owned(),
            TcpipSetting::Hosts => match self.hosts.len() {
                0 => tr!("tcpip-form.no-entries-removes-those-netmorph").to_owned(),
                1 => tr!("common.1-entry").to_owned(),
                count => tr!("common.count-entries", count),
            },
            TcpipSetting::NetworkDrives => {
                if self.drives.is_empty() {
                    tr!("tcpip-form.no-drives-disconnects-those-netmorph").to_owned()
                } else {
                    self.drives
                        .iter()
                        .map(|row| {
                            let letter = row.letter.trim().trim_end_matches(':');
                            format!("{}:", letter.to_uppercase())
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            }
            TcpipSetting::DefaultPrinter => {
                if self.default_printer.is_empty() {
                    tr!("common.managed-by-windows").to_owned()
                } else {
                    self.default_printer.clone()
                }
            }
            TcpipSetting::Proxy | TcpipSetting::WinhttpProxy => match self.to_kind(setting) {
                Ok(SettingKind::Proxy(proxy)) => proxy.summary(),
                Ok(SettingKind::WinhttpProxy(proxy)) => proxy.summary(),
                _ => String::new(),
            },
            TcpipSetting::ScriptBefore
            | TcpipSetting::StopPrograms
            | TcpipSetting::StartPrograms
            | TcpipSetting::ScriptAfter => setting
                .run_setting()
                .map(|run| self.run.summary(run))
                .unwrap_or_default(),
        }
    }
}

/// Nothing for an empty text, otherwise the value.
fn parse_optional<T: std::str::FromStr>(text: &str) -> Result<Option<T>, ()> {
    if text.is_empty() {
        Ok(None)
    } else {
        text.parse().map(Some).map_err(|_| ())
    }
}

fn parse_destination(text: &str) -> Result<IpNetwork, String> {
    if text.is_empty() {
        return Err(tr!("tcpip-form.enter-a-network-e-g").to_owned());
    }
    text.parse()
        .map_err(|message: String| upper_first(&message))
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::setting::Setting;

    fn route(destination: &str, gateway: Option<&str>) -> Route {
        Route::new(
            destination.parse().unwrap(),
            gateway.map(|gateway| gateway.parse().unwrap()),
        )
    }

    #[test]
    fn a_new_form_is_empty_and_holds_the_defaults() {
        let form = TcpipForm::default();
        assert!(form.is_empty());
        for setting in TcpipSetting::ALL {
            assert_eq!(form.to_kind(setting).unwrap(), setting.default_kind());
            assert!(form.issues(setting).is_empty(), "{setting}");
        }
        assert_eq!(form.applied_count(), 0);
    }

    #[test]
    fn the_first_setting_of_each_kind_is_shown_and_stored_as_it_was() {
        let routes = RoutesSetting {
            routes: vec![
                route("10.10.0.0/16", Some("192.168.0.1")),
                Route {
                    metric: Some(20),
                    persistent: false,
                    ..route("fd00:1::/64", None)
                },
            ],
        };
        let kinds = [
            SettingKind::Routes(routes),
            SettingKind::InterfaceMetric(InterfaceMetricSetting { metric: Some(25) }),
            SettingKind::DnsSuffix(DnsSuffixSetting {
                suffix: "plant.example".to_owned(),
                register_addresses: false,
                use_suffix_when_registering: false,
            }),
            SettingKind::Netbios(NetbiosSetting {
                mode: NetbiosMode::Disabled,
            }),
            SettingKind::PrimaryDnsSuffix(PrimaryDnsSuffixSetting {
                suffix: "corp.example".to_owned(),
            }),
            SettingKind::DnsSearchList(DnsSearchListSetting {
                suffixes: vec!["a.example".to_owned(), "b.example".to_owned()],
            }),
            SettingKind::Hosts(HostsSetting {
                entries: vec![HostsEntry {
                    comment: "line 1".to_owned(),
                    ..HostsEntry::new(
                        "192.168.0.10".parse().unwrap(),
                        &["plc1", "plc1.plant.example"],
                    )
                }],
            }),
            SettingKind::NetworkDrives(NetworkDrivesSetting {
                drives: vec![NetworkDrive {
                    user_name: "PLANT\\operator".to_owned(),
                    reconnect: true,
                    ..NetworkDrive::new("S".parse().unwrap(), r"\\fileserver\service")
                }],
            }),
            SettingKind::DefaultPrinter(DefaultPrinterSetting::printer("Office")),
            SettingKind::Proxy(ProxySetting {
                auto_detect: true,
                script: "http://proxy.example/proxy.pac".to_owned(),
                server: "proxy.example:8080".to_owned(),
                exceptions: vec!["*.plant.example".to_owned(), "10.*".to_owned()],
                bypass_local: true,
            }),
            SettingKind::WinhttpProxy(WinhttpProxySetting::server(
                "http=proxy.example:8080;https=secure.example:8443",
            )),
        ];
        let mut subprofile = Subprofile::new("LAN");
        for (index, kind) in kinds.iter().enumerate() {
            subprofile.settings.push(Setting {
                apply: index % 2 == 0,
                ..Setting::new(kind.clone())
            });
        }
        // A second setting of a kind is not shown.
        subprofile
            .settings
            .push(Setting::new(SettingKind::Netbios(NetbiosSetting {
                mode: NetbiosMode::Enabled,
            })));
        let form = TcpipForm::from_subprofile(&subprofile);
        for (index, (kind, setting)) in kinds.iter().zip(TcpipSetting::ALL).enumerate() {
            assert_eq!(&form.to_kind(setting).unwrap(), kind);
            assert_eq!(form.applies(setting), index % 2 == 0, "{setting}");
        }
        assert_eq!(form.applied_count(), 6);
        assert_eq!(form.summary(TcpipSetting::Hosts), "1 entry");
        assert_eq!(
            form.value(TcpipField::DnsSearchList),
            Some("a.example, b.example")
        );
        assert_eq!(form.summary(TcpipSetting::Routes), "2 routes");
        assert_eq!(
            form.summary(TcpipSetting::DnsSuffix),
            "plant.example, registration off"
        );
        assert!(!form.is_empty());
    }

    #[test]
    fn routes_are_added_typed_and_removed() {
        let mut form = TcpipForm::default();
        let key = form.add_route().unwrap();
        let error = form.to_kind(TcpipSetting::Routes).unwrap_err();
        assert_eq!(
            error.message,
            "Route 1, destination: Enter a network, e.g. 10.10.0.0/16"
        );
        assert!(form.set_value(TcpipField::RouteDestination(key), "10.10.0.0"));
        assert_eq!(
            form.field_error(TcpipField::RouteDestination(key)).unwrap(),
            "10.10.0.0 has no prefix length, e.g. /24"
        );
        form.set_value(TcpipField::RouteDestination(key), " 10.10.0.0/16 ");
        form.set_value(TcpipField::RouteGateway(key), "192.168.0.x");
        assert_eq!(
            form.to_kind(TcpipSetting::Routes).unwrap_err().message,
            "Route 1, gateway: Not a valid IP address"
        );
        form.set_value(TcpipField::RouteGateway(key), "192.168.0.1");
        form.set_value(TcpipField::RouteMetric(key), "15");
        form.set_route_persistent(key, false);
        assert_eq!(
            form.to_kind(TcpipSetting::Routes).unwrap(),
            SettingKind::Routes(RoutesSetting {
                routes: vec![Route {
                    metric: Some(15),
                    persistent: false,
                    ..route("10.10.0.0/16", Some("192.168.0.1"))
                }],
            })
        );
        form.remove_route(key);
        assert!(form.routes().is_empty());
        assert!(!form.set_value(TcpipField::RouteMetric(key), "1"));
        assert_eq!(form.value(TcpipField::RouteMetric(key)), None);
    }

    #[test]
    fn hosts_entries_are_added_typed_and_removed() {
        let mut form = TcpipForm::default();
        assert_eq!(
            form.summary(TcpipSetting::Hosts),
            "no entries, removes those netmorph added"
        );
        let key = form.add_hosts_entry().unwrap();
        assert_eq!(
            form.to_kind(TcpipSetting::Hosts).unwrap_err().message,
            "Entry 1, address: Enter an IP address"
        );
        form.set_value(TcpipField::HostsAddress(key), "192.168.0.x");
        assert_eq!(
            form.field_error(TcpipField::HostsAddress(key)).unwrap(),
            "Not a valid IP address"
        );
        form.set_value(TcpipField::HostsAddress(key), " fd00::10 ");
        // Without a name the setting has an error, but can be read.
        assert!(form.issues(TcpipSetting::Hosts)[0].is_error());
        form.set_value(TcpipField::HostsNames(key), "hmi1, hmi1.plant.example");
        form.set_value(TcpipField::HostsComment(key), " panel ");
        assert_eq!(
            form.to_kind(TcpipSetting::Hosts).unwrap(),
            SettingKind::Hosts(HostsSetting {
                entries: vec![HostsEntry {
                    comment: "panel".to_owned(),
                    ..HostsEntry::new("fd00::10".parse().unwrap(), &["hmi1", "hmi1.plant.example"])
                }],
            })
        );
        assert!(form.issues(TcpipSetting::Hosts).is_empty());
        assert!(!form.is_default(TcpipSetting::Hosts));
        form.remove_hosts_entry(key);
        assert!(form.hosts().is_empty());
        assert!(!form.set_value(TcpipField::HostsNames(key), "x"));
        assert!(form.is_default(TcpipSetting::Hosts));
    }

    #[test]
    fn network_drives_are_added_typed_and_removed() {
        let drives = TcpipSetting::NetworkDrives;
        let mut form = TcpipForm::default();
        assert_eq!(
            form.summary(drives),
            "no drives, disconnects those netmorph connected"
        );
        assert_eq!(drives.mark(), Some("user"));
        assert_eq!(TcpipSetting::Hosts.mark(), Some("computer"));
        assert_eq!(TcpipSetting::Routes.mark(), None);
        let first = form.add_drive().unwrap();
        let second = form.add_drive().unwrap();
        assert_eq!(form.value(TcpipField::DriveLetter(first)), Some("Z"));
        assert_eq!(form.value(TcpipField::DriveLetter(second)), Some("Y"));
        assert_eq!(
            form.to_kind(drives).unwrap_err().message,
            r"Drive 1, path: Enter a shared folder, e.g. \\server\share"
        );
        form.set_value(TcpipField::DriveLetter(first), " p ");
        form.set_value(TcpipField::DrivePath(first), r" \\server\share ");
        form.set_value(TcpipField::DriveUser(first), r" PLANT\operator ");
        form.set_drive_reconnect(first, true);
        form.set_value(TcpipField::DriveLetter(second), "1");
        assert_eq!(
            form.to_kind(drives).unwrap_err().message,
            "Drive 2, letter: Enter a letter from A to Z"
        );
        form.set_value(TcpipField::DriveLetter(second), "p:");
        form.set_value(TcpipField::DrivePath(second), "server");
        assert_eq!(form.summary(drives), "P:, P:");
        let messages: Vec<String> = form
            .issues(drives)
            .into_iter()
            .map(|issue| issue.message)
            .collect();
        assert_eq!(
            messages,
            [
                "drive P: is listed twice",
                r"drive P: 'server' does not start with \\server\share"
            ]
        );
        form.remove_drive(second);
        assert_eq!(
            form.to_kind(drives).unwrap(),
            SettingKind::NetworkDrives(NetworkDrivesSetting {
                drives: vec![NetworkDrive {
                    user_name: r"PLANT\operator".to_owned(),
                    reconnect: true,
                    ..NetworkDrive::new("P".parse().unwrap(), r"\\server\share")
                }],
            })
        );
        assert!(form.issues(drives).is_empty());
        assert_eq!(form.summary(drives), "P:");
        assert!(!form.is_default(drives));
        for _ in 0..MAX_DRIVES {
            form.add_drive();
        }
        assert_eq!(form.drives().len(), MAX_DRIVES);
        assert!(!form.can_add_drive());
        assert_eq!(form.add_drive(), None);
    }

    #[test]
    fn scripts_are_typed_with_language_timeout_and_delay() {
        use netmorph_core::script::{ScriptLanguage, ScriptTime};
        let before = TcpipSetting::ScriptBefore;
        let mut form = TcpipForm::default();
        assert_eq!(before.mark(), Some("user"));
        assert!(before.has_panel());
        assert_eq!(form.summary(before), "no script");
        assert!(form.is_default(before));
        assert_eq!(form.delay_seconds(before), Some(0));
        assert_eq!(form.delay_seconds(TcpipSetting::Routes), None);

        let text = TcpipField::Run(RunField::Script(ScriptTime::Before));
        let timeout = TcpipField::Run(RunField::ScriptTimeout(ScriptTime::Before));
        let delay = TcpipField::Run(RunField::Delay(RunSetting::ScriptBefore));
        assert!(RunField::Script(ScriptTime::Before).is_multiline());
        form.set_value(text, "  echo one\r\necho two\r\n\r\n");
        form.run_mut()
            .set_language(ScriptTime::Before, ScriptLanguage::Powershell);
        form.set_value(timeout, " 120 ");
        form.set_value(delay, "-10");
        assert_eq!(
            form.to_kind(before).unwrap(),
            SettingKind::ScriptBefore(ScriptSetting {
                language: ScriptLanguage::Powershell,
                script: "  echo one\r\necho two".to_owned(),
                timeout_seconds: 120,
            })
        );
        assert_eq!(form.delay_seconds(before), Some(-10));
        assert_eq!(form.summary(before), "PowerShell, 2 lines, 10 s earlier");
        assert!(!form.is_default(before));
        // The other script is untouched.
        assert!(form.is_default(TcpipSetting::ScriptAfter));

        form.set_value(timeout, "0");
        assert_eq!(
            form.to_kind(before).unwrap_err().message,
            "Timeout: Enter seconds from 1 to 3600, or nothing for 60"
        );
        form.set_value(timeout, "");
        form.set_value(delay, "4000");
        assert_eq!(
            form.to_kind(before).unwrap_err().message,
            "Delay: Enter seconds from -3600 to 3600, or nothing"
        );
        assert!(form.field_error(delay).is_some());
        form.set_value(delay, "5");
        assert_eq!(form.summary(before), "PowerShell, 2 lines, 5 s later");

        // A delay alone is content to keep.
        let mut form = TcpipForm::default();
        form.set_delay_seconds(TcpipSetting::ScriptAfter, 30);
        assert_eq!(
            form.value(TcpipField::Run(RunField::Delay(RunSetting::ScriptAfter))),
            Some("30")
        );
        assert!(!form.is_default(TcpipSetting::ScriptAfter));
        assert!(!form.is_empty());
    }

    #[test]
    fn programs_are_added_typed_and_removed() {
        use netmorph_core::programs::{ProgramStart, ProgramStop, WindowState};
        let (start, stop) = (TcpipSetting::StartPrograms, TcpipSetting::StopPrograms);
        let mut form = TcpipForm::default();
        assert_eq!(form.summary(start), "no programs");

        let first = form.run_mut().add_start().unwrap();
        assert_eq!(
            form.to_kind(start).unwrap_err().message,
            "Program 1, path: Enter a program or a document"
        );
        form.set_value(
            TcpipField::Run(RunField::StartPath(first)),
            r" C:\Tools\monitor.exe ",
        );
        form.set_value(
            TcpipField::Run(RunField::StartArguments(first)),
            "--plant 3",
        );
        form.set_value(TcpipField::Run(RunField::StartFolder(first)), r"C:\Tools");
        form.set_value(TcpipField::Run(RunField::StartWait(first)), "30");
        form.run_mut()
            .set_start_window(first, WindowState::Minimized);
        form.run_mut().set_start_elevated(first, true);
        let second = form.run_mut().add_start().unwrap();
        form.set_value(TcpipField::Run(RunField::StartPath(second)), "notepad.exe");
        assert_eq!(
            form.to_kind(start).unwrap(),
            SettingKind::StartPrograms(StartProgramsSetting {
                programs: vec![
                    ProgramStart {
                        arguments: "--plant 3".to_owned(),
                        working_directory: r"C:\Tools".to_owned(),
                        window: WindowState::Minimized,
                        elevated: true,
                        wait_seconds: Some(30),
                        ..ProgramStart::new(r"C:\Tools\monitor.exe")
                    },
                    ProgramStart::new("notepad.exe"),
                ],
            })
        );
        assert_eq!(form.summary(start), "monitor.exe, notepad.exe");
        form.set_value(TcpipField::Run(RunField::StartWait(second)), "0");
        assert_eq!(
            form.to_kind(start).unwrap_err().message,
            "Program 2, wait: Enter seconds from 1 to 3600, or nothing for no wait"
        );
        form.run_mut().remove_start(second);
        assert!(!form.set_value(TcpipField::Run(RunField::StartPath(second)), "x"));
        assert_eq!(form.run().starts().len(), 1);

        let key = form.run_mut().add_stop().unwrap();
        form.set_value(TcpipField::Run(RunField::StopProcess(key)), " monitor.exe ");
        assert_eq!(
            form.to_kind(stop).unwrap(),
            SettingKind::StopPrograms(StopProgramsSetting {
                programs: vec![ProgramStop::new("monitor.exe")],
            })
        );
        form.set_value(TcpipField::Run(RunField::StopGrace(key)), "0");
        form.set_value(
            TcpipField::Run(RunField::Delay(RunSetting::StopPrograms)),
            "-5",
        );
        assert_eq!(form.summary(stop), "monitor.exe, 5 s earlier");
        let SettingKind::StopPrograms(setting) = form.to_kind(stop).unwrap() else {
            unreachable!()
        };
        assert_eq!(setting.programs[0].grace_seconds, 0);
        form.set_value(TcpipField::Run(RunField::StopGrace(key)), "301");
        assert_eq!(
            form.to_kind(stop).unwrap_err().message,
            "Program 1, time to close: Enter seconds from 0 to 300, or nothing for 5"
        );
        form.run_mut().remove_stop(key);
        assert!(form.run().stops().is_empty());

        // Stored content comes back as typed, defaults as empty fields.
        let mut form = TcpipForm::default();
        form.set_content(&SettingKind::StopPrograms(StopProgramsSetting {
            programs: vec![ProgramStop::new("a.exe")],
        }));
        let key = form.run().stops()[0].key;
        assert_eq!(
            form.value(TcpipField::Run(RunField::StopGrace(key))),
            Some("")
        );
        for _ in 0..40 {
            form.run_mut().add_stop();
        }
        assert!(!form.run().can_add_stop());
    }

    #[test]
    fn the_default_printer_is_chosen_or_left_to_windows() {
        let printer = TcpipSetting::DefaultPrinter;
        let mut form = TcpipForm::default();
        assert_eq!(printer.mark(), Some("user"));
        assert!(!printer.has_panel());
        assert_eq!(form.summary(printer), "Managed by Windows");
        assert!(form.is_default(printer));
        form.set_default_printer(" Office ");
        assert_eq!(form.default_printer(), "Office");
        assert_eq!(form.summary(printer), "Office");
        assert_eq!(
            form.to_kind(printer).unwrap(),
            SettingKind::DefaultPrinter(DefaultPrinterSetting::printer("Office"))
        );
        assert!(form.issues(printer).is_empty());
        assert!(!form.is_default(printer));
        form.set_default_printer("");
        assert_eq!(
            form.to_kind(printer).unwrap(),
            SettingKind::DefaultPrinter(DefaultPrinterSetting::managed_by_windows())
        );
        assert!(form.is_default(printer));
    }

    #[test]
    fn proxies_are_typed_in_fields_for_address_and_port() {
        let (proxy, winhttp) = (TcpipSetting::Proxy, TcpipSetting::WinhttpProxy);
        let mut form = TcpipForm::default();
        assert_eq!(proxy.mark(), Some("user"));
        assert_eq!(winhttp.mark(), Some("computer"));
        assert!(proxy.has_panel() && winhttp.has_panel());
        assert_eq!(form.summary(proxy), "direct connection");
        assert_eq!(form.summary(winhttp), "direct connection");

        form.set_proxy_auto_detect(true);
        assert!(form.proxy_auto_detect());
        form.set_value(TcpipField::ProxyScript, " http://proxy.example/proxy.pac ");
        form.set_value(TcpipField::ProxyAddress, " proxy.example ");
        form.set_value(TcpipField::ProxyPort, " 8080 ");
        form.set_value(
            TcpipField::ProxyExceptions,
            "*.plant.example; 10.*,localhost",
        );
        form.set_bypass_local(proxy, true);
        assert!(form.bypass_local(proxy));
        assert!(!form.bypass_local(winhttp));
        assert_eq!(
            form.to_kind(proxy).unwrap(),
            SettingKind::Proxy(ProxySetting {
                auto_detect: true,
                script: "http://proxy.example/proxy.pac".to_owned(),
                server: "proxy.example:8080".to_owned(),
                exceptions: vec![
                    "*.plant.example".to_owned(),
                    "10.*".to_owned(),
                    "localhost".to_owned()
                ],
                bypass_local: true,
            })
        );
        assert_eq!(
            form.summary(proxy),
            "automatic detection, script http://proxy.example/proxy.pac, server \
             proxy.example:8080 with 4 exceptions"
        );
        assert!(form.issues(proxy).is_empty());
        assert!(form.is_default(winhttp));

        form.set_value(TcpipField::ProxyPort, "port");
        assert_eq!(
            form.field_error(TcpipField::ProxyPort).as_deref(),
            Some("Enter a port from 1 to 65535, or nothing")
        );
        assert_eq!(
            form.to_kind(proxy).unwrap_err().message,
            "Port: Enter a port from 1 to 65535, or nothing"
        );
        assert_eq!(form.summary(proxy), "");

        // A server per protocol stands whole in the address.
        form.set_content(&SettingKind::WinhttpProxy(WinhttpProxySetting {
            bypass_local: true,
            ..WinhttpProxySetting::server("http=proxy:80;https=secure:443")
        }));
        assert_eq!(
            form.value(TcpipField::WinhttpAddress),
            Some("http=proxy:80;https=secure:443")
        );
        assert_eq!(form.value(TcpipField::WinhttpPort), Some(""));
        assert!(form.bypass_local(winhttp));
        form.set_value(TcpipField::WinhttpPort, "0");
        assert!(form.field_error(TcpipField::WinhttpPort).is_some());
        form.set_value(TcpipField::WinhttpPort, "");
        form.set_value(TcpipField::WinhttpAddress, "proxy:80:80");
        assert_eq!(
            form.issues(winhttp),
            [SettingIssue::error(
                "'proxy:80:80' is not a proxy server like proxy:8080; an IPv6 address goes in \
                 brackets"
            )]
        );
        form.set_value(TcpipField::WinhttpAddress, "");
        form.set_bypass_local(winhttp, false);
        assert!(form.is_default(winhttp));
    }

    #[test]
    fn values_out_of_range_are_errors_of_the_setting() {
        let mut form = TcpipForm::default();
        form.set_value(TcpipField::InterfaceMetric, "abc");
        assert!(form.field_error(TcpipField::InterfaceMetric).is_some());
        assert!(form.issues(TcpipSetting::InterfaceMetric)[0].is_error());
        form.set_value(TcpipField::InterfaceMetric, "0");
        assert_eq!(form.field_error(TcpipField::InterfaceMetric), None);
        assert!(form.issues(TcpipSetting::InterfaceMetric)[0].is_error());
        form.set_value(TcpipField::InterfaceMetric, " 25 ");
        assert!(form.issues(TcpipSetting::InterfaceMetric).is_empty());
        assert_eq!(form.summary(TcpipSetting::InterfaceMetric), "25");
        assert!(!form.is_default(TcpipSetting::InterfaceMetric));

        form.set_value(TcpipField::DnsSuffix, "bad_suffix..");
        assert!(form.issues(TcpipSetting::DnsSuffix)[0].is_error());
    }

    #[test]
    fn the_search_list_is_split_at_commas_and_spaces() {
        let mut form = TcpipForm::default();
        form.set_value(
            TcpipField::DnsSearchList,
            "a.example; b.example  c.example,",
        );
        assert_eq!(
            form.to_kind(TcpipSetting::DnsSearchList).unwrap(),
            SettingKind::DnsSearchList(DnsSearchListSetting {
                suffixes: vec![
                    "a.example".to_owned(),
                    "b.example".to_owned(),
                    "c.example".to_owned()
                ],
            })
        );
    }

    #[test]
    fn content_read_from_the_system_keeps_the_switch() {
        let mut form = TcpipForm::default();
        form.set_apply(TcpipSetting::Routes, true);
        form.add_route();
        assert!(form.set_content(&SettingKind::Routes(RoutesSetting {
            routes: vec![route("10.1.0.0/16", None)],
        })));
        assert!(form.applies(TcpipSetting::Routes));
        assert_eq!(form.routes().len(), 1);
        assert_eq!(form.routes()[0].destination, "10.1.0.0/16");
        assert!(!form.set_content(&SettingKind::Ipv4(Default::default())));
    }
}
