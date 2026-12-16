// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Operating system access of netmorph.
//!
//! Each supported operating system has its own module behind `cfg`. On any
//! other system the crate still compiles, so that the platform neutral crates
//! and their tests build everywhere, but reports the platform as unsupported.
//!
//! [`adapters`] lists the network adapters and reports changes,
//! [`adapter_details`] reads everything the system tells about them,
//! [`adapter_state`] enables, disables and restarts them, [`ipv4`] and
//! [`ipv6`] read and change their IP configuration, [`dns`],
//! [`netbios`], [`interface_metric`] and [`routes`] the further TCP/IP
//! settings, [`driver`], [`mac_address`], [`bindings`] and
//! [`network_category`] the driver, the bindings and the network of an
//! adapter, [`hosts`] the hosts file and the DNS cache, [`network_drives`]
//! the network drives of the user session and their passwords,
//! [`default_printer`] the printers and the default printer of the user,
//! [`proxy`] the proxy of the user and the one of WinHTTP, [`script`] runs
//! scripts of the user, [`programs`] starts programs and ends their
//! processes, [`wifi`] lists the access points in range, [`wifi_profiles`]
//! manages the WLAN profiles of Windows, [`wifi_connection`] connects a
//! Wi-Fi adapter with one of them, [`wifi_options`] reads and switches the
//! radio of the Wi-Fi adapters, [`conditions`] reads what the conditions of
//! the automatic activation ask for, [`sessions`] tells who is signed in,
//! [`console`] runs the diagnostic programs of the console,
//! [`connections`] lists the TCP connections and UDP endpoints,
//! [`capture`] reads the state for capturing it as settings,
//! [`password_prompt`] asks for a password in the console,
//! [`data_protection`] encrypts the files of the service, [`policy`] reads
//! what an administrator set for the computer, [`updates`] finds and loads
//! new versions, [`language`] chooses the language of the texts. [`client`]
//! is the platform neutral way for the app and the command line to reach the
//! service. The modules the service itself needs (pipe server, service
//! control manager, security) exist only under Windows.

use std::io;
use std::path::PathBuf;

pub mod adapter_details;
pub mod adapter_state;
pub mod adapters;
pub mod addresses;
pub mod automation;
pub mod autostart;
pub mod bindings;
pub mod capture;
pub mod client;
pub mod conditions;
pub mod connections;
pub mod console;
pub mod data_protection;
pub mod default_printer;
pub mod dns;
pub mod driver;
pub mod hosts;
pub mod interface_metric;
pub mod ipv4;
pub mod ipv6;
pub mod language;
pub mod mac_address;
pub mod netbios;
pub mod network_category;
pub mod network_drives;
pub mod password_prompt;
pub mod policy;
pub mod programs;
pub mod proxy;
pub mod routes;
pub mod scanner;
pub mod script;
pub mod sessions;
#[cfg(all(test, windows))]
mod test_adapter;
#[cfg(not(windows))]
mod unsupported;
pub mod updates;
pub mod wifi;
pub mod wifi_connection;
pub mod wifi_options;
pub mod wifi_profiles;
#[cfg(windows)]
mod windows;
pub mod windows_pages;

#[cfg(not(windows))]
use unsupported as imp;
#[cfg(windows)]
use windows as imp;

#[cfg(windows)]
pub use windows::{pipe, scm, security};

/// The operating system netmorph runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformInfo {
    /// Name of the operating system.
    pub name: &'static str,
    /// Whether netmorph can change network settings on this system.
    pub supported: bool,
}

/// Returns the operating system netmorph runs on.
pub fn current() -> PlatformInfo {
    imp::INFO
}

/// Folder for data the service keeps for all users, such as the profiles.
///
/// Under Windows `%ProgramData%\netmorph`. The folder may not exist yet. On
/// systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn data_dir() -> io::Result<PathBuf> {
    imp::shared_data_root().map(|root| root.join(DATA_DIR_NAME))
}

/// Folder for data of the current user, such as display preferences.
///
/// Under Windows `%LocalAppData%\netmorph`. The folder may not exist yet. On
/// systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn user_data_dir() -> io::Result<PathBuf> {
    imp::user_data_root().map(|root| root.join(DATA_DIR_NAME))
}

/// File with the display preferences of the current user, see
/// [`netmorph_core::preferences::UserPreferences`].
pub fn preferences_path() -> io::Result<PathBuf> {
    user_data_dir().map(|dir| dir.join("preferences.json"))
}

/// Minutes the local time is ahead of UTC now, for showing times of the
/// log. 0 where the time zone is unknown.
pub fn utc_offset_minutes() -> i32 {
    imp::utc_offset_minutes()
}

/// Name of the program folder below the data folders of the system and of
/// the user.
const DATA_DIR_NAME: &str = "netmorph";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn data_dir_is_below_program_data() {
        let dir = data_dir().unwrap();
        assert!(dir.is_absolute());
        assert!(dir.ends_with("netmorph"));
        let program_data = std::env::var_os("ProgramData").expect("ProgramData is set");
        assert_eq!(dir.parent().unwrap(), std::path::Path::new(&program_data));
    }

    #[test]
    #[cfg(not(windows))]
    fn data_dir_is_unsupported_on_other_systems() {
        assert_eq!(data_dir().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            preferences_path().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    #[cfg(windows)]
    fn preferences_are_below_local_app_data() {
        let path = preferences_path().unwrap();
        assert!(path.is_absolute());
        assert!(path.ends_with("netmorph/preferences.json"));
    }

    #[test]
    #[cfg(windows)]
    fn windows_is_supported() {
        assert_eq!(
            current(),
            PlatformInfo {
                name: "Windows",
                supported: true
            }
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        let info = current();
        assert!(!info.supported);
        assert_eq!(info.name, std::env::consts::OS);
    }
}
