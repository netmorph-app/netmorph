// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `network-drives`: network drives of the user session.
//!
//! An applied setting compares its drives with those of the session: a
//! drive that is connected as wanted stays, a letter that is connected
//! otherwise is disconnected and connected anew, a missing drive is
//! connected. Drives netmorph connected earlier and the setting no longer
//! lists are disconnected; other drives of the user stay.
//!
//! - [`NetworkDrivesSetting`] lists the drives,
//!   [`NetworkDrivesSetting::validate`] finds errors.
//! - [`apply`] compares and changes through a [`DriveSession`] and keeps the
//!   drives netmorph connected in a [`DriveLedger`].
//!
//! The setting never holds a password: the user process takes it from the
//! credential store of the user when it connects.
//!
//! Design: `docs/workplace.md#setting-network-drives`.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::str::FromStr;

use netmorph_i18n::tr;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::activation::{StepOutcome, StepStatus};
use crate::setting::SettingIssue;

/// Longest path of a network drive in characters.
pub const MAX_PATH_LEN: usize = 259;

/// Longest user name in characters, the limit of the credential store of
/// Windows.
pub const MAX_USER_NAME_LEN: usize = 513;

/// Letter of a drive, `A` to `Z`. In the file a string of one letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DriveLetter(u8);

impl DriveLetter {
    /// The letter for a character, upper or lower case; None for anything
    /// but `A` to `Z`.
    pub fn new(letter: char) -> Option<Self> {
        letter
            .is_ascii_alphabetic()
            .then(|| Self(letter.to_ascii_uppercase() as u8))
    }

    /// The letter in upper case.
    pub fn as_char(self) -> char {
        char::from(self.0)
    }
}

/// The letter with colon, e.g. `Z:`.
impl fmt::Display for DriveLetter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.as_char())
    }
}

/// Reads `Z` or `Z:`, upper or lower case.
impl FromStr for DriveLetter {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut letters = text.strip_suffix(':').unwrap_or(text).chars();
        match (letters.next().and_then(Self::new), letters.next()) {
            (Some(letter), None) => Ok(letter),
            _ => Err(tr!("network-drives.is-no-drive-letter-from", text)),
        }
    }
}

impl Serialize for DriveLetter {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.as_char())
    }
}

impl<'de> Deserialize<'de> for DriveLetter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// One network drive: a letter for a shared folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkDrive {
    /// The drive letter.
    pub letter: DriveLetter,
    /// The shared folder as `\\server\share`, with folders below it if
    /// wanted.
    pub path: String,
    /// User name to sign in at the server with, e.g. `PLANT\operator`;
    /// empty for the user of the session. The password is not part of the
    /// setting, see the module.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_name: String,
    /// Whether Windows connects the drive again at every sign-in.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reconnect: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

impl NetworkDrive {
    /// A drive for the user of the session that is not connected again at
    /// sign-in.
    pub fn new(letter: DriveLetter, path: &str) -> Self {
        Self {
            letter,
            path: path.to_owned(),
            user_name: String::new(),
            reconnect: false,
        }
    }

    /// Whether the session has the drive as wanted: connected to the same
    /// path, and connected again at sign-in or not as wanted.
    fn matches(&self, state: &MappedDrive) -> bool {
        state.connected && state.reconnect == self.reconnect && same_path(&state.path, &self.path)
    }
}

/// `Z: \\server\share`.
impl fmt::Display for NetworkDrive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.letter, self.path)
    }
}

/// What is wrong with the path of a shared folder, if anything. A path is
/// `\\server\share`, optionally with folders below.
pub fn check_path(path: &str) -> Result<(), String> {
    let Some(rest) = path.strip_prefix(r"\\") else {
        return Err(tr!("network-drives.does-not-start-with-server", path));
    };
    if path.chars().count() > MAX_PATH_LEN {
        return Err(tr!(
            "network-drives.the-path-is-longer-than",
            max_path_len = MAX_PATH_LEN
        ));
    }
    let parts: Vec<&str> = rest.split('\\').collect();
    if parts.len() < 2 || parts.iter().any(|part| part.trim().is_empty()) {
        return Err(tr!("network-drives.is-no-path-of-the", path));
    }
    if let Some(found) = rest
        .chars()
        .find(|&found| found.is_control() || r#"/:*?"<>|"#.contains(found))
    {
        return Err(tr!(
            "network-drives.the-path-contains-the-character",
            found = format_args!("{:?}", found)
        ));
    }
    Ok(())
}

/// Whether two paths name the same shared folder: Windows ignores case and
/// a `\` at the end.
pub fn same_path(left: &str, right: &str) -> bool {
    let normalized = |path: &str| path.trim_end_matches('\\').to_lowercase();
    normalized(left) == normalized(right)
}

/// The setting kind `network-drives`: the network drives of the user
/// session. In the file:
///
/// ```json
/// { "kind": "network-drives", "drives": [
///     { "letter": "P", "path": "\\\\fileserver\\projects" },
///     { "letter": "S", "path": "\\\\192.168.0.10\\service",
///       "userName": "PLANT\\operator", "reconnect": true }
///   ], "apply": true }
/// ```
///
/// Without `drives` an activation disconnects the drives netmorph
/// connected.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkDrivesSetting {
    /// The drives in the order they are connected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<NetworkDrive>,
}

impl NetworkDrivesSetting {
    /// Title of the step, e.g. `Network drives P, S`. The letters stand
    /// without colon, because progress and log put one behind the title.
    pub fn describe(&self) -> String {
        match self.drives.as_slice() {
            [] => tr!("network-drives.network-drives-disconnect-those-of").to_owned(),
            [drive] => tr!(
                "network-drives.network-drive",
                letter = drive.letter.as_char()
            ),
            drives => tr!(
                "network-drives.network-drives",
                drives = list(
                    drives
                        .iter()
                        .map(|drive| drive.letter.as_char().to_string())
                )
            ),
        }
    }

    /// Errors of the setting: a letter listed twice, a path that is no
    /// shared folder, a user name with control characters or too long.
    pub fn validate(&self) -> Vec<SettingIssue> {
        let mut issues = Vec::new();
        let mut seen: Vec<DriveLetter> = Vec::new();
        let mut twice: Vec<DriveLetter> = Vec::new();
        for drive in &self.drives {
            if !seen.contains(&drive.letter) {
                seen.push(drive.letter);
            } else if !twice.contains(&drive.letter) {
                twice.push(drive.letter);
                issues.push(SettingIssue::error(tr!(
                    "network-drives.drive-is-listed-twice",
                    letter = drive.letter
                )));
            }
            // The letter without its colon, which the messages add.
            let letter = drive.letter.as_char();
            if let Err(error) = check_path(&drive.path) {
                issues.push(SettingIssue::error(tr!(
                    "network-drives.drive",
                    letter,
                    error
                )));
            }
            if drive.user_name.chars().any(char::is_control) {
                issues.push(SettingIssue::error(tr!(
                    "network-drives.drive-the-user-name-contains",
                    letter
                )));
            } else if drive.user_name.chars().count() > MAX_USER_NAME_LEN {
                issues.push(SettingIssue::error(tr!(
                    "network-drives.drive-the-user-name-is",
                    letter,
                    max_user_name_len = MAX_USER_NAME_LEN
                )));
            }
        }
        issues
    }

    /// The setting for the network drives of the session, sorted by
    /// letter. The user name is not captured: Windows does not hand out
    /// reliably whom a drive was connected as. Drives with a path the
    /// setting cannot hold are left out with a remark.
    pub fn from_state(state: &[MappedDrive]) -> (Self, Vec<String>) {
        let mut drives = Vec::new();
        let mut dropped = Vec::new();
        for mapped in state {
            let path = mapped.path.trim_end_matches('\\');
            match check_path(path) {
                Ok(()) => drives.push(NetworkDrive {
                    letter: mapped.letter,
                    path: path.to_owned(),
                    user_name: String::new(),
                    reconnect: mapped.reconnect,
                }),
                Err(error) => dropped.push(tr!(
                    "network-drives.drive-left-out",
                    letter = mapped.letter,
                    error
                )),
            }
        }
        drives.sort_by_key(|drive| drive.letter);
        drives.dedup_by_key(|drive| drive.letter);
        (Self { drives }, dropped)
    }
}

/// A network drive of the user session as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedDrive {
    /// The drive letter.
    pub letter: DriveLetter,
    /// The shared folder.
    pub path: String,
    /// Whether the drive is connected now. False for a drive Windows
    /// remembers but could not connect at sign-in.
    pub connected: bool,
    /// Whether Windows connects the drive again at every sign-in.
    pub reconnect: bool,
}

/// Reads and changes the network drives of the user session.
pub trait DriveSession {
    /// The network drives with a letter, connected or remembered.
    fn read(&self) -> Result<Vec<MappedDrive>, String>;

    /// Connects the drive. With a user name the password comes from the
    /// credential store of the user.
    fn connect(&self, drive: &NetworkDrive) -> Result<(), String>;

    /// Disconnects the drive and forgets it for the next sign-in. Fails if
    /// files on it are open.
    fn disconnect(&self, letter: DriveLetter) -> Result<(), String>;
}

/// A drive netmorph connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnedDrive {
    /// The drive letter.
    pub letter: DriveLetter,
    /// The shared folder it was connected to.
    pub path: String,
}

/// The drives netmorph connected, so that it disconnects only those when a
/// setting no longer lists them. The user process keeps it in `drives.json`
/// in the data folder of the user.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DriveLedger {
    /// The drives, in the order they were connected.
    #[serde(default)]
    pub drives: Vec<OwnedDrive>,
}

impl DriveLedger {
    /// Reads the ledger; a missing file is an empty ledger.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Writes the ledger through a temporary file, so that a failure leaves
    /// the old one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        fs::write(&temporary, text + "\n")?;
        fs::rename(&temporary, path)
    }

    /// Whether netmorph connected the letter to this path.
    pub fn owns(&self, letter: DriveLetter, path: &str) -> bool {
        self.drives
            .iter()
            .any(|owned| owned.letter == letter && same_path(&owned.path, path))
    }

    fn record(&mut self, drive: &NetworkDrive) {
        self.forget(drive.letter);
        self.drives.push(OwnedDrive {
            letter: drive.letter,
            path: drive.path.clone(),
        });
    }

    fn forget(&mut self, letter: DriveLetter) {
        self.drives.retain(|owned| owned.letter != letter);
    }
}

/// Applies the setting to the user session.
///
/// Drives of the ledger that are gone or lead elsewhere by now, e.g. after
/// signing out, are forgotten first. Then:
///
/// - A wanted drive that is connected as wanted stays, whoever connected
///   it.
/// - A wanted letter that is connected otherwise is disconnected and
///   connected as wanted.
/// - A wanted drive that is missing is connected.
/// - A drive of the ledger the setting does not list is disconnected. Other
///   drives of the user stay.
///
/// A drive that fails does not stop the others; the step then ends as
/// [`StepStatus::Failed`] and names what was done. Every change is recorded
/// in the ledger at once; the caller saves it. Nothing to do is
/// [`StepStatus::Skipped`].
pub fn apply(
    setting: &NetworkDrivesSetting,
    session: &impl DriveSession,
    ledger: &mut DriveLedger,
) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let state = match session.read() {
        Ok(state) => state,
        Err(error) => {
            return StepOutcome::failed(tr!(
                "network-drives.cannot-read-the-network-drives",
                error
            ));
        }
    };
    let find = |letter: DriveLetter| state.iter().find(|mapped| mapped.letter == letter);
    ledger.drives.retain(|owned| {
        find(owned.letter).is_some_and(|mapped| same_path(&mapped.path, &owned.path))
    });

    let mut done: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let unlisted: Vec<DriveLetter> = ledger
        .drives
        .iter()
        .map(|owned| owned.letter)
        .filter(|letter| setting.drives.iter().all(|drive| drive.letter != *letter))
        .collect();
    for letter in unlisted {
        match session.disconnect(letter) {
            Ok(()) => {
                ledger.forget(letter);
                done.push(tr!("network-drives.disconnected", letter));
            }
            Err(error) => failures.push(tr!("network-drives.disconnecting-failed", letter, error)),
        }
    }
    for drive in &setting.drives {
        let letter = drive.letter;
        let before = find(letter);
        if before.is_some_and(|mapped| drive.matches(mapped)) {
            continue;
        }
        if before.is_some() {
            if let Err(error) = session.disconnect(letter) {
                failures.push(tr!("network-drives.disconnecting-failed", letter, error));
                continue;
            }
            ledger.forget(letter);
        }
        match session.connect(drive) {
            Ok(()) => {
                ledger.record(drive);
                done.push(match before {
                    None => tr!("network-drives.connected-to", letter, path = drive.path),
                    Some(mapped) if same_path(&mapped.path, &drive.path) => {
                        tr!(
                            "network-drives.connected-to-again",
                            letter,
                            path = drive.path
                        )
                    }
                    Some(mapped) => {
                        tr!(
                            "network-drives.changed-from-to",
                            letter,
                            path = mapped.path,
                            path2 = drive.path
                        )
                    }
                });
            }
            Err(error) => {
                if before.is_some() {
                    done.push(tr!("network-drives.disconnected", letter));
                }
                failures.push(tr!(
                    "network-drives.connecting-to-failed",
                    letter,
                    path = drive.path,
                    error
                ));
            }
        }
    }

    let status = if !failures.is_empty() {
        StepStatus::Failed
    } else if done.is_empty() {
        StepStatus::Skipped
    } else {
        StepStatus::Succeeded
    };
    done.extend(failures);
    StepOutcome {
        status,
        message: (!done.is_empty()).then(|| done.join("; ")),
    }
}

fn list(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn letter(letter: char) -> DriveLetter {
        DriveLetter::new(letter).unwrap()
    }

    fn drive(name: char, path: &str) -> NetworkDrive {
        NetworkDrive::new(letter(name), path)
    }

    fn setting(drives: &[NetworkDrive]) -> NetworkDrivesSetting {
        NetworkDrivesSetting {
            drives: drives.to_vec(),
        }
    }

    fn errors(setting: &NetworkDrivesSetting) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .filter(SettingIssue::is_error)
            .map(|issue| issue.message)
            .collect()
    }

    /// A session in memory. Paths that contain `down` cannot be connected,
    /// letters in `busy` cannot be disconnected.
    #[derive(Debug, Default)]
    struct FakeSession {
        drives: RefCell<Vec<MappedDrive>>,
        busy: Vec<DriveLetter>,
        unreadable: bool,
    }

    impl FakeSession {
        fn with(drives: &[MappedDrive]) -> Self {
            Self {
                drives: RefCell::new(drives.to_vec()),
                ..Self::default()
            }
        }

        fn mapped(&self) -> Vec<String> {
            let mut drives: Vec<String> = self
                .drives
                .borrow()
                .iter()
                .map(|mapped| {
                    format!(
                        "{} {}{}{}",
                        mapped.letter,
                        mapped.path,
                        if mapped.connected {
                            ""
                        } else {
                            " (unavailable)"
                        },
                        if mapped.reconnect { " (reconnect)" } else { "" }
                    )
                })
                .collect();
            drives.sort();
            drives
        }
    }

    impl DriveSession for FakeSession {
        fn read(&self) -> Result<Vec<MappedDrive>, String> {
            if self.unreadable {
                return Err("no network".to_owned());
            }
            Ok(self.drives.borrow().clone())
        }

        fn connect(&self, drive: &NetworkDrive) -> Result<(), String> {
            let mut drives = self.drives.borrow_mut();
            if drives.iter().any(|mapped| mapped.letter == drive.letter) {
                return Err("the letter is in use".to_owned());
            }
            if drive.path.contains("down") {
                return Err("the network path was not found".to_owned());
            }
            drives.push(mapped(
                drive.letter.as_char(),
                &drive.path,
                true,
                drive.reconnect,
            ));
            Ok(())
        }

        fn disconnect(&self, letter: DriveLetter) -> Result<(), String> {
            if self.busy.contains(&letter) {
                return Err("files are open".to_owned());
            }
            self.drives
                .borrow_mut()
                .retain(|mapped| mapped.letter != letter);
            Ok(())
        }
    }

    fn mapped(name: char, path: &str, connected: bool, reconnect: bool) -> MappedDrive {
        MappedDrive {
            letter: letter(name),
            path: path.to_owned(),
            connected,
            reconnect,
        }
    }

    #[test]
    fn setting_is_written_in_documented_layout() {
        let setting = setting(&[
            drive('P', r"\\fileserver\projects"),
            NetworkDrive {
                user_name: r"PLANT\operator".to_owned(),
                reconnect: true,
                ..drive('S', r"\\192.168.0.10\service")
            },
        ]);
        let text = serde_json::to_string(&setting).unwrap();
        assert_eq!(
            text,
            r#"{"drives":[{"letter":"P","path":"\\\\fileserver\\projects"},{"letter":"S","path":"\\\\192.168.0.10\\service","userName":"PLANT\\operator","reconnect":true}]}"#
        );
        assert_eq!(
            serde_json::from_str::<NetworkDrivesSetting>(&text).unwrap(),
            setting
        );
        assert_eq!(
            serde_json::from_str::<NetworkDrivesSetting>("{}").unwrap(),
            NetworkDrivesSetting::default()
        );
        // Lower case and a colon are read, anything else is refused.
        let read = |letter: &str| {
            serde_json::from_str::<NetworkDrive>(&format!(
                r#"{{"letter":"{letter}","path":"\\\\a\\b"}}"#
            ))
        };
        assert_eq!(read("z:").unwrap().letter, letter('Z'));
        for wrong in ["", "ZZ", "1", "Ä", ":"] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        assert!(
            serde_json::from_str::<NetworkDrive>(
                r#"{"letter":"Z","path":"\\\\a\\b","password":"x"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn drives_are_described() {
        assert_eq!(
            setting(&[]).describe(),
            "Network drives, disconnect those of netmorph"
        );
        assert_eq!(
            setting(&[drive('z', r"\\a\b")]).describe(),
            "Network drive Z"
        );
        assert_eq!(
            setting(&[drive('P', r"\\a\b"), drive('S', r"\\a\c")]).describe(),
            "Network drives P, S"
        );
        assert_eq!(drive('P', r"\\a\b").to_string(), r"P: \\a\b");
    }

    #[test]
    fn paths_are_checked() {
        for good in [
            r"\\server\share",
            r"\\192.168.0.10\service\line 1",
            r"\\fd00--10.ipv6-literal.net\c$",
            r"\\server@SSL\DavWWWRoot\folder",
        ] {
            assert_eq!(check_path(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "server",
            r"\\server",
            r"\\server\",
            r"\\\share",
            r"\\server\share\",
            r"\\server\\share",
            r"C:\folder",
            r"\\server\sh:are",
            r"\\server\share\a*",
            "\\\\server\\share\n",
            "//server/share",
        ] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        let long = format!(r"\\server\{}", "a".repeat(MAX_PATH_LEN));
        assert!(check_path(&long).unwrap_err().contains("longer"));
        assert!(same_path(r"\\Server\Share\", r"\\server\share"));
        assert!(!same_path(r"\\server\share", r"\\server\share2"));
    }

    #[test]
    fn invalid_settings_are_errors() {
        assert!(errors(&setting(&[drive('P', r"\\a\b"), drive('S', r"\\a\b")])).is_empty());
        assert_eq!(
            errors(&setting(&[
                drive('P', r"\\a\b"),
                drive('p', r"\\a\c"),
                drive('P', r"\\a\d")
            ])),
            ["drive P: is listed twice"]
        );
        assert_eq!(
            errors(&setting(&[drive('P', r"P:\b")])),
            [r"drive P: 'P:\b' does not start with \\server\share"]
        );
        let named = |user_name: &str| {
            setting(&[NetworkDrive {
                user_name: user_name.to_owned(),
                ..drive('P', r"\\a\b")
            }])
        };
        assert!(errors(&named(r"PLANT\operator")).is_empty());
        assert!(errors(&named("operator@plant.example")).is_empty());
        assert_eq!(
            errors(&named("a\tb")),
            ["drive P: the user name contains a control character"]
        );
        assert_eq!(errors(&named(&"a".repeat(MAX_USER_NAME_LEN + 1))).len(), 1);
    }

    #[test]
    fn drives_are_connected_recorded_and_then_skipped() {
        let session = FakeSession::default();
        let mut ledger = DriveLedger::default();
        let wanted = setting(&[
            drive('P', r"\\a\projects"),
            NetworkDrive {
                reconnect: true,
                ..drive('S', r"\\a\service")
            },
        ]);
        let outcome = apply(&wanted, &session, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.unwrap(),
            r"connected P: to \\a\projects; connected S: to \\a\service"
        );
        assert_eq!(
            session.mapped(),
            [r"P: \\a\projects", r"S: \\a\service (reconnect)"]
        );
        assert!(ledger.owns(letter('P'), r"\\A\Projects"));
        assert_eq!(ledger.drives.len(), 2);
        let again = apply(&wanted, &session, &mut ledger);
        assert_eq!(again.status, StepStatus::Skipped);
        assert_eq!(again.message, None);
    }

    #[test]
    fn identical_stay_differing_are_changed_and_unlisted_own_are_disconnected() {
        let session = FakeSession::with(&[
            mapped('H', r"\\home\me", true, true),
            mapped('P', r"\\A\Projects\", true, false),
            mapped('S', r"\\old\service", true, false),
            mapped('T', r"\\a\tools", true, false),
            mapped('U', r"\\a\unavailable", false, true),
            mapped('V', r"\\a\v", true, true),
        ]);
        let mut ledger = DriveLedger {
            drives: vec![
                OwnedDrive {
                    letter: letter('T'),
                    path: r"\\a\tools".to_owned(),
                },
                // Connected by netmorph once, but leads elsewhere by now.
                OwnedDrive {
                    letter: letter('H'),
                    path: r"\\a\home".to_owned(),
                },
                // Gone since the user signed out.
                OwnedDrive {
                    letter: letter('X'),
                    path: r"\\a\x".to_owned(),
                },
            ],
        };
        let wanted = setting(&[
            drive('P', r"\\a\projects"),
            drive('S', r"\\a\service"),
            NetworkDrive {
                reconnect: true,
                ..drive('U', r"\\a\unavailable")
            },
            drive('V', r"\\a\v"),
        ]);
        let outcome = apply(&wanted, &session, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.unwrap(),
            r"disconnected T:; changed S: from \\old\service to \\a\service; connected U: to \\a\unavailable again; connected V: to \\a\v again"
        );
        assert_eq!(
            session.mapped(),
            [
                r"H: \\home\me (reconnect)",
                r"P: \\A\Projects\",
                r"S: \\a\service",
                r"U: \\a\unavailable (reconnect)",
                r"V: \\a\v",
            ]
        );
        // The identical drive of the user stays his.
        let owned: Vec<char> = ledger
            .drives
            .iter()
            .map(|owned| owned.letter.as_char())
            .collect();
        assert_eq!(owned, ['S', 'U', 'V']);

        // An empty setting disconnects only what netmorph connected.
        let outcome = apply(&setting(&[]), &session, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(
            outcome.message.unwrap(),
            "disconnected S:; disconnected U:; disconnected V:"
        );
        assert_eq!(
            session.mapped(),
            [r"H: \\home\me (reconnect)", r"P: \\A\Projects\"]
        );
        assert!(ledger.drives.is_empty());
        assert_eq!(
            apply(&setting(&[]), &session, &mut ledger).status,
            StepStatus::Skipped
        );
    }

    #[test]
    fn a_failure_does_not_stop_the_other_drives() {
        let session = FakeSession {
            busy: vec![letter('B'), letter('O')],
            ..FakeSession::with(&[
                mapped('B', r"\\old\b", true, false),
                mapped('C', r"\\old\c", true, false),
                mapped('O', r"\\a\own", true, false),
            ])
        };
        let mut ledger = DriveLedger {
            drives: vec![OwnedDrive {
                letter: letter('O'),
                path: r"\\a\own".to_owned(),
            }],
        };
        let wanted = setting(&[
            drive('A', r"\\down\a"),
            drive('B', r"\\a\b"),
            drive('C', r"\\down\c"),
            drive('D', r"\\a\d"),
        ]);
        let outcome = apply(&wanted, &session, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.unwrap(),
            r"disconnected C:; connected D: to \\a\d; disconnecting O: failed: files are open; connecting A: to \\down\a failed: the network path was not found; disconnecting B: failed: files are open; connecting C: to \\down\c failed: the network path was not found"
        );
        assert_eq!(
            session.mapped(),
            [r"B: \\old\b", r"D: \\a\d", r"O: \\a\own"]
        );
        let owned: Vec<char> = ledger
            .drives
            .iter()
            .map(|owned| owned.letter.as_char())
            .collect();
        assert_eq!(owned, ['O', 'D']);
    }

    #[test]
    fn invalid_settings_and_an_unreadable_session_fail() {
        let mut ledger = DriveLedger::default();
        let session = FakeSession::default();
        let outcome = apply(&setting(&[drive('P', "x")]), &session, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert!(session.mapped().is_empty());
        let session = FakeSession {
            unreadable: true,
            ..FakeSession::default()
        };
        let outcome = apply(&setting(&[drive('P', r"\\a\b")]), &session, &mut ledger);
        assert_eq!(outcome.status, StepStatus::Failed);
        assert_eq!(
            outcome.message.unwrap(),
            "cannot read the network drives: no network"
        );
    }

    #[test]
    fn the_session_is_captured_sorted_by_letter() {
        let (captured, dropped) = NetworkDrivesSetting::from_state(&[
            mapped('S', r"\\a\service\", true, true),
            mapped('W', r"\\a\w?", true, false),
            mapped('P', r"\\a\projects", false, false),
        ]);
        assert_eq!(
            captured,
            setting(&[
                drive('P', r"\\a\projects"),
                NetworkDrive {
                    reconnect: true,
                    ..drive('S', r"\\a\service")
                },
            ])
        );
        assert_eq!(dropped.len(), 1);
        assert!(dropped[0].starts_with("drive W: left out"), "{dropped:?}");
    }

    #[test]
    fn ledger_is_saved_and_loaded() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("user").join("drives.json");
        assert_eq!(DriveLedger::load(&path).unwrap(), DriveLedger::default());
        let mut ledger = DriveLedger::default();
        ledger.record(&drive('P', r"\\a\b"));
        ledger.record(&drive('P', r"\\a\c"));
        ledger.save(&path).unwrap();
        assert_eq!(DriveLedger::load(&path).unwrap(), ledger);
        assert_eq!(
            fs::read_to_string(&path).unwrap().replace("\r\n", "\n"),
            "{\n  \"drives\": [\n    {\n      \"letter\": \"P\",\n      \"path\": \"\\\\\\\\a\\\\c\"\n    }\n  ]\n}\n"
        );
        fs::write(&path, "{").unwrap();
        assert_eq!(
            DriveLedger::load(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
