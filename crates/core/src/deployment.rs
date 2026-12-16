// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Settings file for the deployment on many computers: the settings the
//! service keeps for all users, as `netmorph deploy export-settings` writes
//! and `netmorph deploy apply` or Setup reads them.
//!
//! ```json
//! {"netmorph": "settings", "automationBeforeSignIn": true, "encryptProfiles": true}
//! ```
//!
//! The file is read strictly: a misspelled setting must not go unnoticed on
//! many computers. What it leaves out stays as it is. Details in
//! `docs/deployment.md#settings-file`.

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::administration::AdministrationFile;

/// File name suggested for the settings.
pub const SETTINGS_FILE_NAME: &str = "netmorph-settings.json";

/// Marks the file, so that another one is not taken for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Marker {
    #[default]
    #[serde(rename = "settings")]
    Settings,
}

/// The settings of the file; `None` leaves the setting of the computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeploymentSettings {
    netmorph: Marker,
    /// Whether the service activates profiles before sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_before_sign_in: Option<bool>,
    /// Whether the profile file is encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypt_profiles: Option<bool>,
    /// Whether the service looks for a new version once a day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_for_updates: Option<bool>,
    /// Hash of the administrator password and what needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub administration: Option<AdministrationFile>,
}

impl DeploymentSettings {
    /// Reads the settings from the properties of the file.
    pub fn from_map(settings: Map<String, Value>) -> Result<Self, String> {
        serde_json::from_value(Value::Object(settings))
            .map_err(|error| tr!("deployment.the-settings-file-is-invalid", error))
    }

    /// The properties of the file.
    pub fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(settings)) => settings,
            _ => unreachable!("the settings are always a JSON object"),
        }
    }
}

/// Reads the text of a settings file. The service checks the settings.
pub fn read_settings(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| tr!("deployment.the-settings-file-is-not").to_owned())?
        .trim_start_matches('\u{feff}');
    match serde_json::from_str(text) {
        Ok(Value::Object(settings)) => Ok(settings),
        Ok(_) => Err(tr!("deployment.the-settings-file-is-no").to_owned()),
        Err(error) => Err(tr!("deployment.the-settings-file-is-invalid", error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::administration::{Protection, Rules};

    fn read(text: &str) -> Result<DeploymentSettings, String> {
        DeploymentSettings::from_map(read_settings(text.as_bytes())?)
    }

    #[test]
    fn settings_round_trip() {
        let settings = DeploymentSettings {
            automation_before_sign_in: Some(true),
            encrypt_profiles: Some(false),
            check_for_updates: Some(false),
            administration: Some(AdministrationFile {
                password_hash: "$argon2id$x".to_owned(),
                rules: Rules {
                    protected: [Protection::EditProfiles].into(),
                    ..Rules::default()
                },
            }),
            ..DeploymentSettings::default()
        };
        let map = settings.to_map();
        assert_eq!(map["netmorph"], "settings");
        assert_eq!(DeploymentSettings::from_map(map).unwrap(), settings);
    }

    #[test]
    fn what_is_left_out_is_not_set() {
        let settings = read("\u{feff}{\"netmorph\": \"settings\"}").unwrap();
        assert_eq!(settings, DeploymentSettings::default());
        assert_eq!(settings.to_map().len(), 1);
    }

    #[test]
    fn other_files_and_unknown_settings_are_errors() {
        for text in [
            "",
            "[]",
            "{}",
            r#"{"netmorph": "export", "schemaVersion": 16}"#,
            r#"{"netmorph": "settings", "encryptProfile": true}"#,
            r#"{"netmorph": "settings", "encryptProfiles": "yes"}"#,
            r#"{"netmorph": "settings", "administration": {"rules": {}}}"#,
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }
}
