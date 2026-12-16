// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Central profiles: groups and profiles that an administrator provides for
//! many computers in one file and that nobody changes on the computer.
//!
//! The service shows them behind the profiles of the computer in one tree,
//! so activation, conditions and statistics need no special case. A change
//! is carried out on the whole tree; [`CentralProfiles::remove_from`] takes
//! the central part out again and refuses the change if it is not as it
//! was. Details in `docs/profile-store.md#central-profiles`.

use std::collections::BTreeSet;
use std::fmt;

use netmorph_i18n::tr;

use crate::profile::{ItemId, Profile, ProfileDocument, ProfileGroup, ValidationError};

/// The groups and profiles of the central file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CentralProfiles {
    document: ProfileDocument,
}

/// A change of a central group or profile was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnly {
    /// Name of the group or profile on the top level.
    pub name: String,
}

impl fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&tr!(
            "central.is-provided-centrally-and-cannot",
            name = self.name
        ))
    }
}

impl std::error::Error for ReadOnly {}

impl CentralProfiles {
    /// The profiles of the central file. They get IDs of their own, the same
    /// on every computer: the computer the file was exported on has profiles
    /// with the IDs in the file.
    pub fn from_file(mut document: ProfileDocument) -> Result<Self, ValidationError> {
        fn of_level(groups: &mut [ProfileGroup], profiles: &mut [Profile]) {
            for group in groups {
                group.id = group.id.as_central();
                of_level(&mut group.groups, &mut group.profiles);
            }
            for profile in profiles {
                profile.id = profile.id.as_central();
                for subprofile in &mut profile.subprofiles {
                    subprofile.id = subprofile.id.as_central();
                }
            }
        }
        of_level(&mut document.groups, &mut document.profiles);
        document.validate()?;
        Ok(Self { document })
    }

    /// The profiles of the copy the service keeps, see [`Self::document`].
    pub fn from_copy(document: ProfileDocument) -> Self {
        Self { document }
    }

    /// The groups and profiles with the IDs they have on the computers.
    pub fn document(&self) -> &ProfileDocument {
        &self.document
    }

    /// Whether there is neither a group nor a profile.
    pub fn is_empty(&self) -> bool {
        self.document.groups.is_empty() && self.document.profiles.is_empty()
    }

    /// IDs of the groups and profiles on the top level.
    pub fn roots(&self) -> Vec<ItemId> {
        let groups = self.document.groups.iter().map(|group| group.id);
        let profiles = self.document.profiles.iter().map(|profile| profile.id);
        groups.chain(profiles).collect()
    }

    /// The profiles of the computer followed by the central ones.
    pub fn append_to(&self, local: &ProfileDocument) -> ProfileDocument {
        let mut all = local.clone();
        all.groups.extend(self.document.groups.iter().cloned());
        all.profiles.extend(self.document.profiles.iter().cloned());
        all
    }

    /// The profiles of the computer out of a tree from [`Self::append_to`]
    /// that was changed. Fails if the change concerns a central group or
    /// profile; their place among the items of the top level does not count.
    pub fn remove_from(&self, mut all: ProfileDocument) -> Result<ProfileDocument, ReadOnly> {
        for group in &self.document.groups {
            match all.groups.iter().position(|found| found == group) {
                Some(index) => drop(all.groups.remove(index)),
                None => {
                    return Err(ReadOnly {
                        name: group.name.clone(),
                    });
                }
            }
        }
        for profile in &self.document.profiles {
            match all.profiles.iter().position(|found| found == profile) {
                Some(index) => drop(all.profiles.remove(index)),
                None => {
                    return Err(ReadOnly {
                        name: profile.name.clone(),
                    });
                }
            }
        }
        Ok(all)
    }
}

/// The IDs of the groups and profiles with these IDs on the top level and of
/// everything in them.
pub fn items_below(document: &ProfileDocument, roots: &BTreeSet<ItemId>) -> BTreeSet<ItemId> {
    fn collect(group: &ProfileGroup, out: &mut BTreeSet<ItemId>) {
        out.insert(group.id);
        out.extend(group.profiles.iter().map(|profile| profile.id));
        for inner in &group.groups {
            collect(inner, out);
        }
    }
    let mut items = BTreeSet::new();
    for group in document.groups.iter().filter(|g| roots.contains(&g.id)) {
        collect(group, &mut items);
    }
    items.extend(
        document
            .profiles
            .iter()
            .map(|profile| profile.id)
            .filter(|id| roots.contains(id)),
    );
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Subprofile;

    fn profile(name: &str) -> Profile {
        let mut profile = Profile::new(name);
        profile.subprofiles.push(Subprofile::new("LAN"));
        profile
    }

    fn file() -> ProfileDocument {
        let mut plant = ProfileGroup::new("Plant");
        let mut hall = ProfileGroup::new("Hall");
        hall.profiles.push(profile("Line 1"));
        plant.groups.push(hall);
        plant.profiles.push(profile("Office"));
        ProfileDocument {
            groups: vec![plant],
            profiles: vec![profile("DHCP")],
        }
    }

    fn local() -> ProfileDocument {
        ProfileDocument {
            groups: vec![ProfileGroup::new("Own")],
            profiles: vec![profile("Home")],
        }
    }

    #[test]
    fn the_ids_differ_from_the_file_and_are_the_same_everywhere() {
        let file = file();
        let central = CentralProfiles::from_file(file.clone()).unwrap();
        assert_eq!(central, CentralProfiles::from_file(file.clone()).unwrap());
        // Also on the computer that still has the exported profiles.
        central.append_to(&file).validate().unwrap();
        assert_eq!(central.document().groups[0].name, "Plant");
    }

    #[test]
    fn a_fixed_id_stays_the_same_in_every_version() {
        let id: ItemId = "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e01".parse().unwrap();
        assert_eq!(
            id.as_central().to_string(),
            "6472b9dc-32e8-410e-9031-8bf470083bfb"
        );
    }

    #[test]
    fn changes_of_the_own_profiles_leave_the_central_ones() {
        let central = CentralProfiles::from_file(file()).unwrap();
        let local = local();
        let all = central.append_to(&local);
        assert_eq!(central.remove_from(all.clone()).unwrap(), local);

        // New items go behind the central ones and between them.
        let mut changed = all;
        let added = profile("Cell");
        changed.add_profiles(None, vec![added.clone()]).unwrap();
        changed
            .move_items(
                &[local.profiles[0].id],
                None,
                Some(central.document().profiles[0].id),
            )
            .unwrap();
        let kept = central.remove_from(changed).unwrap();
        assert_eq!(kept.profiles, [local.profiles[0].clone(), added]);
        assert_eq!(kept.groups, local.groups);
    }

    #[test]
    fn every_change_of_a_central_item_is_refused() {
        let central = CentralProfiles::from_file(file()).unwrap();
        let local = local();
        let all = central.append_to(&local);
        let plant = central.document().groups[0].id;
        let hall = central.document().groups[0].groups[0].id;
        let line = central.document().groups[0].groups[0].profiles[0].clone();
        let dhcp = central.document().profiles[0].id;
        let own = local.groups[0].id;
        type Change<'a> = &'a dyn Fn(&mut ProfileDocument);
        let changes: [(&str, Change<'_>); 7] = [
            ("rename a group", &|all| {
                all.rename_group(hall, "Hall 2").unwrap();
            }),
            ("save a profile", &|all| {
                let mut line = line.clone();
                line.name = "Line 2".to_owned();
                assert!(!all.put_profile(line));
            }),
            ("add to a group", &|all| {
                all.add_profiles(Some(plant), vec![profile("New")]).unwrap();
            }),
            ("move into a group", &|all| {
                all.move_items(&[local.profiles[0].id], Some(hall), None)
                    .unwrap();
            }),
            ("move out of a group", &|all| {
                all.move_items(&[line.id], None, None).unwrap();
            }),
            ("move into an own group", &|all| {
                all.move_items(&[dhcp], Some(own), None).unwrap();
            }),
            ("delete", &|all| {
                all.remove_items(&[plant]).unwrap();
            }),
        ];
        for (what, change) in changes {
            let mut changed = all.clone();
            change(&mut changed);
            let error = central.remove_from(changed).expect_err(what);
            assert!(
                error.to_string().contains("provided centrally"),
                "{what}: {error}"
            );
        }
    }

    #[test]
    fn items_below_lists_groups_with_their_content() {
        let central = CentralProfiles::from_file(file()).unwrap();
        let all = central.append_to(&local());
        let roots = central.roots().into_iter().collect();
        let items = items_below(&all, &roots);
        // Plant, Hall, Line 1, Office and DHCP.
        assert_eq!(items.len(), 5);
        assert!(!items.contains(&all.profiles[0].id));
        assert!(items.contains(&all.profiles[1].id));
    }
}
