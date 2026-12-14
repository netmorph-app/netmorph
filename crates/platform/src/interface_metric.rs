// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The interface metric of an adapter, for IPv4 and IPv6.
//!
//! Reading needs no administrator rights, changing does. The service
//! applies the setting `interface-metric` through
//! [`AdapterInterfaceMetric`]. Details in
//! `docs/network.md#setting-interface-metric`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::interface_metric::{
    InterfaceMetricChanges, InterfaceMetricInterface, InterfaceMetricState,
};

use crate::imp;

/// The metric of both families of the adapter.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<InterfaceMetricState> {
    imp::interface_metric::read(adapter)
}

/// Changes the metric, in the active and the persistent store.
pub fn write(adapter: AdapterId, changes: &InterfaceMetricChanges) -> io::Result<()> {
    imp::interface_metric::write(adapter, changes)
}

/// The interface metric of one adapter for
/// [`netmorph_core::interface_metric::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterInterfaceMetric(pub AdapterId);

impl InterfaceMetricInterface for AdapterInterfaceMetric {
    fn read(&self) -> Result<InterfaceMetricState, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, changes: &InterfaceMetricChanges) -> Result<(), String> {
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
    }

    /// Changes the test adapter and leaves it with metric 5000, as
    /// `scripts/Install-TestAdapter.ps1` sets it.
    #[test]
    #[cfg(windows)]
    fn metric_is_changed_and_survives_a_restart() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::interface_metric::{InterfaceMetricSetting, apply};

        let Some((adapter, _lock)) =
            crate::test_adapter::find("interface_metric::metric_is_changed_and_survives_a_restart")
        else {
            return;
        };
        let interface = AdapterInterfaceMetric(adapter);
        let test_metric = InterfaceMetricSetting { metric: Some(5000) };
        let result = std::panic::catch_unwind(|| {
            for setting in [
                InterfaceMetricSetting { metric: Some(4321) },
                InterfaceMetricSetting::default(),
                test_metric,
            ] {
                let outcome = apply(&setting, &interface);
                assert_ne!(outcome.status, StepStatus::Failed, "{:?}", outcome.message);
                assert_eq!(apply(&setting, &interface).status, StepStatus::Skipped);
                crate::test_adapter::restart(adapter);
                let state = read(adapter).unwrap();
                assert_eq!(
                    InterfaceMetricSetting::from_state(&state).unwrap(),
                    (setting, Vec::new()),
                    "after a restart"
                );
            }
        });
        // The test gateways must never carry traffic of the computer.
        apply(&test_metric, &interface);
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }
}
