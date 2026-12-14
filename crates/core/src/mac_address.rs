// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `mac-address`: an own MAC address for the adapter of a
//! subprofile, or back to the address of the hardware.
//!
//! The driver takes the address from its registry value `NetworkAddress`
//! when the adapter starts. [`apply`] writes or deletes the value, restarts
//! the adapter and checks that the driver took the address up. Design:
//! `docs/network.md#setting-mac-address`.

use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::adapter::MacAddress;
use crate::setting::SettingIssue;

/// The setting kind `mac-address`. In the file:
///
/// ```json
/// { "kind": "mac-address", "address": "02-1A-2B-3C-4D-5E", "apply": true }
/// { "kind": "mac-address", "apply": true }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MacAddressSetting {
    /// The address to use; None for the address of the hardware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<MacAddress>,
}

impl MacAddressSetting {
    /// A setting with the given address, None for the hardware address.
    pub fn new(address: Option<MacAddress>) -> Self {
        Self { address }
    }

    /// Title of the step, e.g. `MAC address 02-1A-2B-3C-4D-5E`.
    pub fn describe(&self) -> String {
        match self.address {
            Some(address) => format!("MAC address {address}"),
            None => "MAC address of the hardware".to_owned(),
        }
    }

    /// Errors and warnings of the address.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let Some(address) = self.address else {
            return Vec::new();
        };
        let first = address.bytes()[0];
        if address.is_zero() {
            vec![SettingIssue::error(format!(
                "{address} is not a usable MAC address"
            ))]
        } else if first & 0x01 != 0 {
            vec![SettingIssue::error(format!(
                "{address} is a multicast address; the first byte must be even"
            ))]
        } else if first & 0x02 == 0 {
            vec![SettingIssue::warning(format!(
                "{address} is not locally administered (second digit 2, 6, A or E): it may \
                 clash with another device, and WLAN adapters often refuse it"
            ))]
        } else {
            Vec::new()
        }
    }

    /// The setting for the current state: the own address, if one is set.
    pub fn from_state(state: &MacAddressState) -> Result<(Self, Vec<String>), String> {
        match state.configured.as_deref() {
            None => Ok((Self::new(None), Vec::new())),
            Some(text) => match text.trim().parse() {
                Ok(address) => Ok((Self::new(Some(address)), Vec::new())),
                Err(_) => Ok((
                    Self::new(None),
                    vec![format!(
                        "the own address '{text}' in the registry is not a MAC address, taken \
                         as the address of the hardware"
                    )],
                )),
            },
        }
    }
}

/// The MAC address of an adapter as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MacAddressState {
    /// The own address in the registry value `NetworkAddress`, as it
    /// stands there; None if there is none.
    pub configured: Option<String>,
    /// The address the adapter uses now.
    pub current: Option<MacAddress>,
    /// The address of the hardware.
    pub hardware: Option<MacAddress>,
}

impl MacAddressState {
    /// The own address, if it is a valid one.
    fn configured_address(&self) -> Option<MacAddress> {
        self.configured
            .as_deref()
            .and_then(|text| text.trim().parse().ok())
    }
}

/// Reads and changes the MAC address of one adapter.
pub trait MacAddressInterface {
    /// The current state.
    fn read(&self) -> Result<MacAddressState, String>;

    /// Writes the own address, or deletes it for None. Does not restart the
    /// adapter.
    fn write(&self, address: Option<MacAddress>) -> Result<(), String>;

    /// Restarts the adapter, so that the driver takes up the address.
    fn restart(&self) -> Result<(), String>;
}

/// Applies the setting to an adapter.
///
/// Skipped if the own address and the address in use are as wanted, or if
/// the hardware address is wanted and no own address is set. Otherwise
/// writes or deletes the own address, restarts the adapter and fails if the
/// driver did not take the address up.
pub fn apply(setting: &MacAddressSetting, interface: &impl MacAddressInterface) -> StepOutcome {
    let issues = setting.validate();
    if let Some(error) = issues.iter().find(|issue| issue.is_error()) {
        return StepOutcome::failed(error.message.clone());
    }
    let state = match interface.read() {
        Ok(state) => state,
        Err(error) => return StepOutcome::failed(format!("cannot read the MAC address: {error}")),
    };
    let unchanged = match setting.address {
        Some(address) => {
            state.configured_address() == Some(address) && state.current == Some(address)
        }
        None => state.configured.is_none(),
    };
    if unchanged {
        return StepOutcome {
            status: StepStatus::Skipped,
            message: None,
        };
    }
    if let Err(error) = interface.write(setting.address) {
        return StepOutcome::failed(format!("changing the MAC address failed: {error}"));
    }
    if let Err(error) = interface.restart() {
        return StepOutcome::warning(format!(
            "MAC address changed, the driver takes it up after the next restart; restarting \
             the adapter failed: {error}"
        ));
    }
    let after = match interface.read() {
        Ok(after) => after,
        Err(error) => {
            return StepOutcome::warning(format!(
                "MAC address changed and adapter restarted, but it cannot be read: {error}"
            ));
        }
    };
    let shown = |address: Option<MacAddress>| {
        address.map_or_else(|| "no address".to_owned(), |address| address.to_string())
    };
    match setting.address {
        Some(address) if after.current != Some(address) => StepOutcome::failed(format!(
            "the driver did not take up {address}, the adapter uses {}; it may not support \
             an own address",
            shown(after.current)
        )),
        Some(address) => {
            let message = format!("MAC address {address}; adapter restarted");
            match issues.into_iter().next() {
                Some(warning) => StepOutcome::warning(format!("{message}; {}", warning.message)),
                None => StepOutcome {
                    status: StepStatus::Succeeded,
                    message: Some(message),
                },
            }
        }
        None => StepOutcome {
            status: StepStatus::Succeeded,
            message: Some(format!(
                "MAC address of the hardware {}; adapter restarted",
                shown(after.current.or(after.hardware))
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const HARDWARE: MacAddress = MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
    const OWN: MacAddress = MacAddress::new([0x02, 0x1A, 0x2B, 0x3C, 0x4D, 0x5E]);

    struct Fake {
        state: RefCell<MacAddressState>,
        /// Whether the driver takes an own address up on restart.
        takes_up: bool,
        restarts: RefCell<u32>,
    }

    impl Fake {
        fn new(takes_up: bool) -> Self {
            Self {
                state: RefCell::new(MacAddressState {
                    configured: None,
                    current: Some(HARDWARE),
                    hardware: Some(HARDWARE),
                }),
                takes_up,
                restarts: RefCell::new(0),
            }
        }
    }

    impl MacAddressInterface for Fake {
        fn read(&self) -> Result<MacAddressState, String> {
            Ok(self.state.borrow().clone())
        }

        fn write(&self, address: Option<MacAddress>) -> Result<(), String> {
            self.state.borrow_mut().configured = address.map(|address| {
                address
                    .bytes()
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect()
            });
            Ok(())
        }

        fn restart(&self) -> Result<(), String> {
            *self.restarts.borrow_mut() += 1;
            let mut state = self.state.borrow_mut();
            state.current = match state.configured_address() {
                Some(address) if self.takes_up => Some(address),
                _ => state.hardware,
            };
            Ok(())
        }
    }

    #[test]
    fn address_is_written_like_windows_shows_it() {
        let setting = MacAddressSetting::new(Some("02:1a:2b:3c:4d:5e".parse().unwrap()));
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"address":"02-1A-2B-3C-4D-5E"}"#
        );
        assert_eq!(
            serde_json::to_string(&MacAddressSetting::default()).unwrap(),
            "{}"
        );
        assert_eq!(setting.describe(), "MAC address 02-1A-2B-3C-4D-5E");
        assert!(serde_json::from_str::<MacAddressSetting>(r#"{"address":"x"}"#).is_err());
    }

    #[test]
    fn multicast_and_zero_are_errors_a_global_address_a_warning() {
        let issues = |text: &str| MacAddressSetting::new(Some(text.parse().unwrap())).validate();
        assert!(issues("02-1A-2B-3C-4D-5E").is_empty());
        assert!(issues("00-00-00-00-00-00")[0].is_error());
        assert!(issues("01-00-5E-00-00-01")[0].is_error());
        assert!(issues("FF-FF-FF-FF-FF-FF")[0].is_error());
        let global = issues("00-11-22-33-44-55");
        assert!(!global[0].is_error());
        assert!(global[0].message.contains("not locally administered"));
        assert!(MacAddressSetting::default().validate().is_empty());
    }

    #[test]
    fn own_address_is_set_and_reset() {
        let fake = Fake::new(true);
        let own = MacAddressSetting::new(Some(OWN));
        let outcome = apply(&own, &fake);
        assert_eq!(
            outcome.message.as_deref(),
            Some("MAC address 02-1A-2B-3C-4D-5E; adapter restarted")
        );
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(apply(&own, &fake).status, StepStatus::Skipped);
        let hardware = MacAddressSetting::default();
        let outcome = apply(&hardware, &fake);
        assert_eq!(
            outcome.message.as_deref(),
            Some("MAC address of the hardware 00-11-22-33-44-55; adapter restarted")
        );
        assert_eq!(apply(&hardware, &fake).status, StepStatus::Skipped);
        assert_eq!(*fake.restarts.borrow(), 2);
    }

    #[test]
    fn a_driver_that_ignores_the_address_fails_the_step() {
        let fake = Fake::new(false);
        let outcome = apply(&MacAddressSetting::new(Some(OWN)), &fake);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.as_deref(),
            Some(
                "the driver did not take up 02-1A-2B-3C-4D-5E, the adapter uses \
                 00-11-22-33-44-55; it may not support an own address"
            )
        );
        // The value stands, so the next activation tries again.
        assert_eq!(
            apply(&MacAddressSetting::new(Some(OWN)), &fake).status,
            StepStatus::Failed
        );
    }

    #[test]
    fn a_global_address_succeeds_with_a_warning() {
        let fake = Fake::new(true);
        let address = MacAddress::new([0x00, 0x11, 0x22, 0x33, 0x44, 0x66]);
        let outcome = apply(&MacAddressSetting::new(Some(address)), &fake);
        assert_eq!(outcome.status, StepStatus::Warning);
    }

    #[test]
    fn capturing_takes_the_own_address() {
        let mut state = MacAddressState {
            configured: Some("021A2B3C4D5E".to_owned()),
            current: Some(OWN),
            hardware: Some(HARDWARE),
        };
        assert_eq!(
            MacAddressSetting::from_state(&state).unwrap(),
            (MacAddressSetting::new(Some(OWN)), Vec::new())
        );
        state.configured = Some("--".to_owned());
        let (setting, dropped) = MacAddressSetting::from_state(&state).unwrap();
        assert_eq!(setting, MacAddressSetting::default());
        assert_eq!(dropped.len(), 1);
        state.configured = None;
        assert_eq!(
            MacAddressSetting::from_state(&state).unwrap().0,
            MacAddressSetting::default()
        );
    }
}
