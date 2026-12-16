// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Settings of a subprofile.
//!
//! The set of setting kinds is closed: [`SettingKind`] has one variant per
//! kind. In the profile file the variant is named by the property `kind`.
//! Adding a kind changes the file format and raises the schema version, see
//! `docs/profile-store.md`.

use std::fmt;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::adapter_state::{AdapterAction, AdapterStateSetting};
use crate::administration::Category;
use crate::bindings::BindingsSetting;
use crate::default_printer::DefaultPrinterSetting;
use crate::dns::{DnsSearchListSetting, DnsSuffixSetting, PrimaryDnsSuffixSetting};
use crate::driver::DriverPropertiesSetting;
use crate::hosts::HostsSetting;
use crate::interface_metric::InterfaceMetricSetting;
use crate::ipv4::Ipv4Setting;
use crate::ipv6::Ipv6Setting;
use crate::mac_address::MacAddressSetting;
use crate::netbios::NetbiosSetting;
use crate::network_category::NetworkCategorySetting;
use crate::network_drives::NetworkDrivesSetting;
use crate::programs::{StartProgramsSetting, StopProgramsSetting};
use crate::proxy::{ProxySetting, WinhttpProxySetting};
use crate::routes::RoutesSetting;
use crate::script::{ScriptSetting, ScriptTime};
use crate::wifi_connection::WifiConnectionSetting;

/// Largest delay of a setting in seconds, before or after the network
/// changes.
pub const MAX_DELAY_SECONDS: i32 = 3600;

/// One setting of a subprofile: what to change, whether to apply it and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    /// Kind and content of the setting. In the file its properties stand
    /// next to `apply`, led by `kind`.
    #[serde(flatten)]
    pub kind: SettingKind,
    /// Whether an activation applies this setting.
    pub apply: bool,
    /// When the setting runs, relative to the network changes: negative
    /// values that many seconds before, positive values after, 0 with them.
    /// At most [`MAX_DELAY_SECONDS`] either way. Written only if not 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay_seconds: i32,
}

impl Setting {
    /// An applied setting without delay.
    pub fn new(kind: SettingKind) -> Self {
        Self {
            kind,
            apply: true,
            delay_seconds: 0,
        }
    }
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

/// Process that applies a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    /// The privileged service: system wide settings.
    Service,
    /// The user process that asked for the activation: settings of the user
    /// session such as network drives or the proxy.
    User,
}

impl fmt::Display for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Service => "service",
            Self::User => "user",
        })
    }
}

/// Where a step goes among the steps of its subprofile that have the same
/// delay. Steps of one stage keep the order of the subprofile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Before the other settings, e.g. enabling the adapter they change.
    Prepare,
    /// Settings of the driver and the bindings, which restart the adapter
    /// or bind its protocols before the IP configuration.
    Driver,
    /// Most settings.
    Configure,
    /// After the other settings, e.g. restarting the adapter so that it
    /// takes them up.
    Finish,
}

/// Where a step goes among all steps of a profile that have the same delay.
/// Within one phase the steps keep the order of the subprofiles and their
/// [`Stage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase {
    /// Before everything else: the script before the changes.
    First,
    /// Before the settings: ending programs.
    Early,
    /// The settings of the adapters, the computer and the user session.
    Main,
    /// After the settings: starting programs.
    Late,
    /// After everything else: the script after the changes.
    Last,
}

/// Kind and content of a setting.
///
/// Each variant holds a struct with `deny_unknown_fields`, so that unknown
/// properties are rejected when a file is read. The tests also use kinds that
/// exist only in test builds or with the feature `test-kinds`, which only
/// dev-dependencies enable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SettingKind {
    /// IPv4 configuration of the adapter of the subprofile.
    Ipv4(Ipv4Setting),
    /// IPv6 configuration of the adapter of the subprofile.
    Ipv6(Ipv6Setting),
    /// Enable, disable or restart the adapter of the subprofile.
    AdapterState(AdapterStateSetting),
    /// Connection-specific DNS suffix and DNS registration of the adapter of
    /// the subprofile.
    DnsSuffix(DnsSuffixSetting),
    /// Primary DNS suffix of the computer.
    PrimaryDnsSuffix(PrimaryDnsSuffixSetting),
    /// DNS search list of the computer.
    DnsSearchList(DnsSearchListSetting),
    /// NetBIOS over TCP/IP of the adapter of the subprofile.
    Netbios(NetbiosSetting),
    /// Interface metric of the adapter of the subprofile.
    InterfaceMetric(InterfaceMetricSetting),
    /// Static routes over the adapter of the subprofile.
    Routes(RoutesSetting),
    /// Advanced properties of the driver of the adapter of the subprofile.
    DriverProperties(DriverPropertiesSetting),
    /// Own MAC address of the adapter of the subprofile.
    MacAddress(MacAddressSetting),
    /// Protocols and services bound to the adapter of the subprofile.
    Bindings(BindingsSetting),
    /// Category of the network at the adapter of the subprofile.
    NetworkCategory(NetworkCategorySetting),
    /// Connection of the Wi-Fi adapter of the subprofile with a WLAN
    /// profile of Windows.
    WifiConnection(WifiConnectionSetting),
    /// Entries of netmorph in the hosts file of the computer.
    Hosts(HostsSetting),
    /// Network drives of the user session.
    NetworkDrives(NetworkDrivesSetting),
    /// Default printer of the user session.
    DefaultPrinter(DefaultPrinterSetting),
    /// Proxy of the user session.
    Proxy(ProxySetting),
    /// Proxy of WinHTTP for the computer.
    WinhttpProxy(WinhttpProxySetting),
    /// Script of the user before the other steps.
    ScriptBefore(ScriptSetting),
    /// Script of the user after the other steps.
    ScriptAfter(ScriptSetting),
    /// Programs of the user session to end.
    StopPrograms(StopProgramsSetting),
    /// Programs to start in the user session.
    StartPrograms(StartProgramsSetting),
    /// Setting kind for tests, applied by the service.
    #[cfg(any(test, feature = "test-kinds"))]
    Test(TestSetting),
    /// Setting kind for tests, applied by the user process.
    #[cfg(any(test, feature = "test-kinds"))]
    TestUser(TestSetting),
}

impl SettingKind {
    /// Short name of the kind, as `kind` in the file.
    pub fn name(&self) -> &'static str {
        match *self {
            Self::Ipv4(_) => "ipv4",
            Self::Ipv6(_) => "ipv6",
            Self::AdapterState(_) => "adapter-state",
            Self::DnsSuffix(_) => "dns-suffix",
            Self::PrimaryDnsSuffix(_) => "primary-dns-suffix",
            Self::DnsSearchList(_) => "dns-search-list",
            Self::Netbios(_) => "netbios",
            Self::InterfaceMetric(_) => "interface-metric",
            Self::Routes(_) => "routes",
            Self::DriverProperties(_) => "driver-properties",
            Self::MacAddress(_) => "mac-address",
            Self::Bindings(_) => "bindings",
            Self::NetworkCategory(_) => "network-category",
            Self::WifiConnection(_) => "wifi-connection",
            Self::Hosts(_) => "hosts",
            Self::NetworkDrives(_) => "network-drives",
            Self::DefaultPrinter(_) => "default-printer",
            Self::Proxy(_) => "proxy",
            Self::WinhttpProxy(_) => "winhttp-proxy",
            Self::ScriptBefore(_) => "script-before",
            Self::ScriptAfter(_) => "script-after",
            Self::StopPrograms(_) => "stop-programs",
            Self::StartPrograms(_) => "start-programs",
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(_) => "test",
            #[cfg(any(test, feature = "test-kinds"))]
            Self::TestUser(_) => "test-user",
        }
    }

    /// Category of the kind, which the administration mode can restrict.
    pub fn category(&self) -> Category {
        match self {
            Self::Ipv4(_)
            | Self::Ipv6(_)
            | Self::DnsSuffix(_)
            | Self::PrimaryDnsSuffix(_)
            | Self::DnsSearchList(_)
            | Self::Netbios(_)
            | Self::InterfaceMetric(_)
            | Self::Routes(_) => Category::TcpIp,
            Self::AdapterState(_)
            | Self::DriverProperties(_)
            | Self::MacAddress(_)
            | Self::Bindings(_)
            | Self::NetworkCategory(_) => Category::Adapter,
            Self::Hosts(_) => Category::Hosts,
            Self::WifiConnection(_) => Category::Wifi,
            Self::NetworkDrives(_) | Self::DefaultPrinter(_) => Category::DrivesAndPrinter,
            Self::Proxy(_) | Self::WinhttpProxy(_) => Category::Proxy,
            Self::ScriptBefore(_)
            | Self::ScriptAfter(_)
            | Self::StopPrograms(_)
            | Self::StartPrograms(_) => Category::Programs,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(_) => Category::TcpIp,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::TestUser(_) => Category::Programs,
        }
    }

    /// Process that applies settings of this kind. A kind of the user
    /// process can still [use the adapter](Self::uses_adapter) of its
    /// subprofile, as the Wi-Fi connection does. The table in
    /// `docs/architecture.md` lists the context of every kind.
    pub fn context(&self) -> Context {
        match *self {
            Self::Ipv4(_)
            | Self::Ipv6(_)
            | Self::AdapterState(_)
            | Self::DnsSuffix(_)
            | Self::PrimaryDnsSuffix(_)
            | Self::DnsSearchList(_)
            | Self::Netbios(_)
            | Self::InterfaceMetric(_)
            | Self::Routes(_)
            | Self::DriverProperties(_)
            | Self::MacAddress(_)
            | Self::Bindings(_)
            | Self::NetworkCategory(_)
            | Self::Hosts(_)
            | Self::WinhttpProxy(_) => Context::Service,
            Self::WifiConnection(_)
            | Self::NetworkDrives(_)
            | Self::DefaultPrinter(_)
            | Self::Proxy(_)
            | Self::ScriptBefore(_)
            | Self::ScriptAfter(_)
            | Self::StopPrograms(_)
            | Self::StartPrograms(_) => Context::User,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(_) => Context::Service,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::TestUser(_) => Context::User,
        }
    }

    /// Title of the step that applies the setting, shown in progress and log.
    pub fn describe(&self) -> String {
        match *self {
            Self::Ipv4(ref ipv4) => ipv4.describe(),
            Self::Ipv6(ref ipv6) => ipv6.describe(),
            Self::AdapterState(ref state) => state.describe(),
            Self::DnsSuffix(ref dns) => dns.describe(),
            Self::PrimaryDnsSuffix(ref dns) => dns.describe(),
            Self::DnsSearchList(ref dns) => dns.describe(),
            Self::Netbios(ref netbios) => netbios.describe(),
            Self::InterfaceMetric(ref metric) => metric.describe(),
            Self::Routes(ref routes) => routes.describe(),
            Self::DriverProperties(ref driver) => driver.describe(),
            Self::MacAddress(ref mac) => mac.describe(),
            Self::Bindings(ref bindings) => bindings.describe(),
            Self::NetworkCategory(ref category) => category.describe(),
            Self::WifiConnection(ref wifi) => wifi.describe(),
            Self::Hosts(ref hosts) => hosts.describe(),
            Self::NetworkDrives(ref drives) => drives.describe(),
            Self::DefaultPrinter(ref printer) => printer.describe(),
            Self::Proxy(ref proxy) => proxy.describe(),
            Self::WinhttpProxy(ref proxy) => proxy.describe(),
            Self::ScriptBefore(ref script) => script.describe(ScriptTime::Before),
            Self::ScriptAfter(ref script) => script.describe(ScriptTime::After),
            Self::StopPrograms(ref programs) => programs.describe(),
            Self::StartPrograms(ref programs) => programs.describe(),
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(ref test) | Self::TestUser(ref test) => {
                format!("{} {}", self.name(), test.value)
            }
        }
    }

    /// Whether the setting applies to the adapter of its subprofile. Those
    /// that do not concern the computer as a whole or the session of the
    /// user.
    pub fn uses_adapter(&self) -> bool {
        match *self {
            Self::Ipv4(_)
            | Self::Ipv6(_)
            | Self::AdapterState(_)
            | Self::DnsSuffix(_)
            | Self::Netbios(_)
            | Self::InterfaceMetric(_)
            | Self::Routes(_)
            | Self::DriverProperties(_)
            | Self::MacAddress(_)
            | Self::Bindings(_)
            | Self::NetworkCategory(_)
            | Self::WifiConnection(_) => true,
            Self::PrimaryDnsSuffix(_)
            | Self::DnsSearchList(_)
            | Self::Hosts(_)
            | Self::NetworkDrives(_)
            | Self::DefaultPrinter(_)
            | Self::Proxy(_)
            | Self::WinhttpProxy(_)
            | Self::ScriptBefore(_)
            | Self::ScriptAfter(_)
            | Self::StopPrograms(_)
            | Self::StartPrograms(_) => false,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(_) | Self::TestUser(_) => false,
        }
    }

    /// Errors and warnings of the content. An error makes the profile file
    /// invalid; a warning is shown and reported by the step.
    pub fn validate(&self) -> Vec<SettingIssue> {
        match *self {
            Self::Ipv4(ref ipv4) => ipv4.validate(),
            Self::Ipv6(ref ipv6) => ipv6.validate(),
            Self::DnsSuffix(ref dns) => dns.validate(),
            Self::PrimaryDnsSuffix(ref dns) => dns.validate(),
            Self::DnsSearchList(ref dns) => dns.validate(),
            Self::InterfaceMetric(ref metric) => metric.validate(),
            Self::Routes(ref routes) => routes.validate(),
            Self::DriverProperties(ref driver) => driver.validate(),
            Self::MacAddress(ref mac) => mac.validate(),
            Self::Bindings(ref bindings) => bindings.validate(),
            Self::WifiConnection(ref wifi) => wifi.validate(),
            Self::Hosts(ref hosts) => hosts.validate(),
            Self::NetworkDrives(ref drives) => drives.validate(),
            Self::DefaultPrinter(ref printer) => printer.validate(),
            Self::Proxy(ref proxy) => proxy.validate(),
            Self::WinhttpProxy(ref proxy) => proxy.validate(),
            Self::ScriptBefore(ref script) | Self::ScriptAfter(ref script) => script.validate(),
            Self::StopPrograms(ref programs) => programs.validate(),
            Self::StartPrograms(ref programs) => programs.validate(),
            Self::AdapterState(_) | Self::Netbios(_) | Self::NetworkCategory(_) => Vec::new(),
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(_) | Self::TestUser(_) => Vec::new(),
        }
    }

    /// Removes everything secret from the setting, such as passwords, and
    /// returns whether there was something. An export never contains
    /// secrets; a kind that holds one has to remove it here. No kind holds
    /// one yet: the passwords of network drives are in the credential store
    /// of the user, not in the setting. Scripts and arguments of programs
    /// are exported as they are; see `docs/workplace.md#scripts-and-programs`.
    pub fn remove_secrets(&mut self) -> bool {
        match *self {
            Self::Ipv4(_)
            | Self::Ipv6(_)
            | Self::AdapterState(_)
            | Self::DnsSuffix(_)
            | Self::PrimaryDnsSuffix(_)
            | Self::DnsSearchList(_)
            | Self::Netbios(_)
            | Self::InterfaceMetric(_)
            | Self::Routes(_)
            | Self::DriverProperties(_)
            | Self::MacAddress(_)
            | Self::Bindings(_)
            | Self::NetworkCategory(_)
            | Self::WifiConnection(_)
            | Self::Hosts(_)
            | Self::NetworkDrives(_)
            | Self::DefaultPrinter(_)
            | Self::Proxy(_)
            | Self::WinhttpProxy(_)
            | Self::ScriptBefore(_)
            | Self::ScriptAfter(_)
            | Self::StopPrograms(_)
            | Self::StartPrograms(_) => false,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(ref mut test) | Self::TestUser(ref mut test) => test.secret.take().is_some(),
        }
    }

    /// Where the step goes among the steps of its subprofile with the same
    /// delay: enabling the adapter first, then the driver and the bindings,
    /// then the other settings; disabling and restarting the adapter and the
    /// network category last.
    pub fn stage(&self) -> Stage {
        match *self {
            Self::AdapterState(ref state) => match state.action {
                AdapterAction::Enable => Stage::Prepare,
                AdapterAction::Disable | AdapterAction::Restart => Stage::Finish,
            },
            Self::DriverProperties(_) | Self::MacAddress(_) | Self::Bindings(_) => Stage::Driver,
            Self::NetworkCategory(_) => Stage::Finish,
            Self::Ipv4(_)
            | Self::Ipv6(_)
            | Self::DnsSuffix(_)
            | Self::PrimaryDnsSuffix(_)
            | Self::DnsSearchList(_)
            | Self::Netbios(_)
            | Self::InterfaceMetric(_)
            | Self::Routes(_)
            | Self::WifiConnection(_)
            | Self::Hosts(_)
            | Self::NetworkDrives(_)
            | Self::DefaultPrinter(_)
            | Self::Proxy(_)
            | Self::WinhttpProxy(_)
            | Self::ScriptBefore(_)
            | Self::ScriptAfter(_)
            | Self::StopPrograms(_)
            | Self::StartPrograms(_) => Stage::Configure,
            #[cfg(any(test, feature = "test-kinds"))]
            Self::Test(_) | Self::TestUser(_) => Stage::Configure,
        }
    }

    /// Where the step goes among all steps of the profile that have the
    /// same delay, before the order of the subprofiles counts.
    pub fn phase(&self) -> Phase {
        match *self {
            Self::ScriptBefore(_) => Phase::First,
            Self::StopPrograms(_) => Phase::Early,
            Self::StartPrograms(_) => Phase::Late,
            Self::ScriptAfter(_) => Phase::Last,
            _ => Phase::Main,
        }
    }
}

/// How serious a [`SettingIssue`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    /// The setting cannot be applied; the profile file is invalid.
    Error,
    /// The setting is applied, but probably not as meant.
    Warning,
}

/// A problem with the content of a setting, found by
/// [`SettingKind::validate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingIssue {
    /// Error or warning.
    pub severity: Severity,
    /// Text for the user.
    pub message: String,
}

impl SettingIssue {
    /// An error.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
        }
    }

    /// A warning.
    pub fn warning(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            message: message.into(),
        }
    }

    /// Whether this is an error.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

/// What [`apply_changes`] is to change, found by comparing the wanted with
/// the actual state.
pub(crate) struct Plan<C> {
    /// The changes; None if the state is as wanted.
    pub(crate) changes: Option<C>,
    /// Remarks found while comparing, such as parts that are left alone.
    pub(crate) warnings: Vec<String>,
}

/// What [`apply_changes`] reports after writing.
pub(crate) struct Written {
    /// The changes for the step message, e.g. `NetBIOS disabled`.
    pub(crate) summary: String,
    /// Remarks after writing, such as a restart that is needed.
    pub(crate) warnings: Vec<String>,
}

/// The common course of a setting that compares and writes: check the
/// setting, read the state, compare, write only what differs and report the
/// step. `noun` names what is changed in failures, e.g. `the DNS suffix`.
///
/// Errors of the setting fail the step. With nothing to change the step is
/// skipped and names the warnings; otherwise warnings turn a success into
/// [`StepStatus::Warning`](crate::activation::StepStatus::Warning).
pub(crate) fn apply_changes<S, C>(
    noun: &str,
    issues: Vec<SettingIssue>,
    read: impl FnOnce() -> Result<S, String>,
    plan: impl FnOnce(&S) -> Plan<C>,
    write: impl FnOnce(&C) -> Result<Written, String>,
) -> crate::activation::StepOutcome {
    use crate::activation::{StepOutcome, StepStatus};

    if let Some(error) = issues.iter().find(|issue| issue.is_error()) {
        return StepOutcome::failed(error.message.clone());
    }
    let mut warnings: Vec<String> = issues.into_iter().map(|issue| issue.message).collect();
    let state = match read() {
        Ok(state) => state,
        Err(error) => return StepOutcome::failed(tr!("setting.cannot-read", noun, error)),
    };
    let plan = plan(&state);
    warnings.extend(plan.warnings);
    let Some(changes) = plan.changes else {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: (!warnings.is_empty()).then(|| warnings.join("; ")),
        };
    };
    match write(&changes) {
        Err(error) => StepOutcome::failed(tr!("setting.changing-failed", noun, error)),
        Ok(written) => {
            warnings.extend(written.warnings);
            if warnings.is_empty() {
                StepOutcome {
                    status: StepStatus::Succeeded,
                    message: Some(written.summary),
                }
            } else {
                StepOutcome::warning(format!("{}; {}", written.summary, warnings.join("; ")))
            }
        }
    }
}

/// Content of the test setting kinds `test` and `test-user`.
#[cfg(any(test, feature = "test-kinds"))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestSetting {
    /// Any value.
    pub value: u32,
    /// Stands for a password: [`SettingKind::remove_secrets`] removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

#[cfg(any(test, feature = "test-kinds"))]
impl TestSetting {
    /// A test setting with the value and without secret.
    pub fn new(value: u32) -> Self {
        Self {
            value,
            secret: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_is_written_only_if_set() {
        let mut setting = Setting::new(SettingKind::Test(TestSetting::new(1)));
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"kind":"test","value":1,"apply":true}"#
        );
        setting.delay_seconds = -10;
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"kind":"test","value":1,"apply":true,"delaySeconds":-10}"#
        );
    }

    #[test]
    fn kinds_name_their_context() {
        let service = SettingKind::Test(TestSetting::new(1));
        let user = SettingKind::TestUser(TestSetting::new(2));
        assert_eq!(service.context(), Context::Service);
        assert_eq!(user.context(), Context::User);
        assert_eq!(user.name(), "test-user");
        assert_eq!(user.describe(), "test-user 2");
    }
}
