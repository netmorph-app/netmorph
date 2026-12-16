// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Export and import of groups and profiles as a file.
//!
//! The file is JSON in the format of the profile file with a marker:
//!
//! ```json
//! {"netmorph": "export", "schemaVersion": 14, "groups": [ … ], "profiles": [ … ]}
//! ```
//!
//! Reading follows the strict rules of the profile file and migrates older
//! content, so a file of an older netmorph can be imported. A profile file
//! itself, for example a backup, is read as well. Secrets are never
//! written, see [`SettingKind::remove_secrets`](crate::setting::SettingKind::remove_secrets).
//!
//! An import adds the content below a group or the top level. An imported
//! group or profile with the name of one that is there already is a
//! [`Conflict`], which needs a [`Decision`].

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

use netmorph_i18n::tr;
use serde::Serialize;
use serde_json::Value;

use crate::cipher;
use crate::format::{Format, FormatError};
use crate::profile::{ItemId, ItemKind, Profile, ProfileDocument, ProfileGroup, ValidationError};
use crate::tree::TreeError;

/// Name of the property that marks the content.
const MARKER: &str = "netmorph";

/// Marker of an export.
const EXPORT: &str = "export";

/// Marker of profiles copied to the clipboard, which can be imported too.
const CLIPBOARD_PROFILES: &str = "profiles";

/// File name suggested for an export.
pub const DEFAULT_FILE_NAME: &str = "netmorph-profiles.json";

/// Largest file an import reads, in bytes.
pub const MAX_FILE_SIZE: u64 = 16 * 1024 * 1024;

/// The text of an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// Content of the file.
    pub text: String,
    /// Number of settings a secret was removed from.
    pub removed_secrets: usize,
}

/// Why a file cannot be imported.
#[derive(Debug)]
pub enum ReadError {
    /// The file is not an export of netmorph.
    NotNetmorph,
    /// The file is an encrypted profile file, which only the service reads.
    Encrypted,
    /// The file is an export, but cannot be read, for example because a
    /// newer version wrote it.
    Unreadable(FormatError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotNetmorph => f.write_str(tr!("exchange.the-file-holds-no-profiles")),
            Self::Encrypted => f.write_str(tr!("exchange.the-file-is-an-encrypted")),
            Self::Unreadable(error) => f.write_str(&tr!("common.the-file-cannot-be-read", error)),
        }
    }
}

impl std::error::Error for ReadError {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Out<'a> {
    netmorph: &'static str,
    schema_version: u32,
    groups: &'a [ProfileGroup],
    profiles: &'a [Profile],
}

/// The groups and profiles with the given IDs as a document of their own:
/// groups with everything in them, in the order of the tree. An item inside
/// a selected group comes with its group only.
pub fn selection(document: &ProfileDocument, ids: &[ItemId]) -> Result<ProfileDocument, TreeError> {
    let removed = document.clone().remove_items(ids)?;
    Ok(ProfileDocument {
        groups: removed.groups,
        profiles: removed.profiles,
    })
}

/// Writes the content as an export, without secrets.
pub fn to_text(content: &ProfileDocument) -> Result<Export, FormatError> {
    let mut content = content.clone();
    let removed_secrets = remove_secrets(&mut content);
    content.validate()?;
    let mut text = serde_json::to_string_pretty(&Out {
        netmorph: EXPORT,
        schema_version: Format::CURRENT.version(),
        groups: &content.groups,
        profiles: &content.profiles,
    })?;
    text.push('\n');
    Ok(Export {
        text,
        removed_secrets,
    })
}

/// Removes the secrets of all settings and returns how many settings had
/// one.
fn remove_secrets(document: &mut ProfileDocument) -> usize {
    fn of_level(groups: &mut [ProfileGroup], profiles: &mut [Profile]) -> usize {
        let mut count = 0;
        for group in groups {
            count += of_level(&mut group.groups, &mut group.profiles);
        }
        for setting in profiles
            .iter_mut()
            .flat_map(|profile| &mut profile.subprofiles)
            .flat_map(|subprofile| &mut subprofile.settings)
        {
            count += usize::from(setting.kind.remove_secrets());
        }
        count
    }
    of_level(&mut document.groups, &mut document.profiles)
}

/// Reads an export or a profile file. The IDs are taken as they are; see
/// [`renew_ids`].
pub fn read(bytes: &[u8]) -> Result<ProfileDocument, ReadError> {
    if cipher::is_encrypted(bytes) {
        return Err(ReadError::Encrypted);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ReadError::NotNetmorph)?;
    let text = text.trim_start_matches('\u{feff}').trim();
    let Ok(Value::Object(mut root)) = serde_json::from_str::<Value>(text) else {
        return Err(ReadError::NotNetmorph);
    };
    match root.remove(MARKER) {
        // A profile file has no marker, but a schema version.
        None if root.contains_key("schemaVersion") => {}
        Some(Value::String(marker)) if marker == EXPORT || marker == CLIPBOARD_PROFILES => {}
        _ => return Err(ReadError::NotNetmorph),
    }
    // What is left is a profile file, so that its strict reading and its
    // migrations apply.
    let bytes = serde_json::to_vec(&Value::Object(root)).expect("JSON can always be written");
    Format::CURRENT
        .from_json(&bytes)
        .map(|decoded| decoded.document)
        .map_err(ReadError::Unreadable)
}

/// Reads the file of an export or a profile file, see [`read`]. The error
/// is a text for the user.
pub fn read_file(path: &Path) -> Result<ProfileDocument, String> {
    let size = fs::metadata(path)
        .map_err(|error| tr!("common.the-file-cannot-be-read", error))?
        .len();
    if size > MAX_FILE_SIZE {
        return Err(tr!(
            "exchange.the-file-is-larger-than",
            max_file_size = MAX_FILE_SIZE / (1024 * 1024)
        ));
    }
    let bytes = fs::read(path).map_err(|error| tr!("common.the-file-cannot-be-read", error))?;
    read(&bytes).map_err(|error| error.to_string())
}

/// Writes the text of an export to a file. Without `overwrite` a file that
/// exists is an error of the kind [`io::ErrorKind::AlreadyExists`].
pub fn write_file(path: &Path, text: &str, overwrite: bool) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    if overwrite {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Gives every group, profile and subprofile a new ID, so that the content
/// can be added to any document.
pub fn renew_ids(document: &mut ProfileDocument) {
    fn of_level(groups: &mut [ProfileGroup], profiles: &mut [Profile]) {
        for group in groups {
            group.id = ItemId::random();
            of_level(&mut group.groups, &mut group.profiles);
        }
        for profile in profiles {
            profile.id = ItemId::random();
            for subprofile in &mut profile.subprofiles {
                subprofile.id = ItemId::random();
            }
        }
    }
    of_level(&mut document.groups, &mut document.profiles);
}

/// An imported group or profile with the name of one that is there already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// ID of the imported group or profile.
    pub id: ItemId,
    /// Whether it is a group or a profile.
    pub kind: ItemKind,
    /// Its name.
    pub name: String,
    /// ID of the group or profile that is there already.
    pub existing: ItemId,
    /// Names of the groups from the top down to the place of both; empty on
    /// the top level.
    pub place: Vec<String>,
    /// The imported group this one is in, if the conflict only arises when
    /// that group is merged into the one that is there.
    pub inside: Option<ItemId>,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} '{}'", self.kind, self.name)?;
        if self.place.is_empty() {
            f.write_str(tr!("exchange.on-the-top-level"))
        } else {
            f.write_str(&tr!("exchange.in-group", place = self.place.join(" / ")))
        }
    }
}

/// What an import does with a [`Conflict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// A profile replaces the one that is there, which keeps its ID. The
    /// content of a group goes into the group that is there.
    Replace,
    /// The imported item is added with another name, "<name> 2".
    KeepBoth,
    /// The imported item is left out, a group with everything in it.
    Skip,
}

/// Collects the decisions for the conflicts that count: `choose` is asked
/// for every conflict except those inside a group that is not merged.
/// `None` from `choose` gives up and returns `None`.
pub fn decide(
    conflicts: &[Conflict],
    mut choose: impl FnMut(&Conflict) -> Option<Decision>,
) -> Option<HashMap<ItemId, Decision>> {
    let mut decisions = HashMap::new();
    for conflict in conflicts {
        if conflict
            .inside
            .is_none_or(|group| decisions.get(&group) == Some(&Decision::Replace))
        {
            decisions.insert(conflict.id, choose(conflict)?);
        }
    }
    Some(decisions)
}

/// Why an import was refused. The document is unchanged then.
#[derive(Debug)]
pub enum MergeError {
    /// The group to import into does not exist.
    Tree(TreeError),
    /// A conflict has no decision.
    Undecided(Conflict),
    /// The document would be invalid, for example because an imported ID is
    /// in use already.
    Invalid(ValidationError),
}

impl fmt::Display for MergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tree(error) => error.fmt(f),
            Self::Undecided(conflict) => {
                f.write_str(&tr!("exchange.exists-already-and-nothing-says", conflict))
            }
            Self::Invalid(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for MergeError {}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Merged {
    /// Number of groups added.
    pub added_groups: usize,
    /// IDs of the profiles added, those in added groups included.
    pub added: Vec<ItemId>,
    /// IDs of the profiles replaced.
    pub replaced: Vec<ItemId>,
    /// Number of profiles left out, those in groups left out included.
    pub skipped: usize,
}

impl Merged {
    /// The profiles added or replaced.
    pub fn changed(&self) -> Vec<ItemId> {
        self.added.iter().chain(&self.replaced).copied().collect()
    }

    /// Whether the import changes nothing: everything was left out.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.replaced.is_empty() && self.added_groups == 0
    }

    /// The result in words, e.g. `3 profiles added, 1 replaced, 2 skipped`.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        let added = self.added.len();
        if added > 0 || (self.replaced.is_empty() && self.added_groups == 0) {
            parts.push(if added == 1 {
                tr!("exchange.1-profile-added").to_owned()
            } else {
                tr!("exchange.profiles-added", count = added)
            });
        }
        if self.added_groups > 0 {
            parts.push(if self.added_groups == 1 {
                tr!("exchange.1-group-added").to_owned()
            } else {
                tr!("exchange.groups-added", count = self.added_groups)
            });
        }
        if !self.replaced.is_empty() {
            parts.push(tr!("exchange.replaced", count = self.replaced.len()));
        }
        if self.skipped > 0 {
            parts.push(tr!("exchange.skipped", skipped = self.skipped));
        }
        parts.join(", ")
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `base`, or `base 2`, `base 3` … if the name is taken.
fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !taken(name))
        .expect("some number is free")
}

/// Names of the groups from the top down to `group`.
fn place_of(document: &ProfileDocument, group: Option<ItemId>) -> Result<Vec<String>, TreeError> {
    let Some(id) = group else {
        return Ok(Vec::new());
    };
    let found = document
        .find_group(id)
        .ok_or(TreeError::GroupNotFound(id))?;
    let mut place: Vec<String> = document
        .groups_above(id)
        .iter()
        .map(|group| group.name.clone())
        .collect();
    place.push(found.name.clone());
    Ok(place)
}

/// The conflicts of importing `import` into `target`, the top level for
/// `None`, in the order of the import: groups before profiles, the
/// conflicts inside a group right after the group. Those inside a group
/// only count if the group gets [`Decision::Replace`].
pub fn conflicts(
    document: &ProfileDocument,
    target: Option<ItemId>,
    import: &ProfileDocument,
) -> Result<Vec<Conflict>, TreeError> {
    fn of_level(
        groups: &[ProfileGroup],
        profiles: &[Profile],
        import_groups: &[ProfileGroup],
        import_profiles: &[Profile],
        place: &[String],
        inside: Option<ItemId>,
        out: &mut Vec<Conflict>,
    ) {
        for group in import_groups {
            if let Some(existing) = groups.iter().find(|g| same_name(&g.name, &group.name)) {
                out.push(Conflict {
                    id: group.id,
                    kind: ItemKind::Group,
                    name: group.name.clone(),
                    existing: existing.id,
                    place: place.to_vec(),
                    inside,
                });
                let mut inner = place.to_vec();
                inner.push(existing.name.clone());
                of_level(
                    &existing.groups,
                    &existing.profiles,
                    &group.groups,
                    &group.profiles,
                    &inner,
                    Some(group.id),
                    out,
                );
            }
        }
        for profile in import_profiles {
            if let Some(existing) = profiles.iter().find(|p| same_name(&p.name, &profile.name)) {
                out.push(Conflict {
                    id: profile.id,
                    kind: ItemKind::Profile,
                    name: profile.name.clone(),
                    existing: existing.id,
                    place: place.to_vec(),
                    inside,
                });
            }
        }
    }
    let place = place_of(document, target)?;
    let (groups, profiles) = match target.and_then(|id| document.find_group(id)) {
        Some(group) => (&group.groups, &group.profiles),
        None => (&document.groups, &document.profiles),
    };
    let mut out = Vec::new();
    of_level(
        groups,
        profiles,
        &import.groups,
        &import.profiles,
        &place,
        None,
        &mut out,
    );
    Ok(out)
}

/// Adds the content of `import` to `target`, the top level for `None`,
/// groups after the groups and profiles after the profiles that are there.
/// Every conflict, see [`conflicts`], needs a decision by the ID of the
/// imported item. The IDs of the import must not be in use, see
/// [`renew_ids`]. The change succeeds completely or leaves the document as
/// it was.
pub fn merge(
    document: &mut ProfileDocument,
    target: Option<ItemId>,
    import: ProfileDocument,
    decisions: &HashMap<ItemId, Decision>,
) -> Result<Merged, MergeError> {
    struct Run<'a> {
        decisions: &'a HashMap<ItemId, Decision>,
        merged: Merged,
    }

    impl Run<'_> {
        fn decision(
            &self,
            id: ItemId,
            kind: ItemKind,
            name: &str,
            existing: ItemId,
            place: &[String],
        ) -> Result<Decision, MergeError> {
            self.decisions.get(&id).copied().ok_or_else(|| {
                MergeError::Undecided(Conflict {
                    id,
                    kind,
                    name: name.to_owned(),
                    existing,
                    place: place.to_vec(),
                    inside: None,
                })
            })
        }

        fn level(
            &mut self,
            groups: &mut Vec<ProfileGroup>,
            profiles: &mut Vec<Profile>,
            import: ProfileDocument,
            place: &[String],
        ) -> Result<(), MergeError> {
            // Only what was there before the import is a conflict; the
            // items of the import may share names among themselves.
            let (group_count, profile_count) = (groups.len(), profiles.len());
            for mut group in import.groups {
                let existing = groups[..group_count]
                    .iter()
                    .position(|g| same_name(&g.name, &group.name));
                let Some(index) = existing else {
                    self.add_group(groups, group);
                    continue;
                };
                let existing = groups[index].id;
                match self.decision(group.id, ItemKind::Group, &group.name, existing, place)? {
                    Decision::Replace => {
                        let mut inner = place.to_vec();
                        inner.push(groups[index].name.clone());
                        let content = ProfileDocument {
                            groups: group.groups,
                            profiles: group.profiles,
                        };
                        let into = &mut groups[index];
                        self.level(&mut into.groups, &mut into.profiles, content, &inner)?;
                    }
                    Decision::KeepBoth => {
                        group.name = unique(&group.name, |name| {
                            groups.iter().any(|g| same_name(&g.name, name))
                        });
                        self.add_group(groups, group);
                    }
                    Decision::Skip => self.merged.skipped += group.profile_count(),
                }
            }
            for mut profile in import.profiles {
                let existing = profiles[..profile_count]
                    .iter()
                    .position(|p| same_name(&p.name, &profile.name));
                let Some(index) = existing else {
                    self.merged.added.push(profile.id);
                    profiles.push(profile);
                    continue;
                };
                let existing = profiles[index].id;
                match self.decision(
                    profile.id,
                    ItemKind::Profile,
                    &profile.name,
                    existing,
                    place,
                )? {
                    Decision::Replace => {
                        profile.id = existing;
                        self.merged.replaced.push(existing);
                        profiles[index] = profile;
                    }
                    Decision::KeepBoth => {
                        profile.name = unique(&profile.name, |name| {
                            profiles.iter().any(|p| same_name(&p.name, name))
                        });
                        self.merged.added.push(profile.id);
                        profiles.push(profile);
                    }
                    Decision::Skip => self.merged.skipped += 1,
                }
            }
            Ok(())
        }

        fn add_group(&mut self, groups: &mut Vec<ProfileGroup>, group: ProfileGroup) {
            self.merged.added_groups += 1 + group.group_count();
            self.merged
                .added
                .extend(group.all_profiles().iter().map(|profile| profile.id));
            groups.push(group);
        }
    }

    let place = place_of(document, target).map_err(MergeError::Tree)?;
    let mut copy = document.clone();
    let mut run = Run {
        decisions,
        merged: Merged::default(),
    };
    let level = copy.level_mut(target).map_err(MergeError::Tree)?;
    run.level(level.groups, level.profiles, import, &place)?;
    copy.validate().map_err(MergeError::Invalid)?;
    *document = copy;
    Ok(run.merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Subprofile;
    use crate::setting::{Setting, SettingKind, TestSetting};

    fn profile(name: &str, value: u32) -> Profile {
        let mut profile = Profile::new(name);
        let mut lan = Subprofile::new("LAN");
        lan.settings
            .push(Setting::new(SettingKind::Test(TestSetting::new(value))));
        profile.subprofiles.push(lan);
        profile
    }

    /// Customer A (Hall 1 (M1), M2), Customer B, top level: Office.
    fn document() -> ProfileDocument {
        let mut hall = ProfileGroup::new("Hall 1");
        hall.profiles.push(profile("M1", 1));
        let mut customer = ProfileGroup::new("Customer A");
        customer.groups.push(hall);
        customer.profiles.push(profile("M2", 2));
        ProfileDocument {
            groups: vec![customer, ProfileGroup::new("Customer B")],
            profiles: vec![profile("Office", 3)],
        }
    }

    /// The names of the tree, groups with their content in brackets.
    fn names(document: &ProfileDocument) -> String {
        fn level(groups: &[ProfileGroup], profiles: &[Profile]) -> Vec<String> {
            let mut out: Vec<String> = groups
                .iter()
                .map(|group| {
                    format!(
                        "{}[{}]",
                        group.name,
                        level(&group.groups, &group.profiles).join(", ")
                    )
                })
                .collect();
            out.extend(profiles.iter().map(|profile| profile.name.clone()));
            out
        }
        level(&document.groups, &document.profiles).join(", ")
    }

    fn value_of(profile: &Profile) -> u32 {
        match &profile.subprofiles[0].settings[0].kind {
            SettingKind::Test(test) => test.value,
            other => panic!("unexpected {other:?}"),
        }
    }

    fn renewed(mut document: ProfileDocument) -> ProfileDocument {
        renew_ids(&mut document);
        document
    }

    fn all(conflicts: &[Conflict], decision: Decision) -> HashMap<ItemId, Decision> {
        conflicts
            .iter()
            .map(|conflict| (conflict.id, decision))
            .collect()
    }

    #[test]
    fn everything_round_trips_through_the_file() {
        let document = document();
        let export = to_text(&document).unwrap();
        assert!(export.text.contains("\"netmorph\": \"export\""));
        assert_eq!(export.removed_secrets, 0);
        assert_eq!(read(export.text.as_bytes()).unwrap(), document);
    }

    #[test]
    fn selection_takes_groups_with_content_and_single_profiles() {
        let document = document();
        let hall = document.groups[0].groups[0].id;
        let m1 = document.groups[0].groups[0].profiles[0].id;
        let office = document.profiles[0].id;
        let selected = selection(&document, &[office, m1, hall]).unwrap();
        assert_eq!(names(&selected), "Hall 1[M1], Office");
        let customer = document.groups[0].id;
        let selected = selection(&document, &[customer]).unwrap();
        assert_eq!(names(&selected), "Customer A[Hall 1[M1], M2]");
        assert!(matches!(
            selection(&document, &[ItemId::random()]),
            Err(TreeError::ItemNotFound(_))
        ));
    }

    #[test]
    fn an_encrypted_profile_file_is_named() {
        let sealed = cipher::seal(&cipher::TestCipher(1), b"{}").unwrap();
        assert!(matches!(read(&sealed), Err(ReadError::Encrypted)));
    }

    #[test]
    fn secrets_are_not_exported() {
        let mut document = document();
        let mut secret = TestSetting::new(9);
        secret.secret = Some("hunter2".to_owned());
        document.profiles[0].subprofiles[0]
            .settings
            .push(Setting::new(SettingKind::TestUser(secret)));
        document.groups[0].groups[0].profiles[0].subprofiles[0].settings[0].kind =
            SettingKind::Test(TestSetting {
                value: 1,
                secret: Some("hunter3".to_owned()),
            });
        let export = to_text(&document).unwrap();
        assert_eq!(export.removed_secrets, 2);
        assert!(!export.text.contains("hunter"));
        assert!(!export.text.contains("secret"));
        // The document itself keeps them.
        assert!(
            serde_json::to_string(&document)
                .unwrap()
                .contains("hunter2")
        );
        let read = read(export.text.as_bytes()).unwrap();
        assert_eq!(value_of(&read.groups[0].groups[0].profiles[0]), 1);
    }

    #[test]
    fn profile_files_and_older_exports_are_read() {
        let document = document();
        let file = Format::CURRENT.to_json(&document).unwrap();
        assert_eq!(read(file.as_bytes()).unwrap(), document);
        let with_bom = format!("\u{feff}{file}");
        assert_eq!(read(with_bom.as_bytes()).unwrap(), document);
        let old = r#"{"netmorph": "export", "schemaVersion": 1, "profiles": []}"#;
        assert_eq!(read(old.as_bytes()).unwrap(), ProfileDocument::default());
        let copied = crate::clipboard::profiles_to_text(&document.profiles);
        assert_eq!(read(copied.as_bytes()).unwrap().profiles, document.profiles);
    }

    #[test]
    fn foreign_and_newer_files_are_refused() {
        for text in [
            "",
            "192.168.0.1",
            "[1]",
            r#"{"profiles": []}"#,
            r#"{"netmorph": "settings", "schemaVersion": 1, "settings": []}"#,
            r#"{"netmorph": 1, "schemaVersion": 1}"#,
        ] {
            assert!(
                matches!(read(text.as_bytes()), Err(ReadError::NotNetmorph)),
                "{text}"
            );
        }
        assert!(matches!(read(&[0xff, 0xfe]), Err(ReadError::NotNetmorph)));
        let newer = format!(
            r#"{{"netmorph": "export", "schemaVersion": {}, "profiles": []}}"#,
            Format::CURRENT.version() + 1
        );
        let extra = r#"{"netmorph": "export", "schemaVersion": 1, "profiles": [], "extra": 1}"#;
        for text in [newer.as_str(), extra] {
            assert!(
                matches!(read(text.as_bytes()), Err(ReadError::Unreadable(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn import_without_conflicts_adds_groups_and_profiles() {
        let mut document = document();
        let customer_b = document.groups[1].id;
        let mut line = ProfileGroup::new("Line 1");
        line.profiles.push(profile("Robot", 7));
        let import = ProfileDocument {
            groups: vec![line],
            profiles: vec![profile("Office", 8)],
        };
        assert!(
            conflicts(&document, Some(customer_b), &import)
                .unwrap()
                .is_empty()
        );
        let merged = merge(
            &mut document,
            Some(customer_b),
            import.clone(),
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(
            names(&document),
            "Customer A[Hall 1[M1], M2], Customer B[Line 1[Robot], Office], Office"
        );
        assert_eq!(merged.added_groups, 1);
        assert_eq!(
            merged.added,
            [import.groups[0].profiles[0].id, import.profiles[0].id]
        );
        assert_eq!(merged.describe(), "2 profiles added, 1 group added");
    }

    #[test]
    fn conflicts_are_found_by_name_also_inside_groups() {
        let document = document();
        let mut import = renewed(document.clone());
        import.groups[0].name = "customer a".to_owned();
        import.groups[0].profiles.push(profile("M3", 5));
        let found = conflicts(&document, None, &import).unwrap();
        let listed: Vec<String> = found.iter().map(ToString::to_string).collect();
        assert_eq!(
            listed,
            [
                "group 'customer a' on the top level",
                "group 'Hall 1' in 'Customer A'",
                "profile 'M1' in 'Customer A / Hall 1'",
                "profile 'M2' in 'Customer A'",
                "group 'Customer B' on the top level",
                "profile 'Office' on the top level",
            ]
        );
        assert_eq!(found[0].inside, None);
        assert_eq!(found[1].inside, Some(import.groups[0].id));
        assert_eq!(found[2].inside, Some(import.groups[0].groups[0].id));
        assert_eq!(
            found[2].existing,
            document.groups[0].groups[0].profiles[0].id
        );
        // Inside a group the same names are conflicts there.
        let hall = document.groups[0].groups[0].id;
        let import = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![profile("M1", 1), profile("M2", 2)],
        };
        let found = conflicts(&document, Some(hall), &import).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].place, ["Customer A", "Hall 1"]);
    }

    #[test]
    fn replace_merges_groups_and_keeps_the_id_of_a_profile() {
        let mut document = document();
        let original = document.clone();
        let mut import = renewed(document.clone());
        import.groups[0].groups[0].profiles[0] = profile("M1", 100);
        import.groups[0].profiles.push(profile("M3", 5));
        let found = conflicts(&document, None, &import).unwrap();
        let merged = merge(&mut document, None, import, &all(&found, Decision::Replace)).unwrap();
        assert_eq!(
            names(&document),
            "Customer A[Hall 1[M1], M2, M3], Customer B[], Office"
        );
        let m1 = &document.groups[0].groups[0].profiles[0];
        assert_eq!(m1.id, original.groups[0].groups[0].profiles[0].id);
        assert_eq!(value_of(m1), 100);
        assert_eq!(document.groups[0].id, original.groups[0].id);
        assert_eq!(merged.replaced.len(), 3);
        assert_eq!(merged.added.len(), 1);
        assert_eq!(merged.added_groups, 0);
        assert_eq!(merged.describe(), "1 profile added, 3 replaced");
    }

    #[test]
    fn keep_both_renames_and_skip_leaves_out() {
        let mut document = document();
        let import = renewed(document.clone());
        let found = conflicts(&document, None, &import).unwrap();
        let mut decisions = all(&found, Decision::KeepBoth);
        // Customer B is left out.
        decisions.insert(import.groups[1].id, Decision::Skip);
        let merged = merge(&mut document, None, import, &decisions).unwrap();
        assert_eq!(
            names(&document),
            "Customer A[Hall 1[M1], M2], Customer B[], Customer A 2[Hall 1[M1], M2], Office, Office 2"
        );
        assert_eq!(merged.added_groups, 2);
        assert_eq!(merged.added.len(), 3);
        assert_eq!(merged.skipped, 0);

        // A skipped group counts its profiles.
        let import = renewed(self::document());
        let found = conflicts(&document, None, &import).unwrap();
        let before = document.clone();
        let merged = merge(&mut document, None, import, &all(&found, Decision::Skip)).unwrap();
        assert_eq!(document, before);
        assert_eq!(merged.skipped, 3);
        assert_eq!(merged.describe(), "0 profiles added, 3 skipped");
        assert!(merged.is_empty());
    }

    #[test]
    fn files_are_written_and_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.json");
        let document = document();
        let export = to_text(&document).unwrap();
        write_file(&path, &export.text, false).unwrap();
        assert_eq!(read_file(&path).unwrap(), document);
        let again = write_file(&path, "{}", false).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(read_file(&path).unwrap(), document);
        write_file(&path, "{}", true).unwrap();
        assert_eq!(
            read_file(&path).unwrap_err(),
            "the file holds no profiles of netmorph"
        );
        assert!(
            read_file(&dir.path().join("missing.json"))
                .unwrap_err()
                .starts_with("the file cannot be read: ")
        );
    }

    #[test]
    fn decisions_are_asked_only_where_they_count() {
        let document = document();
        let import = renewed(document.clone());
        let found = conflicts(&document, None, &import).unwrap();
        // Customer A is merged, Hall 1 in it is kept twice: M1 is not asked.
        let mut asked = Vec::new();
        let decisions = decide(&found, |conflict| {
            asked.push(conflict.name.clone());
            Some(match conflict.name.as_str() {
                "Customer A" => Decision::Replace,
                "Hall 1" => Decision::KeepBoth,
                _ => Decision::Skip,
            })
        })
        .unwrap();
        assert_eq!(
            asked,
            ["Customer A", "Hall 1", "M2", "Customer B", "Office"]
        );
        let mut merged = document.clone();
        merge(&mut merged, None, import, &decisions).unwrap();
        assert_eq!(
            names(&merged),
            "Customer A[Hall 1[M1], Hall 1 2[M1], M2], Customer B[], Office"
        );
        assert_eq!(decide(&found, |_| None), None);
    }

    #[test]
    fn items_of_the_import_with_the_same_name_do_not_conflict() {
        let mut document = ProfileDocument::default();
        let import = ProfileDocument {
            groups: vec![ProfileGroup::new("A"), ProfileGroup::new("A")],
            profiles: vec![profile("P", 1), profile("P", 2)],
        };
        assert!(conflicts(&document, None, &import).unwrap().is_empty());
        merge(&mut document, None, import, &HashMap::new()).unwrap();
        assert_eq!(names(&document), "A[], A[], P, P");
    }

    #[test]
    fn refused_imports_change_nothing() {
        let mut document = document();
        let before = document.clone();
        // No decision.
        let import = renewed(document.clone());
        let error = merge(&mut document, None, import, &HashMap::new()).unwrap_err();
        assert!(matches!(&error, MergeError::Undecided(conflict) if conflict.name == "Customer A"));
        assert_eq!(
            error.to_string(),
            "group 'Customer A' on the top level exists already and nothing says what to do"
        );
        // A decision for the group, none for what is in it.
        let import = renewed(document.clone());
        let decisions = HashMap::from([(import.groups[0].id, Decision::Replace)]);
        assert!(matches!(
            merge(&mut document, None, import, &decisions),
            Err(MergeError::Undecided(_))
        ));
        // IDs in use.
        let import = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![document.profiles[0].clone()],
        };
        let decisions = HashMap::from([(import.profiles[0].id, Decision::KeepBoth)]);
        assert!(matches!(
            merge(&mut document, None, import, &decisions),
            Err(MergeError::Invalid(_))
        ));
        // Unknown group.
        assert!(matches!(
            merge(
                &mut document,
                Some(ItemId::random()),
                ProfileDocument::default(),
                &HashMap::new()
            ),
            Err(MergeError::Tree(TreeError::GroupNotFound(_)))
        ));
        assert!(conflicts(&document, Some(ItemId::random()), &before).is_err());
        assert_eq!(document, before);
    }
}
