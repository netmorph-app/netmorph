// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Profile model: groups, profiles, subprofiles and settings.
//!
//! Groups nest and hold profiles. A profile is an ordered list of
//! subprofiles, a subprofile an ordered list of settings. Subprofiles and
//! settings carry an `apply` flag; an activation applies a setting only if
//! both flags are set. The JSON format is described in
//! `docs/profile-store.md`.

use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::adapter::AdapterReference;
use crate::automation::Automation;
use crate::setting::{MAX_DELAY_SECONDS, Setting, SettingIssue};

/// Stable ID of a group, profile or subprofile.
///
/// It stays the same when the item is renamed or moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(Uuid);

impl ItemId {
    /// Creates a new random ID.
    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }

    /// The nil ID (all zeros). It is not a valid ID of an item.
    pub const NIL: Self = Self(Uuid::nil());

    /// Whether this is the nil ID.
    pub fn is_nil(&self) -> bool {
        self.0.is_nil()
    }

    /// The ID of this item as a central one, see [`crate::central`]: the
    /// same on every computer and different from this one.
    pub(crate) fn as_central(self) -> Self {
        /// Any fixed value; it never changes, because shortcuts and
        /// statistics use the result.
        const MASK: u128 = 0x6f1d_93c2_58ab_0e74_0d36_b1e9_4c87_25fa;
        Self(Uuid::from_u128(self.0.as_u128() ^ MASK))
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

impl FromStr for ItemId {
    type Err = uuid::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// All groups and profiles. This is the content of the profile file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileDocument {
    /// Top level groups.
    #[serde(default)]
    pub groups: Vec<ProfileGroup>,
    /// Profiles outside any group.
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

/// Group of profiles. Groups can contain further groups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileGroup {
    /// Stable ID.
    pub id: ItemId,
    /// Name shown to the user.
    pub name: String,
    /// Groups inside this group, shown before the profiles.
    #[serde(default)]
    pub groups: Vec<ProfileGroup>,
    /// Profiles in this group.
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

impl ProfileGroup {
    /// Creates an empty group with a new ID.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: ItemId::random(),
            name: name.into(),
            groups: Vec::new(),
            profiles: Vec::new(),
        }
    }
}

/// Profile: what an activation applies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    /// Stable ID.
    pub id: ItemId,
    /// Name shown to the user.
    pub name: String,
    /// Free text note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the profile is activated automatically; without it only by the
    /// user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<Automation>,
    /// Subprofiles in the order they are applied.
    #[serde(default)]
    pub subprofiles: Vec<Subprofile>,
}

impl Profile {
    /// Creates a profile without subprofiles and with a new ID.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: ItemId::random(),
            name: name.into(),
            note: None,
            automation: None,
            subprofiles: Vec::new(),
        }
    }

    /// Settings an activation applies, in order: those whose own `apply`
    /// flag and whose subprofile's `apply` flag are both set.
    pub fn settings_to_apply(&self) -> impl Iterator<Item = SelectedSetting<'_>> {
        self.subprofiles
            .iter()
            .filter(|subprofile| subprofile.apply)
            .flat_map(|subprofile| {
                subprofile
                    .settings
                    .iter()
                    .filter(|setting| setting.apply)
                    .map(move |setting| SelectedSetting {
                        subprofile,
                        setting,
                    })
            })
    }
}

/// Part of a profile, for example the settings of one network adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subprofile {
    /// Stable ID.
    pub id: ItemId,
    /// Name shown to the user.
    pub name: String,
    /// Whether an activation applies the settings of this subprofile.
    pub apply: bool,
    /// Network adapter the settings of this subprofile apply to. Settings
    /// that do not concern an adapter ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterReference>,
    /// Settings in the order they are applied.
    #[serde(default)]
    pub settings: Vec<Setting>,
}

impl Subprofile {
    /// Creates an applied subprofile without settings and with a new ID.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: ItemId::random(),
            name: name.into(),
            apply: true,
            adapter: None,
            settings: Vec::new(),
        }
    }
}

/// A setting chosen for an activation, with the subprofile it belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectedSetting<'a> {
    /// Subprofile that contains the setting.
    pub subprofile: &'a Subprofile,
    /// The setting.
    pub setting: &'a Setting,
}

/// Kind of item that carries an ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// [`ProfileGroup`]
    Group,
    /// [`Profile`]
    Profile,
    /// [`Subprofile`]
    Subprofile,
}

impl fmt::Display for ItemKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Group => tr!("common.group-lower"),
            Self::Profile => tr!("profile.profile"),
            Self::Subprofile => tr!("profile.subprofile"),
        })
    }
}

/// A rule of the document that the JSON structure cannot express.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// An item has the nil ID.
    NilId {
        /// Kind of the item.
        kind: ItemKind,
        /// Name of the item.
        name: String,
    },
    /// An ID is used by more than one item.
    DuplicateId {
        /// Kind of the second item with this ID.
        kind: ItemKind,
        /// Name of the second item with this ID.
        name: String,
        /// The ID.
        id: ItemId,
    },
    /// A setting has a delay beyond [`MAX_DELAY_SECONDS`].
    DelayOutOfRange {
        /// Name of the profile.
        profile: String,
        /// Name of the subprofile.
        subprofile: String,
        /// The delay in seconds.
        seconds: i32,
    },
    /// The content of a setting has an error, see
    /// [`SettingKind::validate`](crate::setting::SettingKind::validate).
    InvalidSetting {
        /// Name of the profile.
        profile: String,
        /// Name of the subprofile.
        subprofile: String,
        /// Kind of the setting.
        kind: &'static str,
        /// The first error.
        message: String,
    },
    /// The conditions of a profile have an error, see
    /// [`Automation::problem`].
    InvalidAutomation {
        /// Name of the profile.
        profile: String,
        /// The error.
        message: String,
    },
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NilId { kind, name } => f.write_str(&tr!("profile.has-the-nil-id", kind, name)),
            Self::DuplicateId { kind, name, id } => {
                f.write_str(&tr!("profile.uses-the-id-a-second", kind, name, id))
            }
            Self::DelayOutOfRange {
                profile,
                subprofile,
                seconds,
            } => f.write_str(&tr!(
                "profile.a-setting-of-subprofile-in",
                subprofile,
                profile,
                seconds,
                max_delay_seconds = MAX_DELAY_SECONDS
            )),
            Self::InvalidSetting {
                profile,
                subprofile,
                kind,
                message,
            } => f.write_str(&tr!(
                "profile.setting-of-subprofile-in-profile",
                kind,
                subprofile,
                profile,
                message
            )),
            Self::InvalidAutomation { profile, message } => {
                f.write_str(&tr!("profile.automation-of-profile", profile, message))
            }
        }
    }
}

impl std::error::Error for ValidationError {}

impl ProfileDocument {
    /// Checks that every group, profile and subprofile has its own non-nil ID,
    /// that every delay is within [`MAX_DELAY_SECONDS`] and that no setting
    /// has an error.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let mut ids = HashSet::new();
        check_groups(&self.groups, &mut ids)?;
        check_profiles(&self.profiles, &mut ids)
    }

    /// All profiles, depth first: within a group the profiles of its
    /// subgroups come first, top level profiles last.
    pub fn all_profiles(&self) -> Vec<&Profile> {
        fn collect<'a>(groups: &'a [ProfileGroup], out: &mut Vec<&'a Profile>) {
            for group in groups {
                collect(&group.groups, out);
                out.extend(&group.profiles);
            }
        }
        let mut out = Vec::new();
        collect(&self.groups, &mut out);
        out.extend(&self.profiles);
        out
    }

    /// The profile with the given ID, wherever it is in the tree.
    pub fn find_profile(&self, id: ItemId) -> Option<&Profile> {
        self.all_profiles()
            .into_iter()
            .find(|profile| profile.id == id)
    }
}

fn check_id(
    id: ItemId,
    kind: ItemKind,
    name: &str,
    ids: &mut HashSet<ItemId>,
) -> Result<(), ValidationError> {
    if id.is_nil() {
        return Err(ValidationError::NilId {
            kind,
            name: name.to_owned(),
        });
    }
    if !ids.insert(id) {
        return Err(ValidationError::DuplicateId {
            kind,
            name: name.to_owned(),
            id,
        });
    }
    Ok(())
}

fn check_groups(groups: &[ProfileGroup], ids: &mut HashSet<ItemId>) -> Result<(), ValidationError> {
    for group in groups {
        check_id(group.id, ItemKind::Group, &group.name, ids)?;
        check_groups(&group.groups, ids)?;
        check_profiles(&group.profiles, ids)?;
    }
    Ok(())
}

fn check_profiles(profiles: &[Profile], ids: &mut HashSet<ItemId>) -> Result<(), ValidationError> {
    for profile in profiles {
        check_id(profile.id, ItemKind::Profile, &profile.name, ids)?;
        if let Some(message) = profile.automation.as_ref().and_then(Automation::problem) {
            return Err(ValidationError::InvalidAutomation {
                profile: profile.name.clone(),
                message,
            });
        }
        for subprofile in &profile.subprofiles {
            check_id(subprofile.id, ItemKind::Subprofile, &subprofile.name, ids)?;
            if let Some(setting) = subprofile
                .settings
                .iter()
                .find(|setting| setting.delay_seconds.abs() > MAX_DELAY_SECONDS)
            {
                return Err(ValidationError::DelayOutOfRange {
                    profile: profile.name.clone(),
                    subprofile: subprofile.name.clone(),
                    seconds: setting.delay_seconds,
                });
            }
            for setting in &subprofile.settings {
                if let Some(error) = setting
                    .kind
                    .validate()
                    .into_iter()
                    .find(SettingIssue::is_error)
                {
                    return Err(ValidationError::InvalidSetting {
                        profile: profile.name.clone(),
                        subprofile: subprofile.name.clone(),
                        kind: setting.kind.name(),
                        message: error.message,
                    });
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setting::{SettingKind, TestSetting};

    fn setting(value: u32, apply: bool) -> Setting {
        Setting {
            apply,
            ..Setting::new(SettingKind::Test(TestSetting::new(value)))
        }
    }

    fn values(profile: &Profile) -> Vec<(String, u32)> {
        profile
            .settings_to_apply()
            .map(|selected| {
                let SettingKind::Test(test) = &selected.setting.kind else {
                    panic!("unexpected kind");
                };
                (selected.subprofile.name.clone(), test.value)
            })
            .collect()
    }

    #[test]
    fn only_settings_with_apply_flag_are_selected() {
        let mut profile = Profile::new("Machine 1");
        let mut lan = Subprofile::new("LAN");
        lan.settings = vec![setting(1, true), setting(2, false), setting(3, true)];
        profile.subprofiles.push(lan);

        assert_eq!(
            values(&profile),
            [("LAN".to_owned(), 1), ("LAN".to_owned(), 3)]
        );
    }

    #[test]
    fn settings_of_subprofile_without_apply_flag_are_not_selected() {
        let mut profile = Profile::new("Machine 1");
        let mut lan = Subprofile::new("LAN");
        lan.settings = vec![setting(1, true)];
        let mut off = Subprofile::new("Off");
        off.apply = false;
        off.settings = vec![setting(2, true)];
        let mut wlan = Subprofile::new("WLAN");
        wlan.settings = vec![setting(3, true)];
        profile.subprofiles = vec![lan, off, wlan];

        assert_eq!(
            values(&profile),
            [("LAN".to_owned(), 1), ("WLAN".to_owned(), 3)]
        );
    }

    #[test]
    fn new_items_get_distinct_ids() {
        let a = Profile::new("a");
        let b = Profile::new("b");
        assert_ne!(a.id, b.id);
        assert!(!a.id.is_nil());
    }

    #[test]
    fn id_round_trips_through_text() {
        let id = ItemId::random();
        assert_eq!(id.to_string().parse::<ItemId>().unwrap(), id);
    }

    #[test]
    fn valid_document_passes() {
        let mut group = ProfileGroup::new("Customer A");
        let mut profile = Profile::new("Machine 1");
        profile.subprofiles.push(Subprofile::new("LAN"));
        group.profiles.push(profile);
        group.groups.push(ProfileGroup::new("Hall 2"));
        let document = ProfileDocument {
            groups: vec![group],
            profiles: vec![Profile::new("DHCP")],
        };
        assert_eq!(document.validate(), Ok(()));
    }

    #[test]
    fn duplicate_id_is_rejected() {
        let profile = Profile::new("Machine 1");
        let mut copy = profile.clone();
        copy.name = "Machine 2".to_owned();
        let mut group = ProfileGroup::new("Customer A");
        group.profiles.push(copy);
        let document = ProfileDocument {
            groups: vec![group],
            profiles: vec![profile.clone()],
        };
        assert_eq!(
            document.validate(),
            Err(ValidationError::DuplicateId {
                kind: ItemKind::Profile,
                name: "Machine 1".to_owned(),
                id: profile.id,
            })
        );
    }

    #[test]
    fn id_shared_between_kinds_is_rejected() {
        let mut profile = Profile::new("Machine 1");
        let mut subprofile = Subprofile::new("LAN");
        subprofile.id = profile.id;
        profile.subprofiles.push(subprofile);
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![profile],
        };
        assert!(matches!(
            document.validate(),
            Err(ValidationError::DuplicateId {
                kind: ItemKind::Subprofile,
                ..
            })
        ));
    }

    #[test]
    fn nil_id_is_rejected() {
        let mut group = ProfileGroup::new("Customer A");
        group.id = ItemId::NIL;
        let document = ProfileDocument {
            groups: vec![group],
            profiles: Vec::new(),
        };
        assert!(matches!(
            document.validate(),
            Err(ValidationError::NilId {
                kind: ItemKind::Group,
                ..
            })
        ));
    }

    #[test]
    fn delay_beyond_an_hour_is_rejected() {
        let mut profile = Profile::new("Machine 1");
        let mut lan = Subprofile::new("LAN");
        let mut late = setting(1, true);
        late.delay_seconds = MAX_DELAY_SECONDS;
        lan.settings.push(late.clone());
        late.delay_seconds = -MAX_DELAY_SECONDS;
        lan.settings.push(late.clone());
        profile.subprofiles.push(lan);
        let mut document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![profile],
        };
        assert_eq!(document.validate(), Ok(()));

        late.delay_seconds = -MAX_DELAY_SECONDS - 1;
        document.profiles[0].subprofiles[0].settings.push(late);
        assert_eq!(
            document.validate(),
            Err(ValidationError::DelayOutOfRange {
                profile: "Machine 1".to_owned(),
                subprofile: "LAN".to_owned(),
                seconds: -3601,
            })
        );
    }

    #[test]
    fn profiles_are_found_in_nested_groups() {
        let target = Profile::new("Deep");
        let id = target.id;
        let mut inner = ProfileGroup::new("Inner");
        inner.profiles.push(target);
        let mut outer = ProfileGroup::new("Outer");
        outer.groups.push(inner);
        outer.profiles.push(Profile::new("Shallow"));
        let document = ProfileDocument {
            groups: vec![outer],
            profiles: vec![Profile::new("Top")],
        };

        let names: Vec<&str> = document
            .all_profiles()
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["Deep", "Shallow", "Top"]);
        assert_eq!(document.find_profile(id).unwrap().name, "Deep");
        assert!(document.find_profile(ItemId::random()).is_none());
    }
}
