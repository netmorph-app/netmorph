// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the options for Wi-Fi adapters need from the system: the adapters
//! with radio and connection, switching a radio, and where the log and the
//! list of switched-off adapters are kept.
//!
//! Everything runs in the process of the user without the service. Details
//! in `docs/wifi.md#wi-fi-options`.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use netmorph_core::adapter::AdapterId;
use netmorph_core::log::{LOG_DIR_NAME, LogOptions};
use netmorph_core::wifi_options::{WifiLink, switched_off_from_json, switched_off_to_json};
use netmorph_core::wifi_profile::ProfileError;

use crate::imp::wifi::profiles as imp;

/// Start of the names of the log files of the Wi-Fi adapters.
pub const LOG_PREFIX: &str = "wifi";

/// A log file starts a new part at this size.
const LOG_FILE_BYTES: u64 = 1 << 20;

/// Log files kept, the newest.
const LOG_FILES: usize = 10;

/// The Wi-Fi adapters of the computer with radio and connection.
pub fn links() -> Result<Vec<WifiLink>, ProfileError> {
    imp::links()
}

/// Switches the radio of a Wi-Fi adapter on or off, like the switch
/// "Wi-Fi" of Windows. A radio switched off at the device stays off.
pub fn set_radio(interface: AdapterId, on: bool) -> Result<(), ProfileError> {
    imp::set_radio(interface, on)
}

/// Where the log of the Wi-Fi adapters of the current user is kept: the
/// folder `logs` in the data folder of the user, files named `wifi-…`.
pub fn log_options() -> io::Result<LogOptions> {
    let mut options = LogOptions::new(crate::user_data_dir()?.join(LOG_DIR_NAME), LOG_PREFIX);
    options.max_file_bytes = LOG_FILE_BYTES;
    options.max_files = LOG_FILES;
    Ok(options)
}

/// File with the adapters netmorph switched off because of a LAN
/// connection, see [`netmorph_core::wifi_options::LanSwitch`].
pub fn switched_off_path() -> io::Result<PathBuf> {
    crate::user_data_dir().map(|dir| dir.join("wifi-radio.json"))
}

/// Reads the adapters netmorph switched off. A missing or unreadable file
/// gives none.
pub fn load_switched_off(path: &Path) -> BTreeSet<AdapterId> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|text| switched_off_from_json(&text))
        .unwrap_or_default()
}

/// Writes the adapters netmorph switched off, creating the folder if
/// needed. Without adapters the file is removed.
pub fn save_switched_off(path: &Path, adapters: &BTreeSet<AdapterId>) -> io::Result<()> {
    if adapters.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    std::fs::write(&temporary, switched_off_to_json(adapters))?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert!(matches!(links(), Err(ProfileError::Other(_))));
        assert!(matches!(
            set_radio(AdapterId::from_u128(1), true),
            Err(ProfileError::Other(_))
        ));
        assert_eq!(
            log_options().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    #[cfg(windows)]
    fn files_are_below_local_app_data() {
        let options = log_options().unwrap();
        assert!(options.dir.ends_with("netmorph/logs"));
        assert_eq!(options.prefix, "wifi");
        assert!(
            switched_off_path()
                .unwrap()
                .ends_with("netmorph/wifi-radio.json")
        );
    }

    #[test]
    fn switched_off_adapters_are_saved_and_removed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("netmorph").join("wifi-radio.json");
        assert!(load_switched_off(&path).is_empty());
        let adapters = BTreeSet::from([AdapterId::from_u128(7)]);
        save_switched_off(&path, &adapters).unwrap();
        assert_eq!(load_switched_off(&path), adapters);
        save_switched_off(&path, &BTreeSet::new()).unwrap();
        assert!(!path.exists());
        save_switched_off(&path, &BTreeSet::new()).unwrap();
    }

    /// Whatever the computer has: the adapters are read with the same
    /// connection the profile functions report, and an adapter that is none
    /// is refused. Nothing is changed.
    #[test]
    #[cfg(windows)]
    fn links_match_the_interfaces() {
        let Ok(interfaces) = crate::wifi_profiles::interfaces() else {
            return;
        };
        let links = links().unwrap();
        assert_eq!(links.len(), interfaces.len());
        for interface in &interfaces {
            let link = links
                .iter()
                .find(|link| link.id == interface.id)
                .expect("every adapter has a link");
            assert_eq!(link.description, interface.description);
        }
        let none = AdapterId::from_u128(0x6e65_746d_6f72_7068_2d6e_6f2d_7769_6669);
        assert!(set_radio(none, true).is_err());
    }

    /// Sets the radio of every adapter to the state it has, which changes
    /// nothing but needs the right to switch it. Only on request.
    #[test]
    #[cfg(windows)]
    fn the_radio_can_be_set_to_its_state() {
        use netmorph_core::wifi_options::Radio;

        if std::env::var_os("NETMORPH_TEST_WIFI_RADIO").is_none() {
            eprintln!("skipped: set NETMORPH_TEST_WIFI_RADIO=1 to set the Wi-Fi radio");
            return;
        }
        for link in links().unwrap() {
            let on = match link.radio {
                Radio::On | Radio::HardwareOff => true,
                Radio::Off => false,
            };
            set_radio(link.id, on).unwrap();
        }
    }
}
