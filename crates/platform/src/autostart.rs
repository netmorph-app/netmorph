// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Start of the user interface when the user logs on.
//!
//! Under Windows a value in the `Run` key of the current user, which needs
//! no administrator rights and shows up in the startup apps of Windows.
//! There the user can switch it off without deleting it: Windows then marks
//! the value of the same name under `Explorer\StartupApproved\Run`.

use std::io;

use crate::imp;

/// Name of the value in the `Run` key.
pub const VALUE_NAME: &str = "netmorph";

/// The entry for the start with Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartEntry {
    /// Command line that Windows runs.
    pub command: String,
    /// Whether the user switched the entry off in the startup apps of
    /// Windows; it then does not run.
    pub disabled_in_windows: bool,
}

impl AutostartEntry {
    /// Whether the entry runs at the next logon.
    pub fn is_active(&self) -> bool {
        !self.disabled_in_windows
    }
}

/// The entry, `None` if there is none.
pub fn read() -> io::Result<Option<AutostartEntry>> {
    imp::autostart::read(&imp::autostart::Keys::current_user())
}

/// The entry for all users of the computer, which Setup writes on request;
/// `None` if there is none.
pub fn read_all_users() -> io::Result<Option<AutostartEntry>> {
    imp::autostart::read_all_users(&imp::autostart::Keys::current_user())
}

/// Writes the entry with this command line and clears a switch-off in the
/// startup apps of Windows.
pub fn enable(command: &str) -> io::Result<()> {
    imp::autostart::enable(&imp::autostart::Keys::current_user(), command)
}

/// Removes the entry together with a switch-off in the startup apps.
pub fn disable() -> io::Result<()> {
    imp::autostart::disable(&imp::autostart::Keys::current_user())
}

/// Command line for the start with Windows: the program in quotes, then the
/// arguments.
pub fn command_line(program: &std::path::Path, arguments: &str) -> String {
    format!("\"{}\" {arguments}", program.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_quotes_the_program() {
        let path = std::path::Path::new(r"C:\Program Files\netmorph\netmorph-app.exe");
        assert_eq!(
            command_line(path, "--tray"),
            r#""C:\Program Files\netmorph\netmorph-app.exe" --tray"#
        );
    }

    #[test]
    #[cfg(windows)]
    fn the_entry_for_all_users_is_readable() {
        // Whether there is one depends on the computer.
        read_all_users().unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn entry_is_written_switched_off_and_removed() {
        use imp::autostart::{Keys, set_approved};

        // Keys of the test below the user's software key, not the real ones.
        let root = format!(r"Software\netmorph-test-{}", std::process::id());
        let keys = Keys {
            run: format!(r"{root}\Run"),
            approved: format!(r"{root}\StartupApproved\Run"),
            value: VALUE_NAME.to_owned(),
        };
        let result = std::panic::catch_unwind(|| {
            assert_eq!(imp::autostart::read(&keys).unwrap(), None);
            imp::autostart::enable(&keys, r#""C:\x.exe" --tray"#).unwrap();
            let entry = imp::autostart::read(&keys).unwrap().unwrap();
            assert_eq!(entry.command, r#""C:\x.exe" --tray"#);
            assert!(entry.is_active());

            // As the startup apps of Windows switch it off.
            set_approved(&keys, false).unwrap();
            assert!(!imp::autostart::read(&keys).unwrap().unwrap().is_active());
            set_approved(&keys, true).unwrap();
            assert!(imp::autostart::read(&keys).unwrap().unwrap().is_active());

            set_approved(&keys, false).unwrap();
            imp::autostart::enable(&keys, r#""C:\x.exe" --tray"#).unwrap();
            assert!(imp::autostart::read(&keys).unwrap().unwrap().is_active());

            imp::autostart::disable(&keys).unwrap();
            assert_eq!(imp::autostart::read(&keys).unwrap(), None);
            // Removing twice is no error.
            imp::autostart::disable(&keys).unwrap();
        });
        imp::autostart::delete_tree(&root).unwrap();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    #[cfg(not(windows))]
    fn unsupported_on_other_systems() {
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            read_all_users().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
