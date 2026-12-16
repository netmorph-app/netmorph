// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Administration mode: what needs the administrator password.
//!
//! [`Rules`] name the protected actions, the locked profiles and the
//! restricted categories of settings. [`Rules::check_change`] compares the
//! profiles before and after a change, so every operation that changes
//! profiles is covered by the same check. The service enforces the rules;
//! the user interface uses them to tell what is protected.
//!
//! [`AdministrationFile`] is the file in the data folder of the service
//! with the hash of the password. Unlike the other settings of the computer
//! it is read strictly: a damaged file must not lift the protection.
//! Details in `docs/service.md#administration-mode`.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, Write as _};
use std::path::Path;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::adapter::AdapterReference;
use crate::profile::{ItemId, Profile, ProfileDocument};
use crate::setting::Setting;

/// End of the message with which the service refuses something for the lack
/// of the password. A client that asks for the password leaves it out.
pub fn unlock_hint() -> &'static str {
    tr!("administration.unlock-the-administration-mode-first")
}

/// Name of the file in the data folder of the service.
pub const FILE_NAME: &str = "administration.json";

/// Fewest characters of an administrator password.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// Most bytes of an administrator password, so that hashing has a limit.
pub const MAX_PASSWORD_BYTES: usize = 1024;

/// Why a text cannot be the administrator password, `None` if it can.
pub fn password_problem(password: &str) -> Option<String> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        Some(tr!(
            "administration.the-password-needs-at-least",
            min_password_chars = MIN_PASSWORD_CHARS
        ))
    } else if password.len() > MAX_PASSWORD_BYTES {
        Some(tr!("administration.the-password-is-too-long").to_owned())
    } else {
        None
    }
}

/// An action that can need the administrator password.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Protection {
    /// Ending the app with "Exit".
    Exit,
    /// Activating profiles.
    Activate,
    /// Every change of profiles and groups.
    EditProfiles,
    /// Changing the settings of the program and of the computer.
    Settings,
    /// Installing updates.
    Updates,
}

impl Protection {
    /// Every action, in the order shown.
    pub const ALL: [Self; 5] = [
        Self::Exit,
        Self::Activate,
        Self::EditProfiles,
        Self::Settings,
        Self::Updates,
    ];

    /// Name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::Exit => tr!("common.exit"),
            Self::Activate => tr!("administration.activate-profiles"),
            Self::EditProfiles => tr!("administration.edit-profiles"),
            Self::Settings => tr!("administration.program-settings"),
            Self::Updates => tr!("administration.updates"),
        }
    }

    /// The action at the start of a sentence.
    fn action(self) -> &'static str {
        match self {
            Self::Exit => tr!("administration.exiting-netmorph"),
            Self::Activate => tr!("administration.activating-profiles"),
            Self::EditProfiles => tr!("administration.changing-profiles"),
            Self::Settings => tr!("administration.changing-the-settings"),
            Self::Updates => tr!("administration.installing-updates"),
        }
    }
}

/// A category of settings that can be restricted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    /// Addresses, DNS, routes and the other TCP/IP settings.
    TcpIp,
    /// State, driver, MAC address, bindings and network category.
    Adapter,
    /// Hosts file.
    Hosts,
    /// Wi-Fi connection.
    Wifi,
    /// Network drives and default printer.
    DrivesAndPrinter,
    /// Proxy of the user and of WinHTTP.
    Proxy,
    /// Scripts and programs.
    Programs,
}

impl Category {
    /// Every category, in the order shown.
    pub const ALL: [Self; 7] = [
        Self::TcpIp,
        Self::Adapter,
        Self::Hosts,
        Self::Wifi,
        Self::DrivesAndPrinter,
        Self::Proxy,
        Self::Programs,
    ];

    /// Name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::TcpIp => "TCP/IP",
            Self::Adapter => tr!("administration.adapter-and-driver"),
            Self::Hosts => tr!("common.hosts-file"),
            Self::Wifi => tr!("common.wi-fi-connection"),
            Self::DrivesAndPrinter => tr!("administration.network-drives-and-printer"),
            Self::Proxy => tr!("common.proxy"),
            Self::Programs => tr!("administration.scripts-and-programs"),
        }
    }
}

/// What needs the administrator password.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rules {
    /// The protected actions.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub protected: BTreeSet<Protection>,
    /// Profiles that can be activated but neither changed nor deleted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub locked_profiles: BTreeSet<ItemId>,
    /// Categories whose settings cannot be changed in any profile.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub restricted_categories: BTreeSet<Category>,
}

/// Why an action needs the administrator password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The action is protected.
    Protected(Protection),
    /// The profile with this name is locked.
    Locked(String),
    /// The change concerns settings of a restricted category.
    Restricted {
        /// The category.
        category: Category,
        /// Name of the profile.
        profile: String,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protected(protection) => f.write_str(&tr!(
                "administration.is-protected-by-the-administrator",
                action = protection.action()
            )),
            Self::Locked(profile) => {
                f.write_str(&tr!("administration.the-profile-is-locked-by", profile))
            }
            Self::Restricted { category, profile } => f.write_str(&tr!(
                "administration.the-settings-of-the-category",
                category = category.label(),
                profile
            )),
        }
    }
}

impl std::error::Error for Refusal {}

/// What a restricted category covers in a subprofile: its settings, whether
/// the subprofile is applied, and the adapter if one of the settings applies
/// to it.
#[derive(PartialEq)]
struct Restricted<'a> {
    subprofile: ItemId,
    apply: bool,
    adapter: Option<&'a AdapterReference>,
    settings: Vec<&'a Setting>,
}

/// The restricted part of a profile; subprofiles without such settings are
/// left out.
fn restricted_part(profile: &Profile, category: Category) -> Vec<Restricted<'_>> {
    let mut parts: Vec<Restricted<'_>> = profile
        .subprofiles
        .iter()
        .filter_map(|subprofile| {
            let settings: Vec<&Setting> = subprofile
                .settings
                .iter()
                .filter(|setting| setting.kind.category() == category)
                .collect();
            let uses_adapter = settings.iter().any(|setting| setting.kind.uses_adapter());
            (!settings.is_empty()).then(|| Restricted {
                subprofile: subprofile.id,
                apply: subprofile.apply,
                adapter: subprofile.adapter.as_ref().filter(|_| uses_adapter),
                settings,
            })
        })
        .collect();
    // The order of the subprofiles is not part of the settings.
    parts.sort_by_key(|part| part.subprofile);
    parts
}

impl Rules {
    /// Rules that protect everything, for a file that cannot be read.
    pub fn everything() -> Self {
        Self {
            protected: Protection::ALL.into_iter().collect(),
            locked_profiles: BTreeSet::new(),
            restricted_categories: Category::ALL.into_iter().collect(),
        }
    }

    /// Whether the action needs the password.
    pub fn check(&self, protection: Protection) -> Result<(), Refusal> {
        if self.protected.contains(&protection) {
            Err(Refusal::Protected(protection))
        } else {
            Ok(())
        }
    }

    /// Whether the change of the profiles from `before` to `after` needs
    /// the password.
    ///
    /// - With [`Protection::EditProfiles`] every change does.
    /// - A locked profile stays as it is; moving it is no change of it.
    /// - Settings of a restricted category are neither added, changed nor
    ///   removed. A new profile must not have any; deleting a whole profile
    ///   is possible unless it is locked.
    pub fn check_change(
        &self,
        before: &ProfileDocument,
        after: &ProfileDocument,
    ) -> Result<(), Refusal> {
        if before == after {
            return Ok(());
        }
        self.check(Protection::EditProfiles)?;
        for id in &self.locked_profiles {
            if let Some(locked) = before.find_profile(*id)
                && after.find_profile(*id) != Some(locked)
            {
                return Err(Refusal::Locked(locked.name.clone()));
            }
        }
        if self.restricted_categories.is_empty() {
            return Ok(());
        }
        for profile in after.all_profiles() {
            let old = before.find_profile(profile.id);
            if old == Some(profile) {
                continue;
            }
            for &category in &self.restricted_categories {
                let old = old.map_or_else(Vec::new, |old| restricted_part(old, category));
                if old != restricted_part(profile, category) {
                    return Err(Refusal::Restricted {
                        category,
                        profile: profile.name.clone(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// The file with the hash of the password and the rules. Without the file
/// the administration mode is off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdministrationFile {
    /// Salted Argon2 hash of the password as PHC string.
    pub password_hash: String,
    /// What needs the password.
    #[serde(default)]
    pub rules: Rules,
}

impl AdministrationFile {
    /// Reads the file, `None` if there is none. What cannot be read is an
    /// error, so that the caller keeps everything protected.
    pub fn load(path: &Path) -> io::Result<Option<Self>> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(io::Error::from)
    }

    /// Writes the file: into a temporary file in the same folder first,
    /// then in place of the old one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut text = serde_json::to_vec_pretty(self)?;
        text.push(b'\n');
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&text)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::ConnectionKind;
    use crate::profile::{ProfileGroup, Subprofile};
    use crate::setting::{SettingKind, TestSetting};

    /// Stands for TCP/IP.
    fn network(value: u32) -> Setting {
        Setting::new(SettingKind::Test(TestSetting::new(value)))
    }

    /// Stands for scripts and programs.
    fn program(value: u32) -> Setting {
        Setting::new(SettingKind::TestUser(TestSetting::new(value)))
    }

    fn profile(name: &str, settings: Vec<Setting>) -> Profile {
        let mut profile = Profile::new(name);
        let mut lan = Subprofile::new("LAN");
        lan.settings = settings;
        profile.subprofiles.push(lan);
        profile
    }

    fn document(profiles: &[&Profile]) -> ProfileDocument {
        ProfileDocument {
            groups: Vec::new(),
            profiles: profiles.iter().copied().cloned().collect(),
        }
    }

    fn restrict(category: Category) -> Rules {
        Rules {
            restricted_categories: BTreeSet::from([category]),
            ..Rules::default()
        }
    }

    #[test]
    fn protected_actions_are_refused_one_by_one() {
        for protection in Protection::ALL {
            let rules = Rules {
                protected: BTreeSet::from([protection]),
                ..Rules::default()
            };
            for other in Protection::ALL {
                assert_eq!(rules.check(other).is_err(), other == protection);
            }
        }
        assert_eq!(
            Refusal::Protected(Protection::Activate).to_string(),
            "activating profiles is protected by the administrator password"
        );
    }

    #[test]
    fn protected_profiles_refuse_every_change() {
        let line = profile("Line 1", vec![network(1)]);
        let rules = Rules {
            protected: BTreeSet::from([Protection::EditProfiles]),
            ..Rules::default()
        };
        let before = document(&[&line]);
        assert_eq!(rules.check_change(&before, &before), Ok(()));
        let refused = Err(Refusal::Protected(Protection::EditProfiles));
        assert_eq!(rules.check_change(&before, &document(&[])), refused);
        let mut grouped = before.clone();
        grouped.groups.push(ProfileGroup::new("Hall"));
        assert_eq!(rules.check_change(&before, &grouped), refused);
    }

    #[test]
    fn locked_profiles_move_but_do_not_change() {
        let line = profile("Line 1", vec![network(1)]);
        let office = profile("Office", Vec::new());
        let rules = Rules {
            locked_profiles: BTreeSet::from([line.id, ItemId::random()]),
            ..Rules::default()
        };
        let before = document(&[&line, &office]);
        // Others change freely.
        assert_eq!(rules.check_change(&before, &document(&[&line])), Ok(()));
        // Into a group.
        let mut moved = document(&[&office]);
        let mut hall = ProfileGroup::new("Hall");
        hall.profiles.push(line.clone());
        moved.groups.push(hall);
        assert_eq!(rules.check_change(&before, &moved), Ok(()));
        // Deleting the group deletes the profile.
        let refused = Err(Refusal::Locked("Line 1".to_owned()));
        assert_eq!(rules.check_change(&moved, &document(&[&office])), refused);
        let mut renamed = line.clone();
        renamed.name = "Line 2".to_owned();
        assert_eq!(
            rules.check_change(&before, &document(&[&renamed, &office])),
            refused
        );
    }

    #[test]
    fn restricted_settings_stay_as_they_are() {
        let line = profile("Line 1", vec![network(1), program(1)]);
        let rules = restrict(Category::Programs);
        let before = document(&[&line]);
        let check = |changed: &Profile| rules.check_change(&before, &document(&[changed]));
        let refused = Err(Refusal::Restricted {
            category: Category::Programs,
            profile: "Line 1".to_owned(),
        });

        // Everything else changes, also next to the restricted setting.
        let mut other = line.clone();
        other.note = Some("note".to_owned());
        other.subprofiles[0].settings[0] = network(2);
        other.subprofiles.insert(0, Subprofile::new("WLAN"));
        assert_eq!(check(&other), Ok(()));

        let mut changed = line.clone();
        changed.subprofiles[0].settings[1] = program(2);
        assert_eq!(check(&changed), refused);
        let mut removed = line.clone();
        removed.subprofiles[0].settings.pop();
        assert_eq!(check(&removed), refused);
        let mut added = line.clone();
        added.subprofiles[0].settings.push(program(3));
        assert_eq!(check(&added), refused);
        let mut switched = line.clone();
        switched.subprofiles[0].settings[1].apply = false;
        assert_eq!(check(&switched), refused);
        // Switching the subprofile switches the setting with it.
        let mut skipped = line.clone();
        skipped.subprofiles[0].apply = false;
        assert_eq!(check(&skipped), refused);
        let mut without_tab = line.clone();
        without_tab.subprofiles.clear();
        assert_eq!(check(&without_tab), refused);
    }

    #[test]
    fn new_profiles_have_no_restricted_settings() {
        let rules = restrict(Category::Programs);
        let before = document(&[]);
        let plain = profile("Plain", vec![network(1)]);
        assert_eq!(rules.check_change(&before, &document(&[&plain])), Ok(()));
        let script = profile("Script", vec![program(1)]);
        assert!(rules.check_change(&before, &document(&[&script])).is_err());
        // A whole profile can go.
        assert_eq!(rules.check_change(&document(&[&script]), &before), Ok(()));
    }

    #[test]
    fn the_adapter_counts_for_settings_that_use_it() {
        let ipv4 = Setting::new(SettingKind::Ipv4(crate::ipv4::Ipv4Setting::default()));
        let line = profile("Line 1", vec![ipv4, program(1)]);
        let mut other = line.clone();
        other.subprofiles[0].adapter =
            Some(AdapterReference::FirstConnected(vec![ConnectionKind::Lan]));
        let (before, after) = (document(&[&line]), document(&[&other]));
        assert!(
            restrict(Category::TcpIp)
                .check_change(&before, &after)
                .is_err()
        );
        assert_eq!(
            restrict(Category::Programs).check_change(&before, &after),
            Ok(())
        );
    }

    #[test]
    fn the_file_round_trips_and_is_read_strictly() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE_NAME);
        assert_eq!(AdministrationFile::load(&path).unwrap(), None);
        let file = AdministrationFile {
            password_hash: "$argon2id$x".to_owned(),
            rules: Rules {
                locked_profiles: BTreeSet::from([ItemId::random()]),
                ..Rules::everything()
            },
        };
        file.save(&path).unwrap();
        assert_eq!(AdministrationFile::load(&path).unwrap(), Some(file));
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

        for text in [
            "",
            "{}",
            r#"{"passwordHash":"x","rules":{"protected":["fly"]}}"#,
            r#"{"passwordHash":"x","extra":1}"#,
        ] {
            std::fs::write(&path, text).unwrap();
            assert!(AdministrationFile::load(&path).is_err(), "{text}");
        }
    }

    #[test]
    fn rules_have_the_documented_form() {
        let rules = Rules {
            protected: BTreeSet::from([Protection::EditProfiles, Protection::Exit]),
            locked_profiles: BTreeSet::new(),
            restricted_categories: BTreeSet::from([Category::DrivesAndPrinter, Category::TcpIp]),
        };
        assert_eq!(
            serde_json::to_string(&rules).unwrap(),
            r#"{"protected":["exit","editProfiles"],"restrictedCategories":["tcpIp","drivesAndPrinter"]}"#
        );
    }

    #[test]
    fn passwords_have_a_least_and_a_greatest_length() {
        assert!(password_problem("seven77").is_some());
        assert_eq!(password_problem("eight888"), None);
        assert_eq!(password_problem("ääääääää"), None);
        assert!(password_problem(&"x".repeat(MAX_PASSWORD_BYTES + 1)).is_some());
    }
}
