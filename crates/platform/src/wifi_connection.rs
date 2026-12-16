// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Connection of a Wi-Fi adapter with one of its WLAN profiles.
//!
//! The Native Wifi API works in the process of the user, so the app and the
//! command line apply the setting `wifi-connection` themselves, through
//! [`apply`]. Details in `docs/wifi.md#setting-wifi-connection`.

use std::sync::{Mutex, PoisonError};

use netmorph_core::activation::StepOutcome;
use netmorph_core::adapter::{AdapterId, AdapterReference, MacAddress, apply_to_adapter};
use netmorph_core::wifi_connection::{
    self, WifiConnection, WifiConnectionSetting, WifiDevice, WifiState,
};
use netmorph_core::wifi_profile::ProfileError;
use netmorph_i18n::tr;

use crate::{adapters, wifi_profiles};

/// The WLAN profiles and the connection of a Wi-Fi adapter.
/// [`ProfileError::NoAdapter`] for an adapter that is no Wi-Fi adapter.
pub fn read(adapter: AdapterId) -> Result<WifiState, ProfileError> {
    let interface = wifi_profiles::interfaces()?
        .into_iter()
        .find(|interface| interface.id == adapter)
        .ok_or(ProfileError::NoAdapter)?;
    let profiles = wifi_profiles::profiles()?
        .into_iter()
        .filter(|profile| profile.interface == adapter)
        .map(|profile| profile.name)
        .collect();
    Ok(WifiState {
        profiles,
        connection: interface.connected_profile.map(|profile| WifiConnection {
            profile,
            bssid: interface.connected_bssid,
        }),
    })
}

/// What a step says about an error: a missing Wi-Fi adapter here means
/// that the adapter of the subprofile is none.
fn message(error: &ProfileError) -> String {
    match error {
        ProfileError::NoAdapter => tr!("wifi-connection.the-adapter-is-not-a").to_owned(),
        // The step says itself that connecting failed.
        ProfileError::Connect(reason) => reason.clone(),
        other => other.to_string(),
    }
}

/// A Wi-Fi adapter of this computer for
/// [`netmorph_core::wifi_connection::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WifiAdapter(pub AdapterId);

impl WifiDevice for WifiAdapter {
    fn read(&self) -> Result<WifiState, String> {
        read(self.0).map_err(|error| message(&error))
    }

    fn connect(&self, profile: &str, bssid: Option<MacAddress>) -> Result<(), String> {
        wifi_profiles::connect(self.0, profile, bssid, wifi_profiles::CONNECT_TIMEOUT)
            .map_err(|error| message(&error))
    }

    fn disconnect(&self) -> Result<(), String> {
        wifi_profiles::disconnect(self.0).map_err(|error| message(&error))
    }
}

/// Held while a connection is compared and changed, so that two
/// activations in one process do not disturb each other.
static WIFI: Mutex<()> = Mutex::new(());

/// Applies the setting to the adapter of its subprofile, found in the
/// current list of adapters. Blocks until Windows reports the end of the
/// connection attempt; call it on a thread for blocking work.
pub fn apply(setting: &WifiConnectionSetting, adapter: Option<&AdapterReference>) -> StepOutcome {
    let _lock = WIFI.lock().unwrap_or_else(PoisonError::into_inner);
    let adapters = adapters::list().map_err(|error| error.to_string());
    apply_to_adapter(adapter, adapters, |found| {
        wifi_connection::apply(setting, &WifiAdapter(found.id))
    })
}

#[cfg(test)]
mod tests {
    use netmorph_core::activation::StepStatus;

    use super::*;

    #[test]
    fn a_subprofile_without_adapter_fails() {
        let outcome = apply(&WifiConnectionSetting::disconnect(), None);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.as_deref(),
            Some("the subprofile has no network adapter")
        );
    }

    #[test]
    fn an_adapter_without_wifi_is_named() {
        assert_eq!(
            message(&ProfileError::NoAdapter),
            "the adapter is not a Wi-Fi adapter"
        );
        assert_eq!(
            message(&ProfileError::Connect("out of range".to_owned())),
            "out of range"
        );
        assert_eq!(
            message(&ProfileError::NotFound),
            ProfileError::NotFound.to_string()
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert!(matches!(
            read(AdapterId::from_u128(1)),
            Err(ProfileError::Other(_))
        ));
    }

    /// Whatever the computer has: every Wi-Fi adapter is read, and an
    /// adapter that is none is refused. Nothing is changed.
    #[test]
    #[cfg(windows)]
    fn wifi_adapters_are_read_and_others_refused() {
        let Ok(interfaces) = wifi_profiles::interfaces() else {
            return;
        };
        for interface in &interfaces {
            let state = read(interface.id).unwrap();
            if let Some(connection) = &state.connection {
                assert!(state.profiles.contains(&connection.profile), "{state:?}");
            }
            // A connected adapter needs nothing to stay connected.
            let setting = WifiConnectionSetting::from_state(&state);
            let outcome = wifi_connection::apply(&setting, &WifiAdapter(interface.id));
            assert_eq!(outcome.status, StepStatus::Skipped, "{outcome:?}");
        }
        let none = AdapterId::from_u128(0x6e65_746d_6f72_7068_2d6e_6f2d_7769_6669);
        assert_eq!(read(none), Err(ProfileError::NoAdapter));
        assert_eq!(
            WifiAdapter(none).read(),
            Err("the adapter is not a Wi-Fi adapter".to_owned())
        );
    }
}
