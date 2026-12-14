// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! IPv6 configuration of a network adapter: DHCPv6 and router discovery,
//! static addresses and default gateways, DNS servers.
//!
//! Reading needs no administrator rights, changing does. The service applies
//! the setting `ipv6` through [`AdapterIpv6`] and
//! [`netmorph_core::ipv6::apply`]. Details in
//! `docs/network.md#setting-ipv6`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::ipv6::{Ipv6Changes, Ipv6Interface, Ipv6State};

use crate::imp;

/// The configuration of the adapter that Windows restores after a restart.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<Ipv6State> {
    imp::ipv6::read(adapter)
}

/// Changes the configuration of the adapter, in the active and the
/// persistent store.
///
/// Stops at the first change that fails; the changes before it stay.
pub fn write(adapter: AdapterId, changes: &Ipv6Changes) -> io::Result<()> {
    imp::ipv6::write(adapter, changes)
}

/// The IPv6 configuration of one adapter for [`netmorph_core::ipv6::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterIpv6(pub AdapterId);

impl Ipv6Interface for AdapterIpv6 {
    fn read(&self) -> Result<Ipv6State, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, changes: &Ipv6Changes) -> Result<(), String> {
        write(self.0, changes).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let id = "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap();
        assert_eq!(read(id).unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            write(id, &Ipv6Changes::default()).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Configures the test adapter, see `scripts/Install-TestAdapter.ps1`.
    #[cfg(windows)]
    mod test_adapter {
        use std::collections::HashSet;
        use std::net::Ipv6Addr;

        use netmorph_core::activation::StepStatus;
        use netmorph_core::adapter::{AdapterReference, FixedAdapter};
        use netmorph_core::capture::{CaptureStatus, capture_setting};
        use netmorph_core::ipv6::{AddressEntry, Gateway, Ipv6Setting, Mode, apply};
        use netmorph_core::setting::SettingKind;

        use super::*;
        use crate::capture::LocalState;

        /// Addresses from 2001:2::/48, the range for network tests.
        fn ip(last: u16) -> Ipv6Addr {
            Ipv6Addr::new(0x2001, 2, 0, 0, 0, 0, 0, last)
        }

        fn link_local(last: u16) -> Ipv6Addr {
            Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, last)
        }

        fn same(state: &Ipv6State, setting: &Ipv6Setting) {
            let set = |entries: &[AddressEntry]| entries.iter().copied().collect::<HashSet<_>>();
            let gateways = |entries: &[Gateway]| entries.iter().copied().collect::<HashSet<_>>();
            let automatic = setting.address_mode == Mode::Automatic;
            assert_eq!(state.dhcp, automatic, "DHCPv6");
            assert_eq!(state.router_discovery, automatic, "router discovery");
            assert_eq!(set(&state.addresses), set(&setting.addresses), "addresses");
            assert_eq!(
                gateways(&state.gateways),
                gateways(&setting.gateways),
                "gateways"
            );
            assert_eq!(state.dns_servers, setting.dns_servers, "DNS servers");
        }

        /// Applies the setting, checks the state and that capturing gives
        /// the setting back. The settings of the test list addresses and
        /// gateways sorted, as capturing does.
        fn applied(setting: &Ipv6Setting, adapter: AdapterId, expected: StepStatus) {
            let outcome = apply(setting, &AdapterIpv6(adapter));
            assert_eq!(outcome.status, expected, "{:?}", outcome.message);
            same(&read(adapter).unwrap(), setting);
            assert_eq!(&captured(adapter), setting, "captured");
        }

        /// Restarts the adapter, which loads the persistent configuration
        /// again, and checks that it still has the setting.
        fn restarted(setting: &Ipv6Setting, adapter: AdapterId) {
            crate::test_adapter::restart(adapter);
            same(&read(adapter).unwrap(), setting);
        }

        fn captured(adapter: AdapterId) -> Ipv6Setting {
            let found = crate::adapters::list()
                .unwrap()
                .into_iter()
                .find(|candidate| candidate.id == adapter)
                .unwrap();
            let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&found));
            let capture = capture_setting(
                &SettingKind::Ipv6(Ipv6Setting::default()),
                Some(&reference),
                &LocalState,
            );
            assert_eq!(
                capture.status,
                CaptureStatus::Captured,
                "{:?}",
                capture.message
            );
            let Some(SettingKind::Ipv6(setting)) = capture.kind else {
                panic!("not an IPv6 setting");
            };
            setting
        }

        #[test]
        fn configuration_is_changed_and_unchanged_values_are_skipped() {
            let Some((adapter, _lock)) = crate::test_adapter::find(
                "ipv6::configuration_is_changed_and_unchanged_values_are_skipped",
            ) else {
                return;
            };
            // Start from automatic, whatever an earlier run left.
            let automatic = Ipv6Setting::default();
            let outcome = apply(&automatic, &AdapterIpv6(adapter));
            assert_ne!(outcome.status, StepStatus::Failed, "{:?}", outcome.message);

            let mut setting = Ipv6Setting {
                address_mode: Mode::Static,
                addresses: vec![
                    AddressEntry::new(ip(0x10), 64),
                    AddressEntry::new(link_local(0x10), 64),
                ],
                gateways: vec![Gateway {
                    address: link_local(1),
                    metric: Some(50),
                }],
                dns_mode: Mode::Static,
                dns_servers: vec![ip(0x53), ip(0x54)],
            };
            applied(&setting, adapter, StepStatus::Succeeded);
            applied(&setting, adapter, StepStatus::Skipped);
            restarted(&setting, adapter);

            // Another prefix length, automatic metric, other order.
            setting.addresses[0].prefix_length = 48;
            setting.gateways[0].metric = None;
            setting.gateways.insert(0, Gateway::new(ip(1)));
            setting.dns_servers.reverse();
            applied(&setting, adapter, StepStatus::Succeeded);
            applied(&setting, adapter, StepStatus::Skipped);

            // Back to automatic removes the static entries.
            setting = automatic;
            applied(&setting, adapter, StepStatus::Succeeded);
            applied(&setting, adapter, StepStatus::Skipped);
            restarted(&setting, adapter);
        }
    }
}
