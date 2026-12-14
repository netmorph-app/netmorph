// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Network drives of the user session and their passwords.
//!
//! Drives belong to the session of the user, so the app and the command
//! line apply the setting `network-drives` themselves, through
//! [`apply`]. The drives netmorph connected are kept in the file
//! [`ledger_path`]. Passwords are in the credential store of the user, one
//! per shared folder and user name. Details in
//! `docs/workplace.md#setting-network-drives`.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use netmorph_core::activation::{StepOutcome, StepStatus};
use netmorph_core::network_drives::{
    self, DriveLedger, DriveLetter, DriveSession, MappedDrive, NetworkDrive, NetworkDrivesSetting,
};

use crate::imp;

/// The file with the drives netmorph connected, in the data folder of the
/// user.
pub fn ledger_path() -> io::Result<PathBuf> {
    crate::user_data_dir().map(|dir| dir.join("drives.json"))
}

/// The network drives of the session that have a letter, connected or
/// remembered for the next sign-in, sorted by letter.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read() -> io::Result<Vec<MappedDrive>> {
    imp::network_drives::read()
}

/// Connects a drive, with the stored password if it has a user name.
pub fn connect(drive: &NetworkDrive) -> io::Result<()> {
    imp::network_drives::connect(drive)
}

/// Disconnects a drive and forgets it for the next sign-in. Fails while
/// files on it are open.
pub fn disconnect(letter: DriveLetter) -> io::Result<()> {
    imp::network_drives::disconnect(letter)
}

/// Whether the credential store of the user holds a password for the
/// shared folder and the user name.
pub fn has_password(path: &str, user_name: &str) -> io::Result<bool> {
    imp::network_drives::has_password(path, user_name)
}

/// Stores the password for the shared folder and the user name in the
/// credential store of the user, in place of an earlier one.
pub fn store_password(path: &str, user_name: &str, password: &str) -> io::Result<()> {
    imp::network_drives::store_password(path, user_name, password)
}

/// Removes the password from the credential store of the user; false if
/// there was none.
pub fn remove_password(path: &str, user_name: &str) -> io::Result<bool> {
    imp::network_drives::remove_password(path, user_name)
}

/// The drives of this session for [`netmorph_core::network_drives::apply`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionDrives;

/// Error codes of Windows after which a hint helps.
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_INVALID_PASSWORD: i32 = 86;
const ERROR_SESSION_CREDENTIAL_CONFLICT: i32 = 1219;
const ERROR_LOGON_FAILURE: i32 = 1326;

impl DriveSession for SessionDrives {
    fn read(&self) -> Result<Vec<MappedDrive>, String> {
        read().map_err(|error| error.to_string())
    }

    fn connect(&self, drive: &NetworkDrive) -> Result<(), String> {
        connect(drive).map_err(|error| {
            let hint = match error.raw_os_error() {
                Some(ERROR_SESSION_CREDENTIAL_CONFLICT) => {
                    "; Windows allows one user per server at a time, disconnect the other \
                     connections to the server first"
                }
                Some(ERROR_ACCESS_DENIED | ERROR_INVALID_PASSWORD | ERROR_LOGON_FAILURE)
                    if !drive.user_name.is_empty()
                        && !has_password(&drive.path, &drive.user_name).unwrap_or(true) =>
                {
                    "; no password is stored for this user name, set it in the editor"
                }
                _ => "",
            };
            format!("{error}{hint}")
        })
    }

    fn disconnect(&self, letter: DriveLetter) -> Result<(), String> {
        disconnect(letter).map_err(|error| error.to_string())
    }
}

/// Held while the drives are compared and changed, so that two activations
/// in one process do not disturb each other.
static DRIVES: Mutex<()> = Mutex::new(());

/// Applies the setting to the session of the calling user and keeps the
/// ledger. Blocks while Windows connects, for an unreachable server up to
/// about a minute per drive; call it on a thread for blocking work.
pub fn apply(setting: &NetworkDrivesSetting) -> StepOutcome {
    let _lock = DRIVES.lock().unwrap_or_else(PoisonError::into_inner);
    let path = match ledger_path() {
        Ok(path) => path,
        Err(error) => return StepOutcome::failed(error.to_string()),
    };
    let mut ledger = match DriveLedger::load(&path) {
        Ok(ledger) => ledger,
        Err(error) => {
            return StepOutcome::failed(format!(
                "cannot read the list of the drives of netmorph {}: {error}",
                path.display()
            ));
        }
    };
    let before = ledger.clone();
    let mut outcome = network_drives::apply(setting, &SessionDrives, &mut ledger);
    if ledger != before
        && let Err(error) = ledger.save(&path)
    {
        let problem = format!(
            "cannot write the list of the drives of netmorph {}: {error}",
            path.display()
        );
        outcome.message = Some(match outcome.message.take() {
            Some(message) => format!("{message}; {problem}"),
            None => problem,
        });
        if matches!(outcome.status, StepStatus::Succeeded | StepStatus::Skipped) {
            outcome.status = StepStatus::Warning;
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            has_password(r"\\a\b", "user").unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Reading needs no rights and changes nothing.
    #[test]
    #[cfg(windows)]
    fn the_drives_of_the_session_are_read() {
        let drives = read().unwrap();
        let mut letters: Vec<DriveLetter> = drives.iter().map(|drive| drive.letter).collect();
        letters.dedup();
        assert_eq!(letters.len(), drives.len(), "{drives:?}");
        for drive in &drives {
            assert!(drive.path.starts_with(r"\\"), "{drive:?}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn credentials_are_named_after_path_and_user() {
        assert_eq!(
            imp::network_drives::target_name(r" \\Server\Share\ ", r" PLANT\Operator "),
            r"netmorph:drive=\\server\share;user=plant\operator"
        );
    }

    /// Whether the tests that change the session of the user run: only
    /// with `NETMORPH_TEST_NETWORK_DRIVES=1`.
    #[cfg(windows)]
    fn session_tests(test: &str) -> bool {
        let run =
            std::env::var_os("NETMORPH_TEST_NETWORK_DRIVES").is_some_and(|value| value == "1");
        if !run {
            eprintln!("{test}: skipped, set NETMORPH_TEST_NETWORK_DRIVES=1 to run it");
        }
        run
    }

    /// Stores, replaces and removes a password in the credential store of
    /// the user, for a server that does not exist.
    #[test]
    #[cfg(windows)]
    fn a_password_is_stored_replaced_and_removed() {
        if !session_tests("network_drives::a_password_is_stored_replaced_and_removed") {
            return;
        }
        let (path, user) = (r"\\netmorph-test.invalid\share", r"TEST\netmorph");
        remove_password(path, user).unwrap();
        assert!(!has_password(path, user).unwrap());
        store_password(path, user, "first").unwrap();
        store_password(
            r"\\NETMORPH-test.invalid\Share\",
            r"test\NETMORPH",
            "sec\u{f6}nd",
        )
        .unwrap();
        assert!(has_password(path, user).unwrap());
        assert!(!has_password(path, "other").unwrap());
        assert!(store_password(path, user, &"x".repeat(257)).is_err());
        assert!(remove_password(path, user).unwrap());
        assert!(!remove_password(path, user).unwrap());
        assert!(!has_password(path, user).unwrap());
    }

    /// Connects, changes and disconnects drives to the share `print$` of
    /// this computer, which every user may read, at two free letters.
    #[test]
    #[cfg(windows)]
    fn drives_are_connected_changed_and_disconnected() {
        use netmorph_core::network_drives::apply;

        if !session_tests("network_drives::drives_are_connected_changed_and_disconnected") {
            return;
        }
        let used = read().unwrap();
        let mut free = ('G'..='Z')
            .rev()
            .filter_map(DriveLetter::new)
            .filter(|letter| {
                used.iter().all(|drive| drive.letter != *letter)
                    && !std::path::Path::new(&format!(r"{letter}\")).exists()
            });
        let (first, second) = (free.next().unwrap(), free.next().unwrap());
        let by_name = r"\\localhost\print$";
        let by_address = r"\\127.0.0.1\print$";
        let state = |letter: DriveLetter| {
            read()
                .unwrap()
                .into_iter()
                .find(|drive| drive.letter == letter)
        };
        let mut ledger = DriveLedger::default();
        let applied = |setting: &NetworkDrivesSetting, ledger: &mut DriveLedger| {
            let outcome = apply(setting, &SessionDrives, ledger);
            (outcome.status, outcome.message.unwrap_or_default())
        };

        // A drive of the user, connected without netmorph.
        connect(&NetworkDrive::new(second, by_name)).unwrap();
        let mut setting = NetworkDrivesSetting {
            drives: vec![
                NetworkDrive::new(first, by_name),
                NetworkDrive::new(second, by_name),
            ],
        };
        let (status, message) = applied(&setting, &mut ledger);
        assert_eq!(status, StepStatus::Succeeded, "{message}");
        assert_eq!(message, format!("connected {first} to {by_name}"));
        assert!(std::path::Path::new(&format!(r"{first}\")).exists());
        assert_eq!(
            state(first),
            Some(MappedDrive {
                letter: first,
                path: by_name.to_owned(),
                connected: true,
                reconnect: false,
            })
        );
        assert_eq!(applied(&setting, &mut ledger).0, StepStatus::Skipped);

        // Another path and reconnecting at sign-in are changes.
        setting.drives[0].path = by_address.to_owned();
        setting.drives[1].reconnect = true;
        let (status, message) = applied(&setting, &mut ledger);
        assert_eq!(status, StepStatus::Succeeded, "{message}");
        assert_eq!(
            message,
            format!(
                "changed {first} from {by_name} to {by_address}; connected {second} to {by_name} again"
            )
        );
        assert_eq!(state(first).unwrap().path, by_address);
        assert!(state(second).unwrap().reconnect);
        assert_eq!(applied(&setting, &mut ledger).0, StepStatus::Skipped);
        let (captured, dropped) = NetworkDrivesSetting::from_state(
            &read()
                .unwrap()
                .into_iter()
                .filter(|drive| [first, second].contains(&drive.letter))
                .collect::<Vec<_>>(),
        );
        let mut expected = setting.clone();
        expected.drives.sort_by_key(|drive| drive.letter);
        assert_eq!((captured, dropped), (expected, Vec::new()));

        // A share that does not exist fails and leaves the other drive.
        setting.drives[0].path = r"\\localhost\netmorph-no-such-share".to_owned();
        let (status, message) = applied(&setting, &mut ledger);
        assert_eq!(status, StepStatus::Failed, "{message}");
        assert!(message.starts_with(&format!("disconnected {first}; connecting {first} to")));
        assert_eq!(state(first), None);
        assert!(state(second).is_some());

        // An empty setting disconnects what netmorph connected.
        let (status, message) = applied(&NetworkDrivesSetting::default(), &mut ledger);
        assert_eq!(status, StepStatus::Succeeded, "{message}");
        assert_eq!(message, format!("disconnected {second}"));
        assert_eq!((state(first), state(second)), (None, None));
        assert!(ledger.drives.is_empty());
    }
}
