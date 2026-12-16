// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! WLAN profiles of Windows: list, read, write, delete, order and connect.
//!
//! Everything runs in the process of the user without the service. What
//! Windows allows depends on the profile: a profile of the current user is
//! the user's, profiles for all users and their order may need
//! administrator rights. Details in
//! `docs/wifi.md#windows-wi-fi-profiles`.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use netmorph_core::adapter::{AdapterId, MacAddress};
use netmorph_core::exchange;
use netmorph_core::wifi_profile::{
    ProfileDetails, ProfileError, ProfileScope, WifiInterface, WlanProfile, decode_file,
    export_file_name,
};
use netmorph_i18n::tr;

use crate::imp::wifi::profiles as imp;

/// How long [`connect`] waits for Windows to report the end of the attempt.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`disconnect`] waits for the adapter to be disconnected.
pub const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The Wi-Fi adapters of the computer with the profile each is connected
/// with.
pub fn interfaces() -> Result<Vec<WifiInterface>, ProfileError> {
    imp::interfaces()
}

/// The WLAN profiles of all Wi-Fi adapters, per adapter in the order of
/// preference of Windows. Keys are not read.
pub fn profiles() -> Result<Vec<WlanProfile>, ProfileError> {
    imp::profiles()
}

/// The XML of a profile as Windows keeps it. A key in it is encrypted by
/// Windows and only of use on this computer.
pub fn profile_xml(interface: AdapterId, name: &str) -> Result<String, ProfileError> {
    imp::profile_xml(interface, name)
}

/// Stores a profile from its XML. Without `overwrite` an existing profile
/// of the same name is [`ProfileError::AlreadyExists`]; with it the profile
/// is replaced and keeps its place, but `scope` must be the one it has. A
/// new profile becomes the first after those of a group policy.
pub fn set_profile(
    interface: AdapterId,
    xml: &str,
    scope: ProfileScope,
    overwrite: bool,
) -> Result<(), ProfileError> {
    imp::set_profile(interface, xml, scope, overwrite)
}

/// Deletes a profile.
pub fn delete_profile(interface: AdapterId, name: &str) -> Result<(), ProfileError> {
    imp::delete_profile(interface, name)
}

/// Moves a profile to a position of the list of its adapter, 0 is the
/// first.
pub fn move_profile(interface: AdapterId, name: &str, position: u32) -> Result<(), ProfileError> {
    imp::move_profile(interface, name, position)
}

/// Connects an adapter with a profile and waits until Windows reports the
/// end of the attempt, at most `timeout`. With `bssid` only this access
/// point is used.
pub fn connect(
    interface: AdapterId,
    profile: &str,
    bssid: Option<MacAddress>,
    timeout: Duration,
) -> Result<(), ProfileError> {
    imp::connect(interface, profile, bssid, timeout)
}

/// Disconnects an adapter and waits until Windows reports it as no longer
/// connected, at most [`DISCONNECT_TIMEOUT`].
pub fn disconnect(interface: AdapterId) -> Result<(), ProfileError> {
    imp::disconnect(interface, DISCONNECT_TIMEOUT)
}

/// Writes the XML of a profile to a new file in a folder, named after the
/// profile. A file that exists is never replaced; the name gets a number
/// instead. Returns the file written.
pub fn export_profile(
    interface: AdapterId,
    name: &str,
    folder: &Path,
) -> Result<PathBuf, ProfileError> {
    let xml = profile_xml(interface, name)?;
    for attempt in 0..1000 {
        let path = folder.join(export_file_name(name, attempt));
        match exchange::write_file(&path, &xml, false) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(ProfileError::Other(tr!(
                    "common.cannot-be-written",
                    path = path.display(),
                    error
                )));
            }
        }
    }
    Err(ProfileError::Other(tr!(
        "wifi-profiles.holds-too-many-files-named",
        folder = folder.display()
    )))
}

/// Reads a profile file: its XML and what it says.
pub fn read_file(path: &Path) -> Result<(String, ProfileDetails), ProfileError> {
    let bytes = std::fs::read(path)
        .map_err(|error| ProfileError::Other(tr!("common.the-file-cannot-be-read", error)))?;
    let xml = decode_file(&bytes)?;
    let details = ProfileDetails::parse(&xml)?;
    Ok((xml, details))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let interface = AdapterId::from_u128(1);
        assert!(matches!(interfaces(), Err(ProfileError::Other(_))));
        assert!(matches!(profiles(), Err(ProfileError::Other(_))));
        assert!(matches!(
            profile_xml(interface, "a"),
            Err(ProfileError::Other(_))
        ));
        assert!(matches!(
            set_profile(interface, "", ProfileScope::User, false),
            Err(ProfileError::Other(_))
        ));
        assert!(matches!(
            delete_profile(interface, "a"),
            Err(ProfileError::Other(_))
        ));
        assert!(matches!(
            move_profile(interface, "a", 0),
            Err(ProfileError::Other(_))
        ));
        assert!(matches!(
            connect(interface, "a", None, Duration::from_millis(1)),
            Err(ProfileError::Other(_))
        ));
        assert!(matches!(disconnect(interface), Err(ProfileError::Other(_))));
    }

    #[cfg(windows)]
    fn known_reason(error: &ProfileError) -> bool {
        matches!(
            error,
            ProfileError::NoAdapter | ProfileError::ServiceNotRunning
        )
    }

    /// Whatever the computer has: adapters and profiles are read or the
    /// reason is one of the known ones. Nothing is changed.
    #[test]
    #[cfg(windows)]
    fn profiles_are_read_or_the_reason_is_known() {
        let interfaces = match interfaces() {
            Ok(interfaces) => interfaces,
            Err(error) => {
                assert!(known_reason(&error), "{error}");
                return;
            }
        };
        let profiles = profiles().unwrap();
        for profile in &profiles {
            assert!(!profile.name.is_empty());
            assert!(
                interfaces
                    .iter()
                    .any(|interface| interface.id == profile.interface)
            );
            if let Some(details) = &profile.details {
                assert_eq!(details.name, profile.name);
            }
        }
        for interface in &interfaces {
            if let Some(connected) = &interface.connected_profile {
                assert!(
                    profiles
                        .iter()
                        .any(|profile| profile.interface == interface.id
                            && &profile.name == connected),
                    "{connected}"
                );
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_missing_profile_is_not_found() {
        let Ok(interfaces) = interfaces() else { return };
        let Some(interface) = interfaces.first() else {
            return;
        };
        let name = "netmorph-test-no-such-profile";
        assert_eq!(profile_xml(interface.id, name), Err(ProfileError::NotFound));
        assert_eq!(
            delete_profile(interface.id, name),
            Err(ProfileError::NotFound)
        );
    }

    /// Creates, changes, moves and deletes a profile of the current user
    /// for a network that does not exist. Only on request, because it
    /// writes to the profile store of Windows.
    #[test]
    #[cfg(windows)]
    fn a_profile_of_the_user_lives_through_all_changes() {
        use netmorph_core::wifi_profile::{ProfileSecurity, ProfileSettings};

        if std::env::var_os("NETMORPH_TEST_WIFI_PROFILES").is_none() {
            eprintln!("skipped: set NETMORPH_TEST_WIFI_PROFILES=1 to write Wi-Fi profiles");
            return;
        }
        let interface = interfaces().unwrap().first().expect("a Wi-Fi adapter").id;
        let name = format!("netmorph-test-{}", std::process::id());
        let mut settings = ProfileSettings {
            name: name.clone(),
            ssid: name.clone(),
            security: ProfileSecurity::Open,
            auto_connect: false,
            ..ProfileSettings::new()
        };
        let _ = delete_profile(interface, &name);
        let positions = || -> Vec<String> {
            profiles()
                .unwrap()
                .into_iter()
                .filter(|profile| profile.interface == interface)
                .map(|profile| profile.name)
                .collect()
        };
        let before = positions();

        let result = (|| -> Result<(), ProfileError> {
            set_profile(interface, &settings.to_xml()?, ProfileScope::User, false)?;
            assert_eq!(
                set_profile(interface, &settings.to_xml()?, ProfileScope::User, false),
                Err(ProfileError::AlreadyExists)
            );
            let listed = profiles()?
                .into_iter()
                .find(|profile| profile.interface == interface && profile.name == name)
                .expect("the new profile is listed");
            assert_eq!(listed.scope, ProfileScope::User);
            let details = listed.details.expect("its XML is read");
            assert_eq!(details.security(), ProfileSecurity::Open);
            assert!(!details.auto_connect);
            assert!(listed_has_ssid(&details, &name));

            // Security, key and hidden network change in the XML of Windows.
            let xml = profile_xml(interface, &name)?;
            settings.security = ProfileSecurity::Wpa2Personal;
            settings.key = "netmorph test key".to_owned();
            settings.hidden = true;
            set_profile(
                interface,
                &settings.apply_to(&xml)?,
                ProfileScope::User,
                true,
            )?;
            let xml = profile_xml(interface, &name)?;
            let details = ProfileDetails::parse(&xml)?;
            assert_eq!(details.security(), ProfileSecurity::Wpa2Personal);
            assert!(details.hidden);
            assert!(details.has_key);
            // Windows keeps the key encrypted.
            assert!(!xml.contains("netmorph test key"));
            assert!(xml.contains("<protected>true</protected>"));

            // A password that is too short is refused by Windows as well.
            let broken = xml.replace(
                "<protected>true</protected>",
                "<protected>false</protected>",
            );
            let broken = broken.replace(
                &broken
                    [broken.find("<keyMaterial>").unwrap()..broken.find("</keyMaterial>").unwrap()],
                "<keyMaterial>short",
            );
            assert!(matches!(
                set_profile(interface, &broken, ProfileScope::User, true),
                Err(ProfileError::Invalid(_))
            ));

            // One place down and back.
            let place = positions()
                .iter()
                .position(|listed| listed == &name)
                .expect("still listed");
            if place + 1 < positions().len() {
                move_profile(interface, &name, place as u32 + 1)?;
                assert_eq!(positions()[place + 1], name);
                move_profile(interface, &name, place as u32)?;
                assert_eq!(positions()[place], name);
            }
            Ok(())
        })();

        let deleted = delete_profile(interface, &name);
        result.unwrap();
        deleted.unwrap();
        assert_eq!(positions(), before);
    }

    #[cfg(windows)]
    fn listed_has_ssid(details: &ProfileDetails, ssid: &str) -> bool {
        details.ssids.iter().any(|known| known == ssid.as_bytes())
    }
}
