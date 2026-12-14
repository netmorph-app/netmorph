// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Protocols and services bound to an adapter.
//!
//! Reading needs no administrator rights, switching does. The service
//! applies the setting `bindings` through [`AdapterBindings`]. Details in
//! `docs/network.md#setting-bindings`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::bindings::{Binding, BindingsInterface};

use crate::imp;

/// The bindings of the adapter; with `hidden` also those of components
/// Windows hides, such as filter drivers.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId, hidden: bool) -> io::Result<Vec<Binding>> {
    imp::bindings::read(adapter, hidden)
}

/// Binds or unbinds a component, e.g. `ms_tcpip6`.
pub fn set(adapter: AdapterId, component: &str, enabled: bool) -> io::Result<()> {
    imp::bindings::set(adapter, component, enabled)
}

/// The bindings of one adapter for [`netmorph_core::bindings::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterBindings(pub AdapterId);

impl BindingsInterface for AdapterBindings {
    fn read(&self) -> Result<Vec<Binding>, String> {
        read(self.0, true).map_err(|error| error.to_string())
    }

    fn set(&self, component: &str, enabled: bool) -> Result<(), String> {
        set(self.0, component, enabled).map_err(|error| error.to_string())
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
            read(id, false).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Changes the test adapter, see `scripts/Install-TestAdapter.ps1`.
    #[test]
    #[cfg(windows)]
    fn a_binding_is_switched_off_and_on() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::bindings::{BindingValue, BindingsSetting, apply, find};

        let Some((adapter, _lock)) =
            crate::test_adapter::find("bindings::a_binding_is_switched_off_and_on")
        else {
            return;
        };
        // The link-layer topology discovery mapper is bound by default and
        // unused at the loopback adapter.
        const COMPONENT: &str = "ms_lltdio";
        let shown = read(adapter, false).unwrap();
        assert!(find(&shown, "ms_tcpip").is_some(), "{shown:?}");
        assert!(
            read(adapter, true).unwrap().len() >= shown.len(),
            "hidden bindings are added"
        );
        let interface = AdapterBindings(adapter);
        let setting = |enabled: bool| BindingsSetting {
            bindings: vec![BindingValue::new(COMPONENT, enabled)],
        };
        assert_ne!(apply(&setting(true), &interface).status, StepStatus::Failed);

        let outcome = apply(&setting(false), &interface);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        let binding = |adapter| find(&read(adapter, false).unwrap(), COMPONENT).cloned();
        assert!(!binding(adapter).unwrap().enabled);
        assert_eq!(
            apply(&setting(false), &interface).status,
            StepStatus::Skipped
        );

        let outcome = apply(&setting(true), &interface);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        assert!(binding(adapter).unwrap().enabled);

        let missing = BindingsSetting {
            bindings: vec![BindingValue::new("netmorph_none", true)],
        };
        assert_eq!(apply(&missing, &interface).status, StepStatus::Failed);
    }
}
