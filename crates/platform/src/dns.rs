// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! DNS suffixes and DNS registration: the connection-specific suffix and
//! the registration of an adapter, the primary suffix and the search list
//! of the computer.
//!
//! Reading needs no administrator rights, changing does. The service
//! applies the settings `dns-suffix`, `primary-dns-suffix` and
//! `dns-search-list` through [`AdapterDnsSuffix`] and [`ComputerDns`].
//! Details in `docs/network.md#setting-types`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::dns::{
    DnsSuffixChanges, DnsSuffixInterface, DnsSuffixState, SystemDns, SystemDnsState,
};

use crate::imp;

/// The suffix and the registration of the adapter.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read_suffix(adapter: AdapterId) -> io::Result<DnsSuffixState> {
    imp::dns::read_suffix(adapter)
}

/// Changes the suffix and the registration of the adapter.
pub fn write_suffix(adapter: AdapterId, changes: &DnsSuffixChanges) -> io::Result<()> {
    imp::dns::write_suffix(adapter, changes)
}

/// The primary suffix, the search list and the domain of the computer.
pub fn read_system() -> io::Result<SystemDnsState> {
    imp::dns::read_system()
}

/// Sets the primary DNS suffix of the computer; empty removes it.
pub fn set_primary_suffix(suffix: &str) -> io::Result<()> {
    imp::dns::set_primary_suffix(suffix)
}

/// Sets the DNS search list of the computer; empty leaves it to the
/// suffixes.
pub fn set_search_list(suffixes: &[String]) -> io::Result<()> {
    imp::dns::set_search_list(suffixes)
}

/// The DNS suffix of one adapter for [`netmorph_core::dns::apply_suffix`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterDnsSuffix(pub AdapterId);

impl DnsSuffixInterface for AdapterDnsSuffix {
    fn read(&self) -> Result<DnsSuffixState, String> {
        read_suffix(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, changes: &DnsSuffixChanges) -> Result<(), String> {
        write_suffix(self.0, changes).map_err(|error| error.to_string())
    }
}

/// The DNS settings of this computer for
/// [`netmorph_core::dns::apply_primary_suffix`] and
/// [`netmorph_core::dns::apply_search_list`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComputerDns;

impl SystemDns for ComputerDns {
    fn read(&self) -> Result<SystemDnsState, String> {
        read_system().map_err(|error| error.to_string())
    }

    fn set_primary_suffix(&self, suffix: &str) -> Result<(), String> {
        set_primary_suffix(suffix).map_err(|error| error.to_string())
    }

    fn set_search_list(&self, suffixes: &[String]) -> Result<(), String> {
        set_search_list(suffixes).map_err(|error| error.to_string())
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
            read_suffix(id).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            read_system().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Reading needs no rights and changes nothing.
    #[test]
    #[cfg(windows)]
    fn settings_of_the_computer_are_read() {
        let state = read_system().unwrap();
        for suffix in &state.search_list {
            assert!(!suffix.is_empty());
        }
    }

    /// Sets the search list of this computer and the primary suffix it
    /// already has, and restores the list. It changes name resolution of
    /// the computer for a moment, so it runs only with
    /// `NETMORPH_TEST_SYSTEM_DNS=1`.
    #[test]
    #[cfg(windows)]
    fn settings_of_the_computer_are_written() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::dns::{
            DnsSearchListSetting, PrimaryDnsSuffixSetting, apply_primary_suffix, apply_search_list,
        };

        let test = "dns::settings_of_the_computer_are_written";
        if std::env::var_os("NETMORPH_TEST_SYSTEM_DNS").is_none_or(|value| value != "1") {
            eprintln!("{test}: skipped, set NETMORPH_TEST_SYSTEM_DNS=1 to run it");
            return;
        }
        if !crate::security::is_elevated_admin().unwrap() {
            eprintln!("{test}: skipped, needs administrator rights");
            return;
        }
        let before = read_system().unwrap();
        let primary = PrimaryDnsSuffixSetting {
            suffix: before.primary_suffix.clone(),
        };
        let outcome = apply_primary_suffix(&primary, &ComputerDns);
        assert_eq!(outcome.status, StepStatus::Skipped, "{:?}", outcome.message);

        let list = DnsSearchListSetting {
            suffixes: vec!["netmorph-test.invalid".to_owned(), "example".to_owned()],
        };
        let outcome = apply_search_list(&list, &ComputerDns);
        let after = read_system();
        // Restore before checking.
        set_search_list(&before.search_list).unwrap();
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        assert_eq!(after.unwrap().search_list, list.suffixes);
        assert_eq!(read_system().unwrap().search_list, before.search_list);
    }

    /// Changes the test adapter, see `scripts/Install-TestAdapter.ps1`.
    #[test]
    #[cfg(windows)]
    fn suffix_of_the_adapter_is_changed_and_unchanged_values_are_skipped() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::dns::{DnsSuffixSetting, apply_suffix};

        let Some((adapter, _lock)) = crate::test_adapter::find(
            "dns::suffix_of_the_adapter_is_changed_and_unchanged_values_are_skipped",
        ) else {
            return;
        };
        let interface = AdapterDnsSuffix(adapter);
        let default = DnsSuffixSetting::default();
        let outcome = apply_suffix(&default, &interface);
        assert_ne!(outcome.status, StepStatus::Failed, "{:?}", outcome.message);
        let setting = DnsSuffixSetting {
            suffix: "netmorph-test.invalid".to_owned(),
            register_addresses: false,
            use_suffix_when_registering: true,
        };
        for (setting, expected) in [
            (&setting, StepStatus::Warning),
            (&setting, StepStatus::Skipped),
            (&default, StepStatus::Succeeded),
            (&default, StepStatus::Skipped),
        ] {
            let outcome = apply_suffix(setting, &interface);
            assert_eq!(outcome.status, expected, "{:?}", outcome.message);
            let state = read_suffix(adapter).unwrap();
            assert_eq!(
                DnsSuffixSetting::from_state(&state).unwrap().0,
                *setting,
                "read back"
            );
        }
    }
}
