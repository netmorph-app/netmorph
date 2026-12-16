// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Profiles and settings as text for the clipboard.
//!
//! The text is JSON in the format of the profile file with a marker of its
//! content, so that it can be pasted into another netmorph, also of a newer
//! version, and read like a profile file:
//!
//! ```json
//! {"netmorph": "profiles", "schemaVersion": 14, "profiles": [ … ]}
//! {"netmorph": "settings", "schemaVersion": 14, "settings": [ … ]}
//! ```
//!
//! Reading follows the strict rules of the profile file and migrates older
//! content. IDs are taken as they are; whoever pastes gives new ones.

use std::fmt;

use netmorph_i18n::tr;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::format::{Format, FormatError};
use crate::profile::{ItemId, Profile};
use crate::setting::Setting;

/// Name of the property that marks the content.
const MARKER: &str = "netmorph";

/// Marker of copied profiles.
const PROFILES: &str = "profiles";

/// Marker of copied settings.
const SETTINGS: &str = "settings";

/// What the clipboard holds.
#[derive(Debug, Clone, PartialEq)]
pub enum ClipboardContent {
    /// Profiles with their subprofiles.
    Profiles(Vec<Profile>),
    /// Settings of a subprofile.
    Settings(Vec<Setting>),
}

/// Why the text of the clipboard cannot be pasted.
#[derive(Debug)]
pub enum ClipboardError {
    /// The text is not something netmorph copied.
    NotNetmorph,
    /// The text was copied by netmorph, but cannot be read, for example
    /// because a newer version copied it.
    Unreadable(FormatError),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotNetmorph => f.write_str(tr!("clipboard.the-clipboard-holds-no-profiles")),
            Self::Unreadable(error) => {
                f.write_str(&tr!("clipboard.the-clipboard-cannot-be-read", error))
            }
        }
    }
}

impl std::error::Error for ClipboardError {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Out<'a, T: Serialize> {
    netmorph: &'static str,
    schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    profiles: Option<&'a [T]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<&'a [T]>,
}

fn write<T: Serialize>(out: &Out<'_, T>) -> String {
    let mut text = serde_json::to_string_pretty(out).expect("profiles can always be written");
    text.push('\n');
    text
}

/// The profiles as text for the clipboard.
pub fn profiles_to_text(profiles: &[Profile]) -> String {
    write(&Out {
        netmorph: PROFILES,
        schema_version: Format::CURRENT.version(),
        profiles: Some(profiles),
        settings: None,
    })
}

/// The settings as text for the clipboard.
pub fn settings_to_text(settings: &[Setting]) -> String {
    write(&Out {
        netmorph: SETTINGS,
        schema_version: Format::CURRENT.version(),
        profiles: None,
        settings: Some(settings),
    })
}

/// Reads the text of the clipboard.
pub fn read(text: &str) -> Result<ClipboardContent, ClipboardError> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let Ok(Value::Object(mut root)) = serde_json::from_str::<Value>(text) else {
        return Err(ClipboardError::NotNetmorph);
    };
    let marker = root.remove(MARKER);
    let marker = marker.as_ref().and_then(Value::as_str);
    if !matches!(marker, Some(PROFILES | SETTINGS)) {
        return Err(ClipboardError::NotNetmorph);
    }
    // The content becomes a profile file, so that the strict reading and
    // the migrations of the profile file apply.
    let settings = marker == Some(SETTINGS);
    let mut file = Map::new();
    file.insert(
        "schemaVersion".to_owned(),
        root.remove("schemaVersion").unwrap_or(Value::Null),
    );
    let profiles = if settings {
        let settings = root.remove(SETTINGS).unwrap_or_else(|| json!([]));
        json!([{
            "id": ItemId::random(),
            "name": "Clipboard",
            "subprofiles": [{
                "id": ItemId::random(),
                "name": "Clipboard",
                "apply": true,
                "settings": settings,
            }],
        }])
    } else {
        root.remove(PROFILES).unwrap_or_else(|| json!([]))
    };
    file.insert(PROFILES.to_owned(), profiles);
    // Other properties are an error, as in the profile file.
    file.extend(root);
    let bytes = serde_json::to_vec(&Value::Object(file)).expect("JSON can always be written");
    let mut document = Format::CURRENT
        .from_json(&bytes)
        .map_err(ClipboardError::Unreadable)?
        .document;
    if settings {
        let settings = document
            .profiles
            .pop()
            .and_then(|mut profile| profile.subprofiles.pop())
            .map(|subprofile| subprofile.settings)
            .unwrap_or_default();
        Ok(ClipboardContent::Settings(settings))
    } else {
        Ok(ClipboardContent::Profiles(document.profiles))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Subprofile;
    use crate::setting::{SettingKind, TestSetting};

    fn profile() -> Profile {
        let mut profile = Profile::new("Machine 1");
        profile.note = Some("Cabinet left".to_owned());
        let mut lan = Subprofile::new("LAN");
        lan.settings
            .push(Setting::new(SettingKind::Test(TestSetting::new(7))));
        profile.subprofiles.push(lan);
        profile
    }

    #[test]
    fn profiles_round_trip() {
        let profiles = vec![profile(), Profile::new("Office")];
        let text = profiles_to_text(&profiles);
        assert!(text.contains("\"netmorph\": \"profiles\""));
        match read(&text).unwrap() {
            ClipboardContent::Profiles(read) => assert_eq!(read, profiles),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn settings_round_trip() {
        let settings = profile().subprofiles[0].settings.clone();
        let text = settings_to_text(&settings);
        match read(&text).unwrap() {
            ClipboardContent::Settings(read) => assert_eq!(read, settings),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn foreign_text_is_not_pasted() {
        for text in [
            "",
            "192.168.0.1",
            "[1]",
            r#"{"profiles": []}"#,
            r#"{"netmorph": "x"}"#,
        ] {
            assert!(
                matches!(read(text), Err(ClipboardError::NotNetmorph)),
                "{text}"
            );
        }
    }

    #[test]
    fn content_of_netmorph_is_read_strictly() {
        let newer = format!(
            r#"{{"netmorph": "profiles", "schemaVersion": {}, "profiles": []}}"#,
            Format::CURRENT.version() + 1
        );
        let unknown = r#"{"netmorph": "settings", "schemaVersion": 1, "settings": [{"kind": "unknown", "apply": true}]}"#;
        let extra = r#"{"netmorph": "profiles", "schemaVersion": 1, "profiles": [], "extra": 1}"#;
        for text in [newer.as_str(), unknown, extra] {
            assert!(
                matches!(read(text), Err(ClipboardError::Unreadable(_))),
                "{text}"
            );
        }
        let old = r#"{"netmorph": "profiles", "schemaVersion": 1, "profiles": []}"#;
        assert!(matches!(read(old), Ok(ClipboardContent::Profiles(p)) if p.is_empty()));
    }
}
