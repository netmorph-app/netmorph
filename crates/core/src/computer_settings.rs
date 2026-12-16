// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Settings of the computer the service keeps for all users, such as
//! whether it activates profiles before anybody has signed in.
//!
//! The file is read leniently like the preferences of a user: unknown or
//! invalid entries are ignored and an unreadable file gives the defaults,
//! so that a damaged file never switches the automatic activation on. Unknown properties of
//! a newer program are kept when saving. Details in
//! `docs/automation.md#activation-before-sign-in`.

use std::io::{self, Write as _};
use std::path::Path;

use serde_json::{Map, Value};

/// Name of the file in the data folder of the service.
pub const FILE_NAME: &str = "settings.json";

/// Name of the property for the automatic activation before sign-in.
const AUTOMATION_BEFORE_SIGN_IN: &str = "automationBeforeSignIn";

/// Name of the property for the daily check for a new version.
const CHECK_FOR_UPDATES: &str = "checkForUpdates";

/// The settings of the computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerSettings {
    /// Whether the service activates profiles automatically while nobody
    /// is signed in. Off unless switched on.
    pub automation_before_sign_in: bool,
    /// Whether the service looks for a new version once a day. On unless
    /// switched off.
    pub check_for_updates: bool,
    /// Properties this program does not know, kept for the next save.
    unknown: Map<String, Value>,
}

impl Default for ComputerSettings {
    fn default() -> Self {
        Self {
            automation_before_sign_in: false,
            check_for_updates: true,
            unknown: Map::new(),
        }
    }
}

impl ComputerSettings {
    /// Reads the settings from the text of the file. Never fails: what
    /// cannot be read gives the default.
    pub fn from_json(text: &str) -> Self {
        let Ok(Value::Object(mut root)) = serde_json::from_str::<Value>(text) else {
            return Self::default();
        };
        let automation_before_sign_in = root
            .remove(AUTOMATION_BEFORE_SIGN_IN)
            .and_then(|value| value.as_bool())
            .unwrap_or_default();
        let check_for_updates = root
            .remove(CHECK_FOR_UPDATES)
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        Self {
            automation_before_sign_in,
            check_for_updates,
            unknown: root,
        }
    }

    /// The text of the file. A setting with its default is left out.
    pub fn to_json(&self) -> String {
        let mut root = self.unknown.clone();
        if self.automation_before_sign_in {
            root.insert(AUTOMATION_BEFORE_SIGN_IN.to_owned(), Value::Bool(true));
        }
        if !self.check_for_updates {
            root.insert(CHECK_FOR_UPDATES.to_owned(), Value::Bool(false));
        }
        let mut text = serde_json::to_string_pretty(&Value::Object(root))
            .expect("a JSON tree can always be written");
        text.push('\n');
        text
    }

    /// Reads the file. A missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| Self::from_json(&text))
            .unwrap_or_default()
    }

    /// Writes the file: into a temporary file in the same folder first,
    /// then in place of the old one, so that a crash leaves the old or the
    /// new content.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(self.to_json().as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_write_nothing() {
        let settings = ComputerSettings::default();
        assert!(!settings.automation_before_sign_in);
        assert!(settings.check_for_updates);
        assert_eq!(settings.to_json(), "{}\n");
    }

    #[test]
    fn the_switch_round_trips_and_unknown_properties_stay() {
        let settings =
            ComputerSettings::from_json(r#"{"automationBeforeSignIn": true, "later": [1, 2]}"#);
        assert!(settings.automation_before_sign_in);
        let text = settings.to_json();
        assert_eq!(ComputerSettings::from_json(&text), settings);
        assert!(text.contains("\"later\""));

        let off = ComputerSettings {
            automation_before_sign_in: false,
            ..settings
        };
        assert!(!off.to_json().contains(AUTOMATION_BEFORE_SIGN_IN));
        assert!(off.to_json().contains("\"later\""));
    }

    #[test]
    fn the_check_for_updates_can_be_switched_off() {
        let off = ComputerSettings::from_json(r#"{"checkForUpdates": false}"#);
        assert!(!off.check_for_updates);
        assert_eq!(ComputerSettings::from_json(&off.to_json()), off);
        let invalid = ComputerSettings::from_json(r#"{"checkForUpdates": "no"}"#);
        assert!(invalid.check_for_updates);
    }

    #[test]
    fn what_cannot_be_read_is_off() {
        for text in [
            "",
            "not json",
            "[true]",
            r#"{"automationBeforeSignIn": "yes"}"#,
            r#"{"automationBeforeSignIn": 1}"#,
        ] {
            assert!(
                !ComputerSettings::from_json(text).automation_before_sign_in,
                "{text}"
            );
        }
    }

    #[test]
    fn the_file_is_written_and_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE_NAME);
        assert_eq!(ComputerSettings::load(&path), ComputerSettings::default());
        let settings = ComputerSettings {
            automation_before_sign_in: true,
            ..ComputerSettings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(ComputerSettings::load(&path), settings);
        let names: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [FILE_NAME]);
    }
}
