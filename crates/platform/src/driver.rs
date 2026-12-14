// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Advanced properties of the driver of an adapter.
//!
//! Reading needs no administrator rights, writing does. The service applies
//! the setting `driver-properties` through [`AdapterDriver`]. Details in
//! `docs/network.md#setting-driver-properties`.

use std::io;

use netmorph_core::adapter::AdapterId;
use netmorph_core::adapter_state::AdapterAction;
use netmorph_core::driver::{DriverInterface, DriverProperty};

use crate::imp;

/// The properties the driver of the adapter offers.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read(adapter: AdapterId) -> io::Result<Vec<DriverProperty>> {
    imp::driver::read(adapter)
}

/// Writes one value without restarting the adapter; the driver takes it up
/// when the adapter starts next.
pub fn write(adapter: AdapterId, property: &DriverProperty, value: &str) -> io::Result<()> {
    imp::driver::write(adapter, property, value)
}

/// The driver of one adapter for [`netmorph_core::driver::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterDriver(pub AdapterId);

impl DriverInterface for AdapterDriver {
    fn read(&self) -> Result<Vec<DriverProperty>, String> {
        read(self.0).map_err(|error| error.to_string())
    }

    fn write(&self, property: &DriverProperty, value: &str) -> Result<(), String> {
        write(self.0, property, value).map_err(|error| error.to_string())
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

    /// Changes the test properties of the test adapter, see
    /// `scripts/Install-TestAdapter.ps1`.
    #[test]
    #[cfg(windows)]
    fn test_properties_are_changed_and_restored() {
        use netmorph_core::activation::StepStatus;
        use netmorph_core::driver::{DriverPropertiesSetting, PropertyValue, ValueRange, apply};

        let Some((adapter, _lock)) =
            crate::test_adapter::find("driver::test_properties_are_changed_and_restored")
        else {
            return;
        };
        let properties = read(adapter).unwrap();
        let (Some(choice), Some(number)) = (
            netmorph_core::driver::find(&properties, "NetmorphTestChoice"),
            netmorph_core::driver::find(&properties, "NetmorphTestNumber"),
        ) else {
            eprintln!(
                "driver::test_properties_are_changed_and_restored: skipped, the test adapter \
                 lacks its driver properties, run scripts/Install-TestAdapter.ps1"
            );
            return;
        };
        assert_eq!(choice.name, "netmorph test choice");
        assert!(matches!(&choice.range, ValueRange::Choice(choices) if choices.len() == 2));
        assert_eq!(
            number.range,
            ValueRange::Number {
                min: 576,
                max: 9000,
                step: 2,
                base: 10
            }
        );
        let driver = AdapterDriver(adapter);
        let setting = |choice: &str, number: &str| DriverPropertiesSetting {
            properties: vec![
                PropertyValue::new("NetmorphTestChoice", choice),
                PropertyValue::new("NetmorphTestNumber", number),
            ],
        };
        let restore = setting("0", "1500");
        assert_ne!(apply(&restore, &driver).status, StepStatus::Failed);

        let changed = setting("1", "9000");
        let outcome = apply(&changed, &driver);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        assert_eq!(
            outcome.message.as_deref(),
            Some("netmorph test choice On, netmorph test number 9000; adapter restarted")
        );
        assert_eq!(apply(&changed, &driver).status, StepStatus::Skipped);
        let out_of_range = apply(&setting("1", "9001"), &driver);
        assert_eq!(out_of_range.status, StepStatus::Failed);

        // Without a value in the registry the driver uses its default; the
        // value is then written into the driver key.
        imp::driver::delete_value(adapter, "NetmorphTestNumber").unwrap();
        let number = netmorph_core::driver::find(&read(adapter).unwrap(), "NetmorphTestNumber")
            .cloned()
            .unwrap();
        assert_eq!(number.value, None);
        assert_eq!(number.current(), Some("1500"));
        let outcome = apply(&setting("1", "4000"), &driver);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        let number = netmorph_core::driver::find(&read(adapter).unwrap(), "NetmorphTestNumber")
            .cloned()
            .unwrap();
        assert_eq!(number.value.as_deref(), Some("4000"));

        let outcome = apply(&restore, &driver);
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        crate::test_adapter::wait_for_interfaces(adapter);
    }
}
