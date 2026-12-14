// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Use of the profiles: how often each was activated, when last, and when
//! it was last changed. The profile column sorts by it.
//!
//! The service keeps the numbers in a file of their own next to the
//! profile file, so that an activation does not write the profiles. The
//! numbers cost little when lost; the file is therefore read leniently:
//! entries that cannot be read are left out, an unreadable file gives no
//! numbers.

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::profile::{ItemId, ProfileDocument};
use crate::timestamp;

/// Name of the file in the data folder.
pub const FILE_NAME: &str = "statistics.json";

/// Name of the property with the numbers per profile.
const PROFILES: &str = "profiles";

/// The numbers of one profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileStatistics {
    /// Activations that ended with success or warnings.
    #[serde(default)]
    pub activations: u64,
    /// Start of the last of these activations, UTC as in the log
    /// (`yyyy-MM-ddTHH:mm:ss.fffZ`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activated: Option<String>,
    /// When the profile was last saved or added, UTC as in the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_changed: Option<String>,
}

/// The numbers of all profiles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Statistics {
    profiles: BTreeMap<ItemId, ProfileStatistics>,
}

impl Statistics {
    /// Reads the numbers from the JSON value of the file or of the answer
    /// of the service. Never fails: what cannot be read is left out.
    pub fn from_value(value: &Value) -> Self {
        let profiles = value
            .get(PROFILES)
            .and_then(Value::as_object)
            .map(|profiles| {
                profiles
                    .iter()
                    .filter_map(|(id, numbers)| {
                        let id = id.parse::<ItemId>().ok().filter(|id| !id.is_nil())?;
                        let numbers = serde_json::from_value(numbers.clone()).ok()?;
                        Some((id, numbers))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self { profiles }
    }

    /// The numbers as a JSON object, as the file and the service hold them.
    pub fn to_value(&self) -> Map<String, Value> {
        let profiles = self
            .profiles
            .iter()
            .map(|(id, numbers)| {
                let numbers =
                    serde_json::to_value(numbers).expect("the numbers can always be written");
                (id.to_string(), numbers)
            })
            .collect();
        let mut root = Map::new();
        root.insert(PROFILES.to_owned(), Value::Object(profiles));
        root
    }

    /// The numbers of a profile; `None` if it was never activated or
    /// changed since the numbers are kept.
    pub fn get(&self, id: ItemId) -> Option<&ProfileStatistics> {
        self.profiles.get(&id)
    }

    /// Whether there are no numbers at all.
    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    /// Counts an activation of the profile that started at `time`.
    pub fn record_activation(&mut self, id: ItemId, time: SystemTime) {
        let numbers = self.profiles.entry(id).or_default();
        numbers.activations = numbers.activations.saturating_add(1);
        numbers.last_activated = Some(timestamp::format_millis(time));
    }

    /// Notes that the profile was saved or added at `time`.
    pub fn record_change(&mut self, id: ItemId, time: SystemTime) {
        self.profiles.entry(id).or_default().last_changed = Some(timestamp::format_millis(time));
    }

    /// Drops the numbers of profiles the document no longer has. Returns
    /// whether anything was dropped.
    pub fn retain_profiles_of(&mut self, document: &ProfileDocument) -> bool {
        let before = self.profiles.len();
        self.profiles
            .retain(|id, _| document.find_profile(*id).is_some());
        self.profiles.len() != before
    }

    /// Reads the file. A missing or unreadable file gives no numbers.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|value| Self::from_value(&value))
            .unwrap_or_default()
    }

    /// Writes the file: into a temporary file in the same folder first,
    /// then in place of the old one, so that a crash leaves the old or the
    /// new content.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(&Value::Object(self.to_value()))
            .expect("a JSON tree can always be written");
        text.push('\n');
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::profile::Profile;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn activations_and_changes_are_counted_and_round_trip() {
        let id = ItemId::random();
        let mut statistics = Statistics::default();
        assert!(statistics.is_empty());
        statistics.record_activation(id, at(60));
        statistics.record_activation(id, at(120));
        statistics.record_change(id, at(180));
        let numbers = statistics.get(id).unwrap();
        assert_eq!(numbers.activations, 2);
        assert_eq!(
            numbers.last_activated.as_deref(),
            Some("1970-01-01T00:02:00.000Z")
        );
        assert_eq!(
            numbers.last_changed.as_deref(),
            Some("1970-01-01T00:03:00.000Z")
        );
        let value = Value::Object(statistics.to_value());
        assert_eq!(Statistics::from_value(&value), statistics);
    }

    #[test]
    fn unreadable_entries_are_left_out() {
        let id = ItemId::random();
        let value = serde_json::json!({
            "profiles": {
                id.to_string(): {"activations": 3, "future": true},
                "not an id": {"activations": 1},
                ItemId::NIL.to_string(): {"activations": 1},
                ItemId::random().to_string(): {"activations": "many"}
            },
            "other": 1
        });
        let statistics = Statistics::from_value(&value);
        assert_eq!(statistics.profiles.len(), 1);
        assert_eq!(statistics.get(id).unwrap().activations, 3);
        for value in [
            Value::Null,
            serde_json::json!([1]),
            serde_json::json!({"profiles": 2}),
        ] {
            assert!(Statistics::from_value(&value).is_empty());
        }
    }

    #[test]
    fn numbers_of_removed_profiles_are_dropped() {
        let kept = Profile::new("kept");
        let mut statistics = Statistics::default();
        statistics.record_change(kept.id, at(1));
        statistics.record_change(ItemId::random(), at(1));
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![kept.clone()],
        };
        assert!(statistics.retain_profiles_of(&document));
        assert!(!statistics.retain_profiles_of(&document));
        assert!(statistics.get(kept.id).is_some());
    }

    #[test]
    fn the_file_is_written_and_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        assert!(Statistics::load(&path).is_empty());
        let mut statistics = Statistics::default();
        statistics.record_activation(ItemId::random(), at(5));
        statistics.save(&path).unwrap();
        assert_eq!(Statistics::load(&path), statistics);
        std::fs::write(&path, "broken").unwrap();
        assert!(Statistics::load(&path).is_empty());
    }
}
