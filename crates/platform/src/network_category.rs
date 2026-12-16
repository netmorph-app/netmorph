// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The category of the networks at an adapter.
//!
//! Reading needs no administrator rights, changing does. The service
//! applies the setting `network-category` through [`AdapterNetworkCategory`],
//! which waits up to [`WAIT`] for a network and for Windows to finish
//! identifying it. Details in
//! `docs/network.md#setting-network-category`.

use std::io;
use std::time::{Duration, Instant};

use netmorph_core::adapter::AdapterId;
use netmorph_core::network_category::{NetworkCategory, NetworkCategoryInterface, NetworkProfile};
use netmorph_i18n::tr;

use crate::imp;

/// How long a step waits for a network at the adapter and for Windows to
/// accept the category. Windows takes about a minute to give up identifying
/// a network without gateway.
pub const WAIT: Duration = Duration::from_secs(90);

/// Pause between two tries.
const PAUSE: Duration = Duration::from_millis(500);

/// The networks Windows identified at the adapter, none if it is not
/// connected.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<Vec<NetworkProfile>> {
    imp::network_category::read(adapter)
}

/// Gives every network of the adapter the category, once.
pub fn write(adapter: AdapterId, category: NetworkCategory) -> io::Result<()> {
    imp::network_category::write(adapter, category)
}

/// The networks of one adapter for
/// [`netmorph_core::network_category::apply`], with waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterNetworkCategory(pub AdapterId);

impl NetworkCategoryInterface for AdapterNetworkCategory {
    fn networks(&self) -> Result<Vec<NetworkProfile>, String> {
        let deadline = Instant::now() + WAIT;
        loop {
            let networks = read(self.0).map_err(|error| error.to_string())?;
            if !networks.is_empty() || Instant::now() >= deadline {
                return Ok(networks);
            }
            std::thread::sleep(PAUSE);
        }
    }

    fn write(&self, category: NetworkCategory) -> Result<(), String> {
        // While Windows identifies the network it refuses the change.
        let deadline = Instant::now() + WAIT;
        loop {
            match write(self.0, category) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                    return Err(error.to_string());
                }
                Err(error) if Instant::now() >= deadline => {
                    return Err(tr!(
                        "network-category.windows-is-probably-still-identifying",
                        error
                    ));
                }
                Err(_) => std::thread::sleep(PAUSE),
            }
        }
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
    }

    /// Changes the test adapter, see `scripts/Install-TestAdapter.ps1`.
    /// Windows identifies its network a while after the adapter started;
    /// until then the test is skipped.
    #[test]
    #[cfg(windows)]
    fn category_is_set_and_restored() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::network_category::{NetworkCategorySetting, ProfileCategory, apply};

        let name = "network_category::category_is_set_and_restored";
        let Some((adapter, _lock)) = crate::test_adapter::find(name) else {
            return;
        };
        let networks = read(adapter).unwrap();
        let Some(network) = networks.first() else {
            eprintln!("{name}: skipped, the test adapter has no network");
            return;
        };
        let before = match network.category {
            ProfileCategory::Private => NetworkCategory::Private,
            ProfileCategory::Public => NetworkCategory::Public,
            ProfileCategory::Domain => panic!("the test adapter is in a domain network"),
        };
        let other = match before {
            NetworkCategory::Private => NetworkCategory::Public,
            NetworkCategory::Public => NetworkCategory::Private,
        };
        if write(adapter, before).is_err() {
            eprintln!("{name}: skipped, Windows is still identifying the network");
            return;
        }
        let interface = AdapterNetworkCategory(adapter);
        let outcome = apply(&NetworkCategorySetting::new(other), &interface);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        assert_eq!(
            apply(&NetworkCategorySetting::new(other), &interface).status,
            StepStatus::Skipped
        );
        let outcome = apply(&NetworkCategorySetting::new(before), &interface);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
    }
}
