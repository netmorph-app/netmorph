// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! NetBIOS over TCP/IP of an adapter.
//!
//! Reading needs no administrator rights, changing does. The service
//! applies the setting `netbios` through [`AdapterNetbios`]. Details in
//! `docs/network.md#setting-netbios`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::netbios::{NetbiosInterface, NetbiosMode};

use crate::imp;

/// Whether the adapter uses NetBIOS over TCP/IP.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<NetbiosMode> {
    imp::netbios::read(adapter)
}

/// Sets NetBIOS over TCP/IP. Returns whether Windows needs a restart.
pub fn write(adapter: AdapterId, mode: NetbiosMode) -> io::Result<bool> {
    imp::netbios::write(adapter, mode)
}

/// NetBIOS of one adapter for [`netmorph_core::netbios::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterNetbios(pub AdapterId);

impl NetbiosInterface for AdapterNetbios {
    fn read(&self) -> Result<NetbiosMode, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, mode: NetbiosMode) -> Result<bool, String> {
        write(self.0, mode).map_err(|error| error.to_string())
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
    fn mode_is_changed_and_an_unchanged_one_is_skipped() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::netbios::{NetbiosSetting, apply};

        let Some((adapter, _lock)) =
            crate::test_adapter::find("netbios::mode_is_changed_and_an_unchanged_one_is_skipped")
        else {
            return;
        };
        let interface = AdapterNetbios(adapter);
        let default = NetbiosSetting::new(NetbiosMode::Default);
        let outcome = apply(&default, &interface);
        assert_ne!(outcome.status, StepStatus::Failed, "{:?}", outcome.message);
        for mode in [
            NetbiosMode::Disabled,
            NetbiosMode::Enabled,
            NetbiosMode::Default,
        ] {
            let setting = NetbiosSetting::new(mode);
            let outcome = apply(&setting, &interface);
            assert_eq!(
                outcome.status,
                StepStatus::Succeeded,
                "{:?}",
                outcome.message
            );
            assert_eq!(read(adapter).unwrap(), mode);
            assert_eq!(apply(&setting, &interface).status, StepStatus::Skipped);
        }
    }
}
