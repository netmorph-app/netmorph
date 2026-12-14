// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! IPv4 configuration of a network adapter: DHCP, static addresses and
//! default gateways, DNS and WINS servers.
//!
//! Reading needs no administrator rights, changing does. The service applies
//! the setting `ipv4` through [`AdapterIpv4`] and
//! [`netmorph_core::ipv4::apply`]. Details in
//! `docs/network.md#setting-ipv4`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::ipv4::{Ipv4Changes, Ipv4Interface, Ipv4State};

use crate::imp;

/// The configuration of the adapter that Windows restores after a restart.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<Ipv4State> {
    imp::ipv4::read(adapter)
}

/// Changes the configuration of the adapter, in the active and the
/// persistent store.
///
/// Stops at the first change that fails; the changes before it stay.
pub fn write(adapter: AdapterId, changes: &Ipv4Changes) -> io::Result<()> {
    imp::ipv4::write(adapter, changes)
}

/// The IPv4 configuration of one adapter for [`netmorph_core::ipv4::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterIpv4(pub AdapterId);

impl Ipv4Interface for AdapterIpv4 {
    fn read(&self) -> Result<Ipv4State, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, changes: &Ipv4Changes) -> Result<(), String> {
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
            write(id, &Ipv4Changes::default()).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Configures the test adapter, see `scripts/Install-TestAdapter.ps1`.
    #[cfg(windows)]
    mod test_adapter {
        use std::collections::HashSet;
        use std::net::Ipv4Addr;

        use netmorph_core::activation::StepStatus;
        use netmorph_core::capture::{CaptureStatus, new_profile};
        use netmorph_core::ipv4::{AddressEntry, Gateway, Ipv4Setting, Mode, apply};
        use netmorph_core::setting::SettingKind;

        use super::*;
        use crate::capture::LocalState;

        /// Addresses from 198.18.0.0/15, the range for network tests.
        fn ip(second: u8, last: u8) -> Ipv4Addr {
            Ipv4Addr::new(198, second, 0, last)
        }

        fn same(state: &Ipv4State, setting: &Ipv4Setting) {
            let set = |entries: &[AddressEntry]| entries.iter().copied().collect::<HashSet<_>>();
            let gateways = |entries: &[Gateway]| entries.iter().copied().collect::<HashSet<_>>();
            assert_eq!(state.dhcp, setting.address_mode == Mode::Dhcp, "DHCP");
            assert_eq!(set(&state.addresses), set(&setting.addresses), "addresses");
            assert_eq!(
                gateways(&state.gateways),
                gateways(&setting.gateways),
                "gateways"
            );
            assert_eq!(state.dns_servers, setting.dns_servers, "DNS servers");
            assert_eq!(state.wins_servers, setting.wins_servers, "WINS servers");
        }

        /// Applies the setting, checks the state and that capturing gives
        /// the setting back. The settings of the test list addresses and
        /// gateways sorted, as capturing does.
        fn applied(setting: &Ipv4Setting, adapter: AdapterId, expected: StepStatus) {
            let outcome = apply(setting, &AdapterIpv4(adapter));
            assert_eq!(outcome.status, expected, "{:?}", outcome.message);
            same(&read(adapter).unwrap(), setting);
            assert_eq!(&captured(adapter), setting, "captured");
        }

        fn captured(adapter: AdapterId) -> Ipv4Setting {
            let found: Vec<_> = crate::adapters::list()
                .unwrap()
                .into_iter()
                .filter(|candidate| candidate.id == adapter)
                .collect();
            let (profile, entries) = new_profile("test", &found, &LocalState);
            assert_eq!(
                entries[0].status,
                CaptureStatus::Captured,
                "{:?}",
                entries[0].message
            );
            let SettingKind::Ipv4(setting) = &profile.subprofiles[0].settings[0].kind else {
                panic!("not an IPv4 setting");
            };
            setting.clone()
        }

        #[test]
        fn configuration_is_changed_and_unchanged_values_are_skipped() {
            let Some((adapter, _lock)) = crate::test_adapter::find(
                "configuration_is_changed_and_unchanged_values_are_skipped",
            ) else {
                return;
            };
            // Start from DHCP, whatever an earlier run left.
            let dhcp = Ipv4Setting::default();
            let outcome = apply(&dhcp, &AdapterIpv4(adapter));
            assert_ne!(outcome.status, StepStatus::Failed, "{:?}", outcome.message);

            let mut setting = Ipv4Setting {
                address_mode: Mode::Static,
                addresses: vec![
                    AddressEntry::new(ip(18, 10), 24),
                    AddressEntry::new(ip(19, 10), 16),
                ],
                gateways: vec![Gateway {
                    address: ip(18, 1),
                    metric: Some(50),
                }],
                dns_mode: Mode::Static,
                dns_servers: vec![ip(18, 53), ip(18, 54)],
                wins_servers: vec![ip(18, 55), ip(18, 56)],
            };
            applied(&setting, adapter, StepStatus::Succeeded);
            applied(&setting, adapter, StepStatus::Skipped);

            // Another prefix length, automatic metric, other order.
            setting.addresses[1].prefix_length = 24;
            setting.gateways[0].metric = None;
            setting.gateways.push(Gateway::new(ip(19, 1)));
            setting.dns_servers.reverse();
            setting.wins_servers.truncate(1);
            applied(&setting, adapter, StepStatus::Succeeded);
            applied(&setting, adapter, StepStatus::Skipped);

            // Back to DHCP removes the static entries.
            setting = dhcp;
            applied(&setting, adapter, StepStatus::Succeeded);
            applied(&setting, adapter, StepStatus::Skipped);
        }
    }
}
