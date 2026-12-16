// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Handler of the settings that run in the service.

use std::sync::{Mutex, PoisonError};

use netmorph_core::activation::{SettingHandler, StepOutcome, StepStatus};
use netmorph_core::adapter::{AdapterReference, apply_to_adapter, apply_to_present_adapter};
use netmorph_core::routes::{RouteLedger, RoutesSetting};
use netmorph_core::setting::SettingKind;
use netmorph_core::{
    adapter_state, bindings, dns, driver, hosts, interface_metric, ipv4, ipv6, mac_address,
    netbios, network_category, routes,
};
use netmorph_i18n::tr;
use netmorph_platform::adapter_state::AdapterDevice;
use netmorph_platform::adapters;
use netmorph_platform::bindings::AdapterBindings;
use netmorph_platform::dns::{AdapterDnsSuffix, ComputerDns};
use netmorph_platform::driver::AdapterDriver;
use netmorph_platform::hosts::ComputerHosts;
use netmorph_platform::interface_metric::AdapterInterfaceMetric;
use netmorph_platform::ipv4::AdapterIpv4;
use netmorph_platform::ipv6::AdapterIpv6;
use netmorph_platform::mac_address::AdapterMacAddress;
use netmorph_platform::netbios::AdapterNetbios;
use netmorph_platform::network_category::AdapterNetworkCategory;
use netmorph_platform::proxy::apply_winhttp;
use netmorph_platform::routes::{AdapterRoutes, ledger_path};

/// Applies the settings of [`Context::Service`] in this build.
///
/// Every setting kind of the service gets an arm here. The engine never
/// passes settings of the user context.
///
/// [`Context::Service`]: netmorph_core::setting::Context::Service
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemSettings;

impl SettingHandler for SystemSettings {
    async fn apply(
        &self,
        setting: &SettingKind,
        adapter: Option<&AdapterReference>,
    ) -> StepOutcome {
        match setting {
            SettingKind::Ipv4(setting) => {
                let setting = setting.clone();
                on_adapter(adapter, move |found| {
                    ipv4::apply(&setting, &AdapterIpv4(found.id))
                })
                .await
            }
            SettingKind::Ipv6(setting) => {
                let setting = setting.clone();
                on_adapter(adapter, move |found| {
                    ipv6::apply(&setting, &AdapterIpv6(found.id))
                })
                .await
            }
            SettingKind::DnsSuffix(setting) => {
                let setting = setting.clone();
                on_adapter(adapter, move |found| {
                    dns::apply_suffix(&setting, &AdapterDnsSuffix(found.id))
                })
                .await
            }
            SettingKind::Netbios(setting) => {
                let setting = *setting;
                on_adapter(adapter, move |found| {
                    netbios::apply(&setting, &AdapterNetbios(found.id))
                })
                .await
            }
            SettingKind::InterfaceMetric(setting) => {
                let setting = *setting;
                on_adapter(adapter, move |found| {
                    interface_metric::apply(&setting, &AdapterInterfaceMetric(found.id))
                })
                .await
            }
            SettingKind::Routes(setting) => {
                let setting = setting.clone();
                on_adapter(adapter, move |found| apply_routes(&setting, found.id)).await
            }
            SettingKind::DriverProperties(setting) => {
                let setting = setting.clone();
                on_adapter(adapter, move |found| {
                    driver::apply(&setting, &AdapterDriver(found.id))
                })
                .await
            }
            SettingKind::MacAddress(setting) => {
                let setting = *setting;
                on_adapter(adapter, move |found| {
                    mac_address::apply(&setting, &AdapterMacAddress(found.id))
                })
                .await
            }
            SettingKind::Bindings(setting) => {
                let setting = setting.clone();
                on_adapter(adapter, move |found| {
                    bindings::apply(&setting, &AdapterBindings(found.id))
                })
                .await
            }
            SettingKind::NetworkCategory(setting) => {
                let setting = *setting;
                on_adapter(adapter, move |found| {
                    network_category::apply(&setting, &AdapterNetworkCategory(found.id))
                })
                .await
            }
            SettingKind::PrimaryDnsSuffix(setting) => {
                let setting = setting.clone();
                blocking(move || dns::apply_primary_suffix(&setting, &ComputerDns)).await
            }
            SettingKind::DnsSearchList(setting) => {
                let setting = setting.clone();
                blocking(move || dns::apply_search_list(&setting, &ComputerDns)).await
            }
            SettingKind::Hosts(setting) => {
                let setting = setting.clone();
                blocking(move || {
                    let _lock = HOSTS.lock().unwrap_or_else(PoisonError::into_inner);
                    hosts::apply(&setting, &ComputerHosts)
                })
                .await
            }
            SettingKind::WinhttpProxy(setting) => {
                let setting = setting.clone();
                blocking(move || apply_winhttp(&setting)).await
            }
            SettingKind::AdapterState(setting) => {
                let setting = *setting;
                let adapter = adapter.cloned();
                blocking(move || {
                    let adapters = adapters::list().map_err(|error| error.to_string());
                    apply_to_present_adapter(adapter.as_ref(), adapters, |found| {
                        adapter_state::apply(&setting, found, &AdapterDevice(found.id))
                    })
                })
                .await
            }
            // Kinds that exist only in tests of the workspace.
            #[allow(unreachable_patterns)]
            other => StepOutcome::failed(tr!(
                "service.the-service-has-no-handler",
                kind = other.name()
            )),
        }
    }
}

/// Applies a setting to the adapter of its subprofile on a thread for
/// blocking work, see [`apply_to_adapter`].
async fn on_adapter(
    adapter: Option<&AdapterReference>,
    apply: impl FnOnce(&netmorph_core::adapter::NetworkAdapter) -> StepOutcome + Send + 'static,
) -> StepOutcome {
    let adapter = adapter.cloned();
    blocking(move || {
        let adapters = adapters::list().map_err(|error| error.to_string());
        apply_to_adapter(adapter.as_ref(), adapters, apply)
    })
    .await
}

/// Held while the hosts file is read, changed and written, so that two
/// activations do not overwrite each other.
static HOSTS: Mutex<()> = Mutex::new(());

/// Held while the ledger of the routes is read, changed and written.
static LEDGER: Mutex<()> = Mutex::new(());

/// Applies the routes with the ledger of the routes netmorph created, which
/// is saved afterwards also if the step failed half-way.
fn apply_routes(
    setting: &RoutesSetting,
    adapter: netmorph_core::adapter::AdapterId,
) -> StepOutcome {
    let _lock = LEDGER.lock().unwrap_or_else(PoisonError::into_inner);
    let path = match ledger_path() {
        Ok(path) => path,
        Err(error) => return StepOutcome::failed(tr!("service.no-file-for-the-routes", error)),
    };
    let mut ledger = match RouteLedger::load(&path) {
        Ok(ledger) => ledger,
        Err(error) => {
            return StepOutcome::failed(tr!(
                "service.cannot-read-the-routes-netmorph",
                path = path.display(),
                error
            ));
        }
    };
    let before = ledger.clone();
    let mut outcome = routes::apply(setting, adapter, &AdapterRoutes(adapter), &mut ledger);
    if ledger != before
        && let Err(error) = ledger.save(&path)
    {
        let remark = tr!(
            "service.cannot-save-the-routes-netmorph",
            path = path.display(),
            error
        );
        outcome.message = Some(match outcome.message {
            Some(message) => format!("{message}; {remark}"),
            None => remark,
        });
        if outcome.status != StepStatus::Failed {
            outcome.status = StepStatus::Warning;
        }
    }
    outcome
}

/// Runs a step that calls the system on a thread for blocking work, so that
/// the IPC of other connections goes on. A panic goes on to the caller,
/// which turns it into a failed step.
async fn blocking(step: impl FnOnce() -> StepOutcome + Send + 'static) -> StepOutcome {
    match tokio::task::spawn_blocking(netmorph_i18n::inherit(step)).await {
        Ok(outcome) => outcome,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => StepOutcome::failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use netmorph_core::bindings::BindingsSetting;
    use netmorph_core::dns::DnsSuffixSetting;
    use netmorph_core::driver::DriverPropertiesSetting;
    use netmorph_core::interface_metric::InterfaceMetricSetting;
    use netmorph_core::ipv4::Ipv4Setting;
    use netmorph_core::ipv6::Ipv6Setting;
    use netmorph_core::mac_address::MacAddressSetting;
    use netmorph_core::netbios::NetbiosSetting;
    use netmorph_core::network_category::NetworkCategorySetting;

    use super::*;

    #[tokio::test]
    async fn adapter_settings_need_an_adapter() {
        for setting in [
            SettingKind::Ipv4(Ipv4Setting::default()),
            SettingKind::Ipv6(Ipv6Setting::default()),
            SettingKind::DnsSuffix(DnsSuffixSetting::default()),
            SettingKind::Netbios(NetbiosSetting::default()),
            SettingKind::InterfaceMetric(InterfaceMetricSetting::default()),
            SettingKind::Routes(RoutesSetting::default()),
            SettingKind::DriverProperties(DriverPropertiesSetting::default()),
            SettingKind::MacAddress(MacAddressSetting::default()),
            SettingKind::Bindings(BindingsSetting::default()),
            SettingKind::NetworkCategory(NetworkCategorySetting::default()),
        ] {
            let outcome = SystemSettings.apply(&setting, None).await;
            assert_eq!(
                outcome,
                StepOutcome::failed("the subprofile has no network adapter")
            );
        }
    }

    /// Switches the test adapter of `scripts/Install-TestAdapter.ps1` to
    /// DHCP and automatic IPv6 and sets the further TCP/IP settings, the
    /// hardware MAC address and the bindings, as the tests in
    /// netmorph-platform leave it.
    #[tokio::test]
    #[cfg(windows)]
    async fn ip_settings_are_applied_to_the_adapter_of_the_subprofile() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::adapter::FixedAdapter;

        let test = "ip_settings_are_applied_to_the_adapter_of_the_subprofile";
        if !netmorph_platform::security::is_elevated_admin().unwrap() {
            eprintln!("{test}: skipped, needs administrator rights");
            return;
        }
        let Some(adapter) = adapters::list()
            .unwrap()
            .into_iter()
            .find(|adapter| adapter.name == "netmorph-test")
        else {
            eprintln!("{test}: skipped, no adapter 'netmorph-test'");
            return;
        };
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapter));
        for setting in [
            SettingKind::Ipv4(Ipv4Setting::default()),
            SettingKind::Ipv6(Ipv6Setting::default()),
            SettingKind::DnsSuffix(DnsSuffixSetting::default()),
            SettingKind::Netbios(NetbiosSetting::default()),
            // The metric the test adapter keeps, see the script.
            SettingKind::InterfaceMetric(InterfaceMetricSetting { metric: Some(5000) }),
            SettingKind::Routes(RoutesSetting::default()),
            SettingKind::MacAddress(MacAddressSetting::default()),
            SettingKind::Bindings(BindingsSetting {
                bindings: vec![bindings::BindingValue::new("ms_lltdio", true)],
            }),
        ] {
            let first = SystemSettings.apply(&setting, Some(&reference)).await;
            assert_ne!(first.status, StepStatus::Failed, "{:?}", first.message);
            let second = SystemSettings.apply(&setting, Some(&reference)).await;
            assert_eq!(second.status, StepStatus::Skipped, "{setting:?}");
            assert_eq!(second.message.as_deref(), Some("netmorph-test"));
        }
    }

    /// Enables the test adapter, which is enabled: changes nothing, so that
    /// it can run next to the test above.
    #[tokio::test]
    #[cfg(windows)]
    async fn adapter_state_reaches_the_adapter_of_the_subprofile() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::adapter::FixedAdapter;
        use netmorph_core::adapter_state::{AdapterAction, AdapterStateSetting};

        let test = "adapter_state_reaches_the_adapter_of_the_subprofile";
        let Some(adapter) = adapters::list()
            .unwrap()
            .into_iter()
            .find(|adapter| adapter.name == "netmorph-test")
        else {
            eprintln!("{test}: skipped, no adapter 'netmorph-test'");
            return;
        };
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapter));
        let setting = SettingKind::AdapterState(AdapterStateSetting::new(AdapterAction::Enable));
        let outcome = SystemSettings.apply(&setting, Some(&reference)).await;
        assert_eq!(
            outcome,
            StepOutcome {
                status: StepStatus::Skipped,
                message: Some("netmorph-test: already enabled".to_owned()),
            }
        );
    }
}
