// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! JSON format of the profile file: schema version, strict reading and
//! migrations from older schema versions.
//!
//! Reading is strict. Unknown properties, unknown setting kinds, duplicate
//! keys, duplicate IDs and a schema version newer than the program knows are
//! errors, so that an older program never drops data it does not understand.
//! Every change of the format therefore raises [`SCHEMA_VERSION`], a new
//! setting kind or an optional property included. A migration step is only
//! needed where existing content has to be converted.

use std::fmt;

use netmorph_i18n::tr;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::profile::{Profile, ProfileDocument, ProfileGroup, ValidationError};

/// Schema version this program reads and writes.
///
/// Raise it with every change of the file format. The history is listed in
/// `docs/profile-store.md`.
pub const SCHEMA_VERSION: u32 = 16;

/// Steps that convert older files, ordered by [`Migration::from`].
const MIGRATIONS: &[Migration] = &[];

/// Name of the property that holds the schema version.
const SCHEMA_VERSION_PROPERTY: &str = "schemaVersion";

/// A step that converts the JSON tree of schema version `from` to `from + 1`.
///
/// A step changes the root object in place; the caller sets the schema
/// version. Steps are never changed once a version with them is released.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Migration {
    /// Schema version the step starts from.
    pub from: u32,
    /// Converts the root object.
    pub apply: fn(&mut Map<String, Value>) -> Result<(), String>,
}

/// A schema version with the migrations that lead to it.
#[derive(Debug, Clone, Copy)]
pub struct Format {
    version: u32,
    migrations: &'static [Migration],
}

/// Result of reading a profile file.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    /// The document, migrated to the current schema version.
    pub document: ProfileDocument,
    /// Schema version of the file before migration.
    pub source_version: u32,
}

impl Decoded {
    /// Whether the file had an older schema version and was migrated.
    pub fn was_migrated(&self, format: &Format) -> bool {
        self.source_version < format.version
    }
}

/// Why a profile file could not be read or a document not be written.
#[derive(Debug)]
pub enum FormatError {
    /// The file is not valid UTF-8.
    NotUtf8,
    /// The file is not valid JSON, has a duplicate key or does not match the
    /// model (unknown property, unknown setting kind, missing value).
    Json(serde_json::Error),
    /// The file has no valid `schemaVersion` at the top.
    MissingSchemaVersion,
    /// The file was written by a newer program.
    NewerSchemaVersion {
        /// Schema version of the file.
        found: u64,
        /// Newest schema version this program knows.
        supported: u32,
    },
    /// A migration step failed.
    Migration {
        /// Schema version the failed step starts from.
        from: u32,
        /// Reason given by the step.
        message: String,
    },
    /// The document breaks a rule of the model.
    Invalid(ValidationError),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotUtf8 => f.write_str(tr!("format.the-profile-file-is-not")),
            Self::Json(error) => write!(f, "{error}"),
            Self::MissingSchemaVersion => f.write_str(&tr!(
                "format.the-profile-file-has-no",
                schema_version_property = SCHEMA_VERSION_PROPERTY
            )),
            Self::NewerSchemaVersion { found, supported } => {
                f.write_str(&tr!("format.the-profile-file-has-schema", found, supported))
            }
            Self::Migration { from, message } => f.write_str(&tr!(
                "format.migration-from-schema-version-failed",
                from,
                message
            )),
            Self::Invalid(error) => f.write_str(&tr!("common.the-profiles-are-invalid", error)),
        }
    }
}

impl std::error::Error for FormatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            Self::Invalid(error) => Some(error),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for FormatError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<ValidationError> for FormatError {
    fn from(error: ValidationError) -> Self {
        Self::Invalid(error)
    }
}

/// File content as written: the schema version leads.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileOut<'a> {
    schema_version: u32,
    groups: &'a [ProfileGroup],
    profiles: &'a [Profile],
}

/// File content as read, with the same rules as [`ProfileDocument`].
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileIn {
    #[allow(dead_code)]
    schema_version: u32,
    #[serde(default)]
    groups: Vec<ProfileGroup>,
    #[serde(default)]
    profiles: Vec<Profile>,
}

impl Format {
    /// Format of this program.
    pub const CURRENT: Self = Self {
        version: SCHEMA_VERSION,
        migrations: MIGRATIONS,
    };

    /// A format with other migrations, for tests of the mechanism.
    #[cfg(test)]
    pub(crate) const fn new(version: u32, migrations: &'static [Migration]) -> Self {
        Self {
            version,
            migrations,
        }
    }

    /// Schema version written to the file.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Writes the document as indented JSON with a final line break.
    pub fn to_json(&self, document: &ProfileDocument) -> Result<String, FormatError> {
        document.validate()?;
        let mut text = serde_json::to_string_pretty(&FileOut {
            schema_version: self.version,
            groups: &document.groups,
            profiles: &document.profiles,
        })?;
        text.push('\n');
        Ok(text)
    }

    /// Reads a profile file and migrates it to this schema version.
    pub fn from_json(&self, bytes: &[u8]) -> Result<Decoded, FormatError> {
        let text = std::str::from_utf8(bytes).map_err(|_| FormatError::NotUtf8)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);

        // A first pass finds duplicate keys, which a typed read would not
        // report in every case, and the schema version.
        let StrictValue(value) = serde_json::from_str(text)?;
        let Value::Object(mut root) = value else {
            return Err(FormatError::MissingSchemaVersion);
        };
        let source = root
            .get(SCHEMA_VERSION_PROPERTY)
            .and_then(Value::as_u64)
            .filter(|&version| version >= 1)
            .ok_or(FormatError::MissingSchemaVersion)?;
        if source > u64::from(self.version) {
            return Err(FormatError::NewerSchemaVersion {
                found: source,
                supported: self.version,
            });
        }
        let source = u32::try_from(source).expect("not above the current version");

        let file: FileIn = if source == self.version {
            // Read from the text, so that errors carry line and column.
            serde_json::from_str(text)?
        } else {
            self.migrate(&mut root, source)?;
            serde_json::from_value(Value::Object(root))?
        };
        let document = ProfileDocument {
            groups: file.groups,
            profiles: file.profiles,
        };
        document.validate()?;
        Ok(Decoded {
            document,
            source_version: source,
        })
    }

    fn migrate(&self, root: &mut Map<String, Value>, source: u32) -> Result<(), FormatError> {
        for from in source..self.version {
            if let Some(step) = self.migrations.iter().find(|step| step.from == from) {
                (step.apply)(root).map_err(|message| FormatError::Migration { from, message })?;
            }
        }
        root.insert(SCHEMA_VERSION_PROPERTY.to_owned(), self.version.into());
        Ok(())
    }
}

/// A JSON value read with duplicate keys as an error.
struct StrictValue(Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(StrictValue)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(tr!("format.a-json-value"))
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(StrictValue(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(tr!("format.duplicate-key", key)));
            }
            let StrictValue(value) = map.next_value()?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{ItemId, Subprofile};
    use crate::setting::{Setting, SettingKind, TestSetting};

    const GROUP_ID: &str = "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e01";
    const PROFILE_ID: &str = "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e02";
    const SUBPROFILE_ID: &str = "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e03";

    fn sample() -> ProfileDocument {
        let mut profile = Profile::new("Maschine 1");
        profile.id = PROFILE_ID.parse().unwrap();
        profile.note = Some("Schaltschrank links".to_owned());
        let mut subprofile = Subprofile::new("LAN");
        subprofile.id = SUBPROFILE_ID.parse().unwrap();
        subprofile.settings.push(Setting {
            apply: false,
            delay_seconds: -5,
            ..Setting::new(SettingKind::Test(TestSetting::new(7)))
        });
        profile.subprofiles.push(subprofile);
        let mut group = ProfileGroup::new("Kunde A");
        group.id = GROUP_ID.parse().unwrap();
        group.profiles.push(profile);
        ProfileDocument {
            groups: vec![group],
            profiles: Vec::new(),
        }
    }

    fn sample_json() -> String {
        format!(
            r#"{{
  "schemaVersion": {SCHEMA_VERSION},
  "groups": [
    {{
      "id": "{GROUP_ID}",
      "name": "Kunde A",
      "groups": [],
      "profiles": [
        {{
          "id": "{PROFILE_ID}",
          "name": "Maschine 1",
          "note": "Schaltschrank links",
          "subprofiles": [
            {{
              "id": "{SUBPROFILE_ID}",
              "name": "LAN",
              "apply": true,
              "settings": [
                {{
                  "kind": "test",
                  "value": 7,
                  "apply": false,
                  "delaySeconds": -5
                }}
              ]
            }}
          ]
        }}
      ]
    }}
  ],
  "profiles": []
}}
"#
        )
    }

    fn read(text: &str) -> Result<Decoded, FormatError> {
        Format::CURRENT.from_json(text.as_bytes())
    }

    fn error_text(text: &str) -> String {
        read(text).unwrap_err().to_string()
    }

    #[test]
    fn document_is_written_in_documented_layout() {
        assert_eq!(Format::CURRENT.to_json(&sample()).unwrap(), sample_json());
    }

    #[test]
    fn document_round_trips() {
        let text = Format::CURRENT.to_json(&sample()).unwrap();
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.document, sample());
        assert_eq!(decoded.source_version, SCHEMA_VERSION);
        assert!(!decoded.was_migrated(&Format::CURRENT));
    }

    #[test]
    fn missing_lists_and_note_are_allowed() {
        let text = format!(
            r#"{{"schemaVersion": {SCHEMA_VERSION}, "profiles": [{{"id": "{PROFILE_ID}", "name": "P"}}]}}"#
        );
        let document = read(&text).unwrap().document;
        assert!(document.groups.is_empty());
        assert_eq!(document.profiles[0].note, None);
        assert!(document.profiles[0].subprofiles.is_empty());
    }

    #[test]
    fn byte_order_mark_is_accepted() {
        let text = format!("\u{feff}{}", sample_json());
        assert_eq!(read(&text).unwrap().document, sample());
    }

    #[test]
    fn unknown_property_is_rejected() {
        let text = sample_json().replace(r#""note":"#, r#""colour": "red", "note":"#);
        assert!(error_text(&text).contains("unknown field `colour`"));
    }

    #[test]
    fn unknown_property_of_setting_is_rejected() {
        let text = sample_json().replace(r#""value": 7,"#, r#""value": 7, "extra": 1,"#);
        assert!(error_text(&text).contains("unknown field `extra`"));
    }

    #[test]
    fn unknown_setting_kind_is_rejected() {
        let text = sample_json().replace(r#""kind": "test""#, r#""kind": "teleport""#);
        assert!(error_text(&text).contains("unknown variant `teleport`"));
    }

    #[test]
    fn missing_apply_flag_is_rejected() {
        let text = sample_json().replace(r#""apply": false,"#, r#""ignored": false,"#);
        assert!(read(&text).is_err());
        let text = sample_json().replace(r#""apply": true,"#, "");
        assert!(error_text(&text).contains("missing field `apply`"));
    }

    #[test]
    fn missing_delay_means_zero() {
        let text = sample_json().replace(
            ",
                  \"delaySeconds\": -5",
            "",
        );
        let document = read(&text).unwrap().document;
        let setting = &document.groups[0].profiles[0].subprofiles[0].settings[0];
        assert_eq!(setting.delay_seconds, 0);
    }

    #[test]
    fn delay_out_of_range_is_rejected() {
        let text = sample_json().replace(r#""delaySeconds": -5"#, r#""delaySeconds": 3601"#);
        assert!(matches!(
            read(&text),
            Err(FormatError::Invalid(ValidationError::DelayOutOfRange {
                seconds: 3601,
                ..
            }))
        ));
    }

    #[test]
    fn version_1_is_read_without_migration_step() {
        let text = format!(
            r#"{{"schemaVersion": 1, "profiles": [{{"id": "{PROFILE_ID}", "name": "P"}}]}}"#
        );
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.source_version, 1);
        assert!(decoded.was_migrated(&Format::CURRENT));
    }

    #[test]
    fn subprofile_adapter_round_trips_and_is_read_strictly() {
        use crate::adapter::{AdapterReference, ConnectionKind};

        let mut document = sample();
        let subprofile = &mut document.groups[0].profiles[0].subprofiles[0];
        subprofile.adapter = Some(AdapterReference::FirstConnected(vec![ConnectionKind::Lan]));
        let text = Format::CURRENT.to_json(&document).unwrap();
        assert!(text.contains(
            r#""apply": true,
              "adapter": {
                "firstConnected": [
                  "lan"
                ]
              },"#
        ));
        assert_eq!(read(&text).unwrap().document, document);

        let text = sample_json().replace(
            r#""apply": true,"#,
            r#""apply": true, "adapter": {"name": "Ethernet"},"#,
        );
        assert!(error_text(&text).contains("needs `id` and `name`"));
    }

    #[test]
    fn ipv4_setting_is_read_and_checked() {
        use crate::ipv4::{AddressEntry, Ipv4Setting, Mode};

        let ipv4 = r#""kind": "ipv4",
                  "addressMode": "static",
                  "addresses": [{"address": "192.168.0.10", "prefixLength": 24}],
                  "apply": false"#;
        let text = sample_json().replace(
            r#""kind": "test",
                  "value": 7,
                  "apply": false"#,
            ipv4,
        );
        let document = read(&text).unwrap().document;
        let setting = &document.groups[0].profiles[0].subprofiles[0].settings[0];
        assert_eq!(
            setting.kind,
            SettingKind::Ipv4(Ipv4Setting {
                address_mode: Mode::Static,
                addresses: vec![AddressEntry::new([192, 168, 0, 10].into(), 24)],
                ..Ipv4Setting::default()
            })
        );
        assert_eq!(setting.delay_seconds, -5);
        let written = Format::CURRENT.to_json(&document).unwrap();
        assert_eq!(read(&written).unwrap().document, document);

        let text = text.replace("192.168.0.10", "010.168.0.10");
        assert!(read(&text).is_err(), "address with leading zero");
        let text = sample_json().replace(
            r#""kind": "test",
                  "value": 7,"#,
            r#""kind": "ipv4", "addressMode": "static","#,
        );
        assert!(error_text(&text).ends_with(
            "setting 'ipv4' of subprofile 'LAN' in profile 'Maschine 1': static addresses need at least one address"
        ));
    }

    #[test]
    fn adapter_state_setting_is_read_and_written() {
        use crate::adapter_state::{AdapterAction, AdapterStateSetting};

        let text = sample_json().replace(
            r#""kind": "test",
                  "value": 7,"#,
            r#""kind": "adapter-state", "action": "restart","#,
        );
        let document = read(&text).unwrap().document;
        let setting = &document.groups[0].profiles[0].subprofiles[0].settings[0];
        assert_eq!(
            setting.kind,
            SettingKind::AdapterState(AdapterStateSetting::new(AdapterAction::Restart))
        );
        let written = Format::CURRENT.to_json(&document).unwrap();
        assert!(written.contains(r#""kind": "adapter-state""#), "{written}");
        assert_eq!(read(&written).unwrap().document, document);

        let text = text.replace(r#""action": "restart","#, "");
        assert!(error_text(&text).contains("missing field `action`"));
    }

    #[test]
    fn ipv6_setting_is_read_and_written() {
        use crate::ipv6::{AddressEntry, Ipv6Setting, Mode};

        let text = sample_json().replace(
            r#""kind": "test",
                  "value": 7,"#,
            r#""kind": "ipv6", "addressMode": "static",
                  "addresses": [{ "address": "fd00::10", "prefixLength": 64 }],"#,
        );
        let document = read(&text).unwrap().document;
        let setting = &document.groups[0].profiles[0].subprofiles[0].settings[0];
        assert_eq!(
            setting.kind,
            SettingKind::Ipv6(Ipv6Setting {
                address_mode: Mode::Static,
                addresses: vec![AddressEntry::new("fd00::10".parse().unwrap(), 64)],
                ..Ipv6Setting::default()
            })
        );
        let written = Format::CURRENT.to_json(&document).unwrap();
        assert!(written.contains(r#""kind": "ipv6""#), "{written}");
        assert_eq!(read(&written).unwrap().document, document);

        let text = text.replace(r#""prefixLength": 64"#, r#""prefixLength": 0"#);
        assert!(error_text(&text).contains("the prefix length must be 1 to 128"));
    }

    #[test]
    fn tcpip_settings_are_read_and_written() {
        use crate::routes::RoutesSetting;

        let text = sample_json().replace(
            r#""kind": "test",
                  "value": 7,"#,
            r#""kind": "routes",
                  "routes": [{ "destination": "10.10.0.0/16", "gateway": "192.168.0.1" }],"#,
        );
        let document = read(&text).unwrap().document;
        let setting = &document.groups[0].profiles[0].subprofiles[0].settings[0];
        let SettingKind::Routes(RoutesSetting { routes }) = &setting.kind else {
            panic!("not a routes setting: {setting:?}");
        };
        assert_eq!(routes.len(), 1);
        let written = Format::CURRENT.to_json(&document).unwrap();
        assert!(written.contains(r#""kind": "routes""#), "{written}");
        assert_eq!(read(&written).unwrap().document, document);

        for (kind, error) in [
            (
                r#""kind": "routes", "routes": [{ "destination": "10.10.5.0/16" }],"#,
                "not the start of its network",
            ),
            (r#""kind": "dns-suffix", "suffix": "a..b","#, "empty part"),
            (r#""kind": "primary-dns-suffix", "suffix": "-a","#, "hyphen"),
            (
                r#""kind": "dns-search-list", "suffixes": ["a", "A"],"#,
                "listed twice",
            ),
            (
                r#""kind": "interface-metric", "metric": 0,"#,
                "must be 1 to 9999",
            ),
            (r#""kind": "netbios", "mode": "off","#, "unknown variant"),
        ] {
            let text = sample_json().replace(
                r#""kind": "test",
                  "value": 7,"#,
                kind,
            );
            let message = error_text(&text);
            assert!(message.contains(error), "{kind}: {message}");
        }
    }

    #[test]
    fn version_6_is_read_without_migration_step() {
        let text = sample_json().replace(
            &format!(r#""schemaVersion": {SCHEMA_VERSION}"#),
            r#""schemaVersion": 6"#,
        );
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.source_version, 6);
        assert_eq!(decoded.document, sample());
    }

    #[test]
    fn version_5_is_read_without_migration_step() {
        let text = sample_json().replace(
            &format!(r#""schemaVersion": {SCHEMA_VERSION}"#),
            r#""schemaVersion": 5"#,
        );
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.source_version, 5);
        assert_eq!(decoded.document, sample());
    }

    #[test]
    fn version_4_is_read_without_migration_step() {
        let text = sample_json().replace(
            &format!(r#""schemaVersion": {SCHEMA_VERSION}"#),
            r#""schemaVersion": 4"#,
        );
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.source_version, 4);
        assert_eq!(decoded.document, sample());
    }

    #[test]
    fn version_3_is_read_without_migration_step() {
        let text = sample_json().replace(
            &format!(r#""schemaVersion": {SCHEMA_VERSION}"#),
            r#""schemaVersion": 3"#,
        );
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.source_version, 3);
        assert_eq!(decoded.document, sample());
    }

    #[test]
    fn version_2_is_read_without_migration_step() {
        let text = sample_json().replace(
            &format!(r#""schemaVersion": {SCHEMA_VERSION}"#),
            r#""schemaVersion": 2"#,
        );
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.source_version, 2);
        assert_eq!(decoded.document, sample());
    }

    #[test]
    fn duplicate_key_is_rejected() {
        let text = sample_json().replace(r#""name": "LAN","#, r#""name": "LAN", "name": "WLAN","#);
        assert!(error_text(&text).contains("duplicate key `name`"));
    }

    #[test]
    fn duplicate_id_is_rejected() {
        let text = sample_json().replace(SUBPROFILE_ID, PROFILE_ID);
        assert!(matches!(
            read(&text),
            Err(FormatError::Invalid(ValidationError::DuplicateId { .. }))
        ));
    }

    #[test]
    fn newer_schema_version_is_rejected() {
        let text = format!(r#"{{"schemaVersion": {}}}"#, SCHEMA_VERSION + 1);
        assert!(matches!(
            read(&text),
            Err(FormatError::NewerSchemaVersion { found, supported })
                if found == u64::from(SCHEMA_VERSION) + 1 && supported == SCHEMA_VERSION
        ));
    }

    #[test]
    fn missing_or_invalid_schema_version_is_rejected() {
        for text in [
            "{}",
            "[]",
            r#"{"schemaVersion": 0}"#,
            r#"{"schemaVersion": -1}"#,
            r#"{"schemaVersion": "1"}"#,
        ] {
            assert!(
                matches!(read(text), Err(FormatError::MissingSchemaVersion)),
                "{text}"
            );
        }
    }

    #[test]
    fn invalid_json_reports_position() {
        let message = error_text("{\n  \"schemaVersion\": 1,\n  oops\n}");
        assert!(message.contains("line 3"), "{message}");
    }

    #[test]
    fn invalid_utf8_is_rejected() {
        assert!(matches!(
            Format::CURRENT.from_json(&[0x7b, 0xff, 0x7d]),
            Err(FormatError::NotUtf8)
        ));
    }

    #[test]
    fn invalid_document_is_not_written() {
        let mut document = sample();
        document.groups[0].id = ItemId::NIL;
        assert!(matches!(
            Format::CURRENT.to_json(&document),
            Err(FormatError::Invalid(ValidationError::NilId { .. }))
        ));
    }

    #[test]
    fn migrations_of_current_format_are_consistent() {
        let mut last = 0;
        for step in MIGRATIONS {
            assert!(step.from > last, "migrations out of order or twice");
            assert!(
                step.from < SCHEMA_VERSION,
                "migration beyond the current version"
            );
            last = step.from;
        }
    }

    // Test format: version 1 called the name of a profile `title`, version
    // 2 changed nothing that needs a step, version 3 is the current model.
    fn rename_title(root: &mut Map<String, Value>) -> Result<(), String> {
        let Some(Value::Array(profiles)) = root.get_mut("profiles") else {
            return Ok(());
        };
        for profile in profiles {
            let profile = profile.as_object_mut().ok_or("profile is no object")?;
            let title = profile
                .shift_remove("title")
                .ok_or("profile without title")?;
            profile.insert("name".to_owned(), title);
        }
        Ok(())
    }

    const TEST_FORMAT: Format = Format::new(
        3,
        &[Migration {
            from: 1,
            apply: rename_title,
        }],
    );

    #[test]
    fn older_file_is_migrated() {
        let text = format!(
            r#"{{"schemaVersion": 1, "profiles": [{{"id": "{PROFILE_ID}", "title": "Old"}}]}}"#
        );
        let decoded = TEST_FORMAT.from_json(text.as_bytes()).unwrap();
        assert_eq!(decoded.source_version, 1);
        assert!(decoded.was_migrated(&TEST_FORMAT));
        assert_eq!(decoded.document.profiles[0].name, "Old");
        assert!(
            TEST_FORMAT
                .to_json(&decoded.document)
                .unwrap()
                .starts_with("{\n  \"schemaVersion\": 3,")
        );
    }

    #[test]
    fn version_without_step_only_raises_the_number() {
        let text = format!(
            r#"{{"schemaVersion": 2, "profiles": [{{"id": "{PROFILE_ID}", "name": "Kept"}}]}}"#
        );
        let decoded = TEST_FORMAT.from_json(text.as_bytes()).unwrap();
        assert_eq!(decoded.source_version, 2);
        assert_eq!(decoded.document.profiles[0].name, "Kept");
    }

    #[test]
    fn failed_migration_step_is_reported() {
        let text = format!(r#"{{"schemaVersion": 1, "profiles": [{{"id": "{PROFILE_ID}"}}]}}"#);
        assert!(matches!(
            TEST_FORMAT.from_json(text.as_bytes()),
            Err(FormatError::Migration { from: 1, ref message }) if message == "profile without title"
        ));
    }

    #[test]
    fn migrated_content_is_read_strictly() {
        let text = format!(
            r#"{{"schemaVersion": 2, "profiles": [{{"id": "{PROFILE_ID}", "name": "P", "extra": 1}}]}}"#
        );
        assert!(
            TEST_FORMAT
                .from_json(text.as_bytes())
                .unwrap_err()
                .to_string()
                .contains("unknown field `extra`")
        );
    }
}
