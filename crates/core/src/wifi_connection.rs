// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `wifi-connection`: connects the Wi-Fi adapter of a subprofile
//! with one of its WLAN profiles of Windows, or disconnects it.
//!
//! - [`WifiConnectionSetting`] names the profile and optionally the access
//!   point, [`WifiConnectionSetting::validate`] finds errors.
//! - [`apply`] compares and changes through a [`WifiDevice`], which
//!   `netmorph-platform` implements.
//!
//! Design: `docs/wifi.md#setting-wifi-connection`.

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::adapter::MacAddress;
use crate::setting::SettingIssue;
use crate::wifi_profile::MAX_NAME_LEN;

/// The setting kind `wifi-connection`. In the file with a profile, with a
/// profile and an access point, or without both to disconnect:
///
/// ```json
/// { "kind": "wifi-connection", "profile": "Plant", "apply": true }
/// { "kind": "wifi-connection", "profile": "Plant", "bssid": "02-1A-2B-3C-4D-5E", "apply": true }
/// { "kind": "wifi-connection", "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WifiConnectionSetting {
    /// Name of the WLAN profile of Windows at the adapter, upper and lower
    /// case count. Empty to disconnect.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// The access point to use; None lets Windows choose among those of
    /// the network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bssid: Option<MacAddress>,
}

impl WifiConnectionSetting {
    /// A setting that connects with the profile; Windows chooses the
    /// access point.
    pub fn connect(profile: impl Into<String>) -> Self {
        Self {
            profile: profile.into(),
            bssid: None,
        }
    }

    /// A setting that connects with the profile over one access point.
    pub fn connect_to(profile: impl Into<String>, bssid: MacAddress) -> Self {
        Self {
            profile: profile.into(),
            bssid: Some(bssid),
        }
    }

    /// A setting that disconnects.
    pub fn disconnect() -> Self {
        Self::default()
    }

    /// Whether the setting disconnects.
    pub fn is_disconnect(&self) -> bool {
        self.profile.is_empty()
    }

    /// Title of the step, e.g. `Connect Wi-Fi with Plant`.
    pub fn describe(&self) -> String {
        match (self.is_disconnect(), self.bssid) {
            (true, _) => tr!("wifi-connection.disconnect-wi-fi").to_owned(),
            (false, None) => tr!("wifi-connection.connect-wi-fi-with", profile = self.profile),
            (false, Some(bssid)) => tr!(
                "wifi-connection.connect-wi-fi-with-over",
                profile = self.profile,
                bssid
            ),
        }
    }

    /// Errors of the setting: a name Windows cannot hold, or an access
    /// point without a profile or with an address no access point has.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        if self.profile.chars().any(char::is_control) {
            issues.push(SettingIssue::error(tr!(
                "wifi-connection.the-name-of-the-wi"
            )));
        }
        if self.profile.chars().count() > MAX_NAME_LEN {
            issues.push(SettingIssue::error(tr!(
                "wifi-connection.the-name-of-the-wi-fi",
                max_name_len = MAX_NAME_LEN
            )));
        }
        if let Some(bssid) = self.bssid {
            if self.is_disconnect() {
                issues.push(SettingIssue::error(tr!(
                    "wifi-connection.an-access-point-needs-the"
                )));
            } else if bssid.is_zero() || bssid.bytes()[0] & 0x01 != 0 {
                issues.push(SettingIssue::error(tr!(
                    "wifi-connection.is-not-the-address-of",
                    bssid
                )));
            }
        }
        issues
    }

    /// The setting for the state of the adapter: the profile it is
    /// connected with, without the access point, or disconnected.
    pub fn from_state(state: &WifiState) -> Self {
        state
            .connection
            .as_ref()
            .map_or_else(Self::disconnect, |connection| {
                Self::connect(connection.profile.as_str())
            })
    }
}

/// What a Wi-Fi adapter is connected with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiConnection {
    /// Name of the WLAN profile.
    pub profile: String,
    /// The access point, if Windows names it.
    pub bssid: Option<MacAddress>,
}

/// A Wi-Fi adapter as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WifiState {
    /// Names of the WLAN profiles of the adapter.
    pub profiles: Vec<String>,
    /// The connection, if the adapter is connected.
    pub connection: Option<WifiConnection>,
}

impl WifiState {
    /// Whether the adapter is connected as the setting asks for.
    fn is_connected_as(&self, setting: &WifiConnectionSetting) -> bool {
        self.connection.as_ref().is_some_and(|connection| {
            connection.profile == setting.profile
                && setting
                    .bssid
                    .is_none_or(|bssid| connection.bssid == Some(bssid))
        })
    }
}

/// Reads and changes the connection of one Wi-Fi adapter.
pub trait WifiDevice {
    /// The profiles and the connection of the adapter. Fails if the
    /// adapter is no Wi-Fi adapter.
    fn read(&self) -> Result<WifiState, String>;

    /// Connects with a profile, over one access point if `bssid` names it,
    /// and waits for the end of the attempt.
    fn connect(&self, profile: &str, bssid: Option<MacAddress>) -> Result<(), String>;

    /// Disconnects the adapter.
    fn disconnect(&self) -> Result<(), String>;
}

/// Applies the setting to a Wi-Fi adapter.
///
/// - Without a profile the adapter is disconnected.
/// - With a profile the adapter connects with it. A profile the adapter
///   does not have fails the step and changes nothing. With an access
///   point only this one is used; an adapter connected with the profile
///   over another one connects again.
///
/// Nothing to do is [`StepStatus::Skipped`](crate::activation::StepStatus::Skipped).
pub fn apply(setting: &WifiConnectionSetting, device: &impl WifiDevice) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let state = match device.read() {
        Ok(state) => state,
        Err(error) => return StepOutcome::failed(tr!("common.cannot-read-the-wi-fi", error)),
    };
    if setting.is_disconnect() {
        let Some(connection) = state.connection else {
            return StepOutcome::skipped();
        };
        return match device.disconnect() {
            Ok(()) => succeeded(tr!(
                "wifi-connection.disconnected-from",
                profile = connection.profile
            )),
            Err(error) => StepOutcome::failed(tr!("wifi-connection.disconnecting-failed", error)),
        };
    }
    if !state.profiles.contains(&setting.profile) {
        return StepOutcome::failed(tr!(
            "wifi-connection.the-adapter-has-no-wi-fi",
            profile = setting.profile
        ));
    }
    if state.is_connected_as(setting) {
        return StepOutcome::skipped();
    }
    let target = match setting.bssid {
        Some(bssid) => tr!("common.over", profile = setting.profile, bssid),
        None => setting.profile.clone(),
    };
    match device.connect(&setting.profile, setting.bssid) {
        Ok(()) => succeeded(tr!("wifi-connection.connected-with", target)),
        Err(error) => {
            StepOutcome::failed(tr!("wifi-connection.connecting-with-failed", target, error))
        }
    }
}

fn succeeded(message: String) -> StepOutcome {
    StepOutcome {
        message: Some(message),
        ..StepOutcome::succeeded()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::activation::StepStatus;

    const NEAR: &str = "02-1A-2B-3C-4D-5E";
    const FAR: &str = "02-1A-2B-3C-4D-5F";

    fn mac(text: &str) -> MacAddress {
        text.parse().unwrap()
    }

    fn errors(setting: &WifiConnectionSetting) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .filter(SettingIssue::is_error)
            .map(|issue| issue.message)
            .collect()
    }

    /// An adapter in memory with the profiles `Plant`, `Office` and
    /// `Gone`; the network of `Gone` is out of range. Without an access
    /// point named it connects over the near one.
    #[derive(Debug, Default)]
    struct FakeDevice {
        connection: RefCell<Option<WifiConnection>>,
        calls: RefCell<Vec<String>>,
        unreadable: bool,
        stuck: bool,
    }

    impl FakeDevice {
        fn connected(profile: &str, bssid: &str) -> Self {
            Self {
                connection: RefCell::new(Some(WifiConnection {
                    profile: profile.to_owned(),
                    bssid: Some(mac(bssid)),
                })),
                ..Self::default()
            }
        }

        fn now(&self) -> Option<(String, String)> {
            self.connection.borrow().as_ref().map(|connection| {
                (
                    connection.profile.clone(),
                    connection.bssid.map(|bssid| bssid.to_string()).unwrap(),
                )
            })
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl WifiDevice for FakeDevice {
        fn read(&self) -> Result<WifiState, String> {
            if self.unreadable {
                return Err("the adapter is not a Wi-Fi adapter".to_owned());
            }
            Ok(WifiState {
                profiles: ["Plant", "Office", "Gone"].map(str::to_owned).to_vec(),
                connection: self.connection.borrow().clone(),
            })
        }

        fn connect(&self, profile: &str, bssid: Option<MacAddress>) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("connect {profile}"));
            if profile == "Gone" {
                return Err("The network is not available.".to_owned());
            }
            *self.connection.borrow_mut() = Some(WifiConnection {
                profile: profile.to_owned(),
                bssid: Some(bssid.unwrap_or(mac(NEAR))),
            });
            Ok(())
        }

        fn disconnect(&self) -> Result<(), String> {
            self.calls.borrow_mut().push("disconnect".to_owned());
            if self.stuck {
                return Err("access denied".to_owned());
            }
            *self.connection.borrow_mut() = None;
            Ok(())
        }
    }

    fn applied(setting: &WifiConnectionSetting, device: &FakeDevice) -> (StepStatus, String) {
        let outcome = apply(setting, device);
        (outcome.status, outcome.message.unwrap_or_default())
    }

    #[test]
    fn setting_is_written_in_documented_layout() {
        let setting = WifiConnectionSetting::connect_to("Plant", mac(NEAR));
        let text = serde_json::to_string(&setting).unwrap();
        assert_eq!(text, r#"{"profile":"Plant","bssid":"02-1A-2B-3C-4D-5E"}"#);
        assert_eq!(
            serde_json::from_str::<WifiConnectionSetting>(&text).unwrap(),
            setting
        );
        let text = serde_json::to_string(&WifiConnectionSetting::connect("Plant")).unwrap();
        assert_eq!(text, r#"{"profile":"Plant"}"#);
        let disconnect = WifiConnectionSetting::disconnect();
        let text = serde_json::to_string(&disconnect).unwrap();
        assert_eq!(text, "{}");
        assert_eq!(
            serde_json::from_str::<WifiConnectionSetting>(&text).unwrap(),
            disconnect
        );
        assert!(serde_json::from_str::<WifiConnectionSetting>(r#"{"ssid":"x"}"#).is_err());
    }

    #[test]
    fn settings_are_described_and_checked() {
        let plant = WifiConnectionSetting::connect("Plant");
        assert_eq!(plant.describe(), "Connect Wi-Fi with Plant");
        assert_eq!(errors(&plant), [""; 0]);
        assert!(!plant.is_disconnect());
        let near = WifiConnectionSetting::connect_to("Plant", mac(NEAR));
        assert_eq!(
            near.describe(),
            "Connect Wi-Fi with Plant over 02-1A-2B-3C-4D-5E"
        );
        assert_eq!(errors(&near), [""; 0]);
        let disconnect = WifiConnectionSetting::disconnect();
        assert_eq!(disconnect.describe(), "Disconnect Wi-Fi");
        assert_eq!(errors(&disconnect), [""; 0]);
        assert!(disconnect.is_disconnect());

        assert_eq!(
            errors(&WifiConnectionSetting::connect("Pla\tnt")),
            ["the name of the Wi-Fi profile contains a control character"]
        );
        assert_eq!(
            errors(&WifiConnectionSetting::connect("x".repeat(256))),
            ["the name of the Wi-Fi profile is longer than 255 characters"]
        );
        assert_eq!(
            errors(&WifiConnectionSetting {
                profile: String::new(),
                bssid: Some(mac(NEAR)),
            }),
            ["an access point needs the Wi-Fi profile to connect with"]
        );
        for address in ["00-00-00-00-00-00", "01-1A-2B-3C-4D-5E"] {
            assert_eq!(
                errors(&WifiConnectionSetting::connect_to("Plant", mac(address))),
                [format!("{address} is not the address of an access point")]
            );
        }
    }

    #[test]
    fn the_adapter_connects_and_is_then_skipped() {
        let device = FakeDevice::default();
        let setting = WifiConnectionSetting::connect("Plant");
        assert_eq!(
            applied(&setting, &device),
            (StepStatus::Succeeded, "connected with Plant".to_owned())
        );
        assert_eq!(device.now(), Some(("Plant".to_owned(), NEAR.to_owned())));
        assert_eq!(
            applied(&setting, &device),
            (StepStatus::Skipped, String::new())
        );
        assert_eq!(device.calls(), ["connect Plant"]);

        // Another profile replaces the connection.
        assert_eq!(
            applied(&WifiConnectionSetting::connect("Office"), &device),
            (StepStatus::Succeeded, "connected with Office".to_owned())
        );
        // The names of profiles differ by case.
        assert_eq!(
            applied(&WifiConnectionSetting::connect("office"), &device),
            (
                StepStatus::Failed,
                "the adapter has no Wi-Fi profile 'office'".to_owned()
            )
        );
    }

    #[test]
    fn a_named_access_point_is_used() {
        let device = FakeDevice::connected("Plant", NEAR);
        let near = WifiConnectionSetting::connect_to("Plant", mac(NEAR));
        assert_eq!(
            applied(&near, &device),
            (StepStatus::Skipped, String::new())
        );
        let far = WifiConnectionSetting::connect_to("Plant", mac(FAR));
        assert_eq!(
            applied(&far, &device),
            (
                StepStatus::Succeeded,
                format!("connected with Plant over {FAR}")
            )
        );
        assert_eq!(device.now(), Some(("Plant".to_owned(), FAR.to_owned())));
        // Without an access point the one in use is good enough.
        assert_eq!(
            applied(&WifiConnectionSetting::connect("Plant"), &device),
            (StepStatus::Skipped, String::new())
        );
        assert_eq!(device.calls(), ["connect Plant"]);

        // Windows does not always name the access point in use.
        let unnamed = FakeDevice {
            connection: RefCell::new(Some(WifiConnection {
                profile: "Plant".to_owned(),
                bssid: None,
            })),
            ..FakeDevice::default()
        };
        assert_eq!(applied(&near, &unnamed).0, StepStatus::Succeeded);
    }

    #[test]
    fn the_adapter_disconnects_and_is_then_skipped() {
        let device = FakeDevice::connected("Plant", NEAR);
        let setting = WifiConnectionSetting::disconnect();
        assert_eq!(
            applied(&setting, &device),
            (StepStatus::Succeeded, "disconnected from Plant".to_owned())
        );
        assert_eq!(device.now(), None);
        assert_eq!(
            applied(&setting, &device),
            (StepStatus::Skipped, String::new())
        );
        assert_eq!(device.calls(), ["disconnect"]);
    }

    #[test]
    fn failures_name_what_happened() {
        let device = FakeDevice::connected("Office", NEAR);
        assert_eq!(
            applied(&WifiConnectionSetting::connect("Guest"), &device),
            (
                StepStatus::Failed,
                "the adapter has no Wi-Fi profile 'Guest'".to_owned()
            )
        );
        assert_eq!(
            applied(&WifiConnectionSetting::connect("Pla\tnt"), &device),
            (
                StepStatus::Failed,
                "the name of the Wi-Fi profile contains a control character".to_owned()
            )
        );
        assert_eq!(device.calls(), [""; 0]);
        assert_eq!(
            applied(
                &WifiConnectionSetting::connect_to("Gone", mac(FAR)),
                &device
            ),
            (
                StepStatus::Failed,
                format!("connecting with Gone over {FAR} failed: The network is not available.")
            )
        );

        let stuck = FakeDevice {
            stuck: true,
            ..FakeDevice::connected("Plant", NEAR)
        };
        assert_eq!(
            applied(&WifiConnectionSetting::disconnect(), &stuck),
            (
                StepStatus::Failed,
                "disconnecting failed: access denied".to_owned()
            )
        );

        let unreadable = FakeDevice {
            unreadable: true,
            ..FakeDevice::default()
        };
        assert_eq!(
            applied(&WifiConnectionSetting::connect("Plant"), &unreadable),
            (
                StepStatus::Failed,
                "cannot read the Wi-Fi: the adapter is not a Wi-Fi adapter".to_owned()
            )
        );
    }

    #[test]
    fn the_adapter_is_captured() {
        let state = FakeDevice::connected("Plant", NEAR).read().unwrap();
        assert_eq!(
            WifiConnectionSetting::from_state(&state),
            WifiConnectionSetting::connect("Plant")
        );
        assert_eq!(
            WifiConnectionSetting::from_state(&WifiState::default()),
            WifiConnectionSetting::disconnect()
        );
    }
}
