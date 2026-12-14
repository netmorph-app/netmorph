// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The own MAC address of an adapter.
//!
//! Reading needs no administrator rights, writing does. The service applies
//! the setting `mac-address` through [`AdapterMacAddress`]. Details in
//! `docs/network.md#setting-mac-address`.

use std::io;

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::adapter_state::AdapterAction;
use netmorph_core::mac_address::{MacAddressInterface, MacAddressState};

use crate::imp;

/// The own, the current and the hardware address of the adapter.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<MacAddressState> {
    imp::mac_address::read(adapter)
}

/// Writes the own address, or deletes it for None, without restarting the
/// adapter.
pub fn write(adapter: AdapterId, address: Option<MacAddress>) -> io::Result<()> {
    imp::mac_address::write(adapter, address)
}

/// The MAC address of one adapter for [`netmorph_core::mac_address::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterMacAddress(pub AdapterId);

impl MacAddressInterface for AdapterMacAddress {
    fn read(&self) -> Result<MacAddressState, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, address: Option<MacAddress>) -> Result<(), String> {
        write(self.0, address).map_err(|error| error.to_string())
    }

    fn restart(&self) -> Result<(), String> {
        crate::adapter_state::switch(self.0, AdapterAction::Restart)
            .map_err(|error| error.to_string())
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
    #[test]
    #[cfg(windows)]
    fn own_address_is_set_and_reset() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::mac_address::{MacAddressSetting, apply};

        let Some((adapter, _lock)) =
            crate::test_adapter::find("mac_address::own_address_is_set_and_reset")
        else {
            return;
        };
        let interface = AdapterMacAddress(adapter);
        let hardware = MacAddressSetting::default();
        assert_ne!(apply(&hardware, &interface).status, StepStatus::Failed);
        let before = read(adapter).unwrap();
        assert_eq!(before.configured, None);
        assert_eq!(before.current, before.hardware);

        let own: MacAddress = "02-6E-6D-00-00-01".parse().unwrap();
        let setting = MacAddressSetting::new(Some(own));
        let outcome = apply(&setting, &interface);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        let state = read(adapter).unwrap();
        assert_eq!(state.configured.as_deref(), Some("026E6D000001"));
        assert_eq!(state.current, Some(own));
        assert_eq!(state.hardware, before.hardware);
        assert_eq!(apply(&setting, &interface).status, StepStatus::Skipped);

        let outcome = apply(&hardware, &interface);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        assert_eq!(read(adapter).unwrap(), before);
        assert_eq!(apply(&hardware, &interface).status, StepStatus::Skipped);
        crate::test_adapter::wait_for_interfaces(adapter);
    }
}
