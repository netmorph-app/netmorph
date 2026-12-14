// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Enabling, disabling and restarting a network adapter.
//!
//! Needs administrator rights. The service applies the setting
//! `adapter-state` through [`AdapterDevice`] and
//! [`netmorph_core::adapter_state::apply`]. Details in
//! `docs/network.md#setting-adapter-state`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::adapter_state::{AdapterAction, AdapterControl};

use crate::imp;

/// Enables, disables or restarts the adapter. Returns once the adapter is
/// switched. Enabling an enabled or disabling a disabled adapter succeeds
/// without change.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn switch(adapter: AdapterId, action: AdapterAction) -> io::Result<()> {
    imp::adapter_state::switch(adapter, action)
}

/// One adapter for [`netmorph_core::adapter_state::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterDevice(pub AdapterId);

impl AdapterDevice {
    fn switch(&self, action: AdapterAction) -> Result<(), String> {
        switch(self.0, action).map_err(|error| error.to_string())
    }
}

impl AdapterControl for AdapterDevice {
    fn enable(&self) -> Result<(), String> {
        self.switch(AdapterAction::Enable)
    }

    fn disable(&self) -> Result<(), String> {
        self.switch(AdapterAction::Disable)
    }

    fn restart(&self) -> Result<(), String> {
        self.switch(AdapterAction::Restart)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let id = "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap();
        assert_eq!(
            switch(id, AdapterAction::Restart).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Switches the test adapter, see `scripts/Install-TestAdapter.ps1`,
    /// and leaves it enabled.
    #[test]
    #[cfg(windows)]
    fn test_adapter_is_disabled_enabled_and_restarted() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::adapter::{AdapterStatus, NetworkAdapter};
        use netmorph_core::adapter_state::{AdapterStateSetting, apply};

        let Some((id, _lock)) =
            crate::test_adapter::find("test_adapter_is_disabled_enabled_and_restarted")
        else {
            return;
        };
        let current = || -> NetworkAdapter {
            crate::adapters::list()
                .unwrap()
                .into_iter()
                .find(|adapter| adapter.id == id)
                .expect("the test adapter is listed")
        };
        let step = |action| {
            let outcome = apply(
                &AdapterStateSetting::new(action),
                &current(),
                &AdapterDevice(id),
            );
            (outcome.status, outcome.message.unwrap_or_default())
        };
        // Start enabled, whatever an earlier run left.
        assert_ne!(step(AdapterAction::Enable).0, StepStatus::Failed);

        assert_eq!(
            step(AdapterAction::Disable),
            (StepStatus::Succeeded, "disabled".to_owned())
        );
        assert_eq!(current().status, AdapterStatus::Disabled);
        assert_eq!(step(AdapterAction::Disable).0, StepStatus::Skipped);

        assert_eq!(
            step(AdapterAction::Enable),
            (StepStatus::Succeeded, "enabled".to_owned())
        );
        assert_ne!(current().status, AdapterStatus::Disabled);
        assert_eq!(step(AdapterAction::Enable).0, StepStatus::Skipped);
        // The IPv4 configuration is readable right after enabling.
        crate::ipv4::read(id).unwrap();

        assert_eq!(
            step(AdapterAction::Restart),
            (StepStatus::Succeeded, "restarted".to_owned())
        );
        assert_eq!(
            step(AdapterAction::Restart),
            (StepStatus::Succeeded, "restarted".to_owned())
        );
        assert_ne!(current().status, AdapterStatus::Disabled);
        crate::ipv4::read(id).unwrap();
    }
}
