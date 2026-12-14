// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Changes to the tree of groups and profiles: adding, renaming, moving and
//! removing groups and profiles.
//!
//! The service carries these out for the profile operations of the
//! protocol, the user interface uses the lookups. Every change either
//! succeeds completely or leaves the document as it was.

use std::collections::HashSet;
use std::fmt;

use crate::profile::{ItemId, Profile, ProfileDocument, ProfileGroup};

/// Why a change to the tree was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// No group has this ID.
    GroupNotFound(ItemId),
    /// No group or profile has this ID.
    ItemNotFound(ItemId),
    /// A profile to add has an ID that is in use already.
    IdInUse(ItemId),
    /// A group would be moved into itself or into one of its own groups.
    IntoItself(ItemId),
    /// The item to place the others before is moved itself.
    BeforeMovedItem(ItemId),
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GroupNotFound(id) => write!(f, "no group with ID {id}"),
            Self::ItemNotFound(id) => write!(f, "no group or profile with ID {id}"),
            Self::IdInUse(id) => write!(f, "the ID {id} is in use already"),
            Self::IntoItself(id) => {
                write!(
                    f,
                    "group {id} cannot be moved into itself or its own groups"
                )
            }
            Self::BeforeMovedItem(id) => {
                write!(
                    f,
                    "items cannot be placed before {id}, which is moved itself"
                )
            }
        }
    }
}

impl std::error::Error for TreeError {}

/// What [`ProfileDocument::remove_items`] removed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Removed {
    /// The groups named in the call, with their content.
    pub groups: Vec<ProfileGroup>,
    /// The profiles named in the call; those in removed groups are in
    /// [`Removed::groups`].
    pub profiles: Vec<Profile>,
}

impl Removed {
    /// Number of profiles removed, those in removed groups included.
    pub fn profile_count(&self) -> usize {
        self.profiles.len()
            + self
                .groups
                .iter()
                .map(ProfileGroup::profile_count)
                .sum::<usize>()
    }
}

impl ProfileGroup {
    /// Number of profiles in this group and all groups inside it.
    pub fn profile_count(&self) -> usize {
        self.profiles.len() + self.groups.iter().map(Self::profile_count).sum::<usize>()
    }

    /// Number of groups inside this group, at any depth.
    pub fn group_count(&self) -> usize {
        self.groups.len() + self.groups.iter().map(Self::group_count).sum::<usize>()
    }

    /// The profiles of this group and of all groups inside it, depth first
    /// like [`ProfileDocument::all_profiles`].
    pub fn all_profiles(&self) -> Vec<&Profile> {
        let mut out = Vec::new();
        for group in &self.groups {
            out.extend(group.all_profiles());
        }
        out.extend(&self.profiles);
        out
    }

    /// Whether the group or one of the groups inside it has this ID.
    fn contains_group(&self, id: ItemId) -> bool {
        self.id == id || self.groups.iter().any(|group| group.contains_group(id))
    }
}

/// The lists of a level of the tree: the top level or a group.
pub(crate) struct Level<'a> {
    pub(crate) groups: &'a mut Vec<ProfileGroup>,
    pub(crate) profiles: &'a mut Vec<Profile>,
}

impl ProfileDocument {
    /// The group with the given ID, wherever it is in the tree.
    pub fn find_group(&self, id: ItemId) -> Option<&ProfileGroup> {
        fn find(groups: &[ProfileGroup], id: ItemId) -> Option<&ProfileGroup> {
            groups.iter().find_map(|group| {
                (group.id == id)
                    .then_some(group)
                    .or_else(|| find(&group.groups, id))
            })
        }
        find(&self.groups, id)
    }

    fn find_group_mut(&mut self, id: ItemId) -> Option<&mut ProfileGroup> {
        fn find(groups: &mut [ProfileGroup], id: ItemId) -> Option<&mut ProfileGroup> {
            for group in groups {
                if group.id == id {
                    return Some(group);
                }
                if let Some(found) = find(&mut group.groups, id) {
                    return Some(found);
                }
            }
            None
        }
        find(&mut self.groups, id)
    }

    pub(crate) fn level_mut(&mut self, group: Option<ItemId>) -> Result<Level<'_>, TreeError> {
        match group {
            None => Ok(Level {
                groups: &mut self.groups,
                profiles: &mut self.profiles,
            }),
            Some(id) => {
                let group = self
                    .find_group_mut(id)
                    .ok_or(TreeError::GroupNotFound(id))?;
                Ok(Level {
                    groups: &mut group.groups,
                    profiles: &mut group.profiles,
                })
            }
        }
    }

    /// The group a group or profile is in: `Some(None)` on the top level,
    /// `None` if there is no such item.
    pub fn parent_of(&self, id: ItemId) -> Option<Option<ItemId>> {
        fn find(
            groups: &[ProfileGroup],
            parent: Option<ItemId>,
            id: ItemId,
        ) -> Option<Option<ItemId>> {
            for group in groups {
                if group.id == id {
                    return Some(parent);
                }
                if group.profiles.iter().any(|profile| profile.id == id) {
                    return Some(Some(group.id));
                }
                if let Some(found) = find(&group.groups, Some(group.id), id) {
                    return Some(found);
                }
            }
            None
        }
        if self.profiles.iter().any(|profile| profile.id == id) {
            return Some(None);
        }
        find(&self.groups, None, id)
    }

    /// The groups from the top down to the group the item is in. Empty on
    /// the top level and for an unknown item.
    pub fn groups_above(&self, id: ItemId) -> Vec<&ProfileGroup> {
        let mut path = Vec::new();
        let mut current = self.parent_of(id).flatten();
        while let Some(group_id) = current {
            let Some(group) = self.find_group(group_id) else {
                break;
            };
            path.push(group);
            current = self.parent_of(group_id).flatten();
        }
        path.reverse();
        path
    }

    /// Whether a group or profile has this ID, subprofiles not counted.
    pub fn contains_item(&self, id: ItemId) -> bool {
        self.parent_of(id).is_some()
    }

    /// Adds a group at the end of the groups of `parent`, the top level for
    /// `None`.
    pub fn add_group(
        &mut self,
        parent: Option<ItemId>,
        group: ProfileGroup,
    ) -> Result<(), TreeError> {
        if self.contains_item(group.id) {
            return Err(TreeError::IdInUse(group.id));
        }
        self.level_mut(parent)?.groups.push(group);
        Ok(())
    }

    /// Gives a group another name.
    pub fn rename_group(&mut self, id: ItemId, name: &str) -> Result<(), TreeError> {
        let group = self
            .find_group_mut(id)
            .ok_or(TreeError::GroupNotFound(id))?;
        name.clone_into(&mut group.name);
        Ok(())
    }

    /// Adds profiles with new IDs at the end of the profiles of `group`,
    /// the top level for `None`.
    pub fn add_profiles(
        &mut self,
        group: Option<ItemId>,
        profiles: Vec<Profile>,
    ) -> Result<(), TreeError> {
        let mut new = HashSet::new();
        for profile in &profiles {
            if !new.insert(profile.id) || self.contains_item(profile.id) {
                return Err(TreeError::IdInUse(profile.id));
            }
        }
        self.level_mut(group)?.profiles.extend(profiles);
        Ok(())
    }

    /// Replaces the profile with the same ID wherever it is in the tree, or
    /// adds it at the end of the profiles outside any group. Returns whether
    /// it was added.
    pub fn put_profile(&mut self, profile: Profile) -> bool {
        fn replace(
            groups: &mut [ProfileGroup],
            profiles: &mut [Profile],
            profile: &mut Option<Profile>,
        ) {
            for group in groups {
                replace(&mut group.groups, &mut group.profiles, profile);
            }
            if let Some(existing) = profiles
                .iter_mut()
                .find(|existing| profile.as_ref().is_some_and(|new| new.id == existing.id))
                && let Some(new) = profile.take()
            {
                *existing = new;
            }
        }
        let mut profile = Some(profile);
        replace(&mut self.groups, &mut self.profiles, &mut profile);
        match profile {
            Some(profile) => {
                self.profiles.push(profile);
                true
            }
            None => false,
        }
    }

    /// Moves groups and profiles into `target`, the top level for `None`.
    ///
    /// The items keep their order in the tree. Groups go before the group
    /// `before`, profiles before the profile `before`; without `before`, or
    /// if it is of the other kind, they go to the end. An item inside a
    /// group that is moved as well moves with its group. A group cannot be
    /// moved into itself or into one of its own groups.
    pub fn move_items(
        &mut self,
        ids: &[ItemId],
        target: Option<ItemId>,
        before: Option<ItemId>,
    ) -> Result<(), TreeError> {
        for id in ids {
            if !self.contains_item(*id) {
                return Err(TreeError::ItemNotFound(*id));
            }
        }
        let moved_groups: Vec<ItemId> = ids
            .iter()
            .copied()
            .filter(|id| self.find_group(*id).is_some())
            .collect();
        if let Some(target) = target {
            if self.find_group(target).is_none() {
                return Err(TreeError::GroupNotFound(target));
            }
            if let Some(group) = moved_groups.iter().find(|group| {
                self.find_group(**group)
                    .is_some_and(|group| group.contains_group(target))
            }) {
                return Err(TreeError::IntoItself(*group));
            }
        }
        if let Some(before) = before {
            if self.parent_of(before) != Some(target) {
                return Err(TreeError::ItemNotFound(before));
            }
            if ids.contains(&before) {
                return Err(TreeError::BeforeMovedItem(before));
            }
        }
        // Items inside a moved group move with it.
        let wanted: HashSet<ItemId> = ids
            .iter()
            .copied()
            .filter(|id| {
                !self
                    .groups_above(*id)
                    .iter()
                    .any(|group| ids.contains(&group.id))
            })
            .collect();

        let mut document = self.clone();
        let mut groups = Vec::new();
        let mut profiles = Vec::new();
        take_items(
            &mut document.groups,
            &mut document.profiles,
            &wanted,
            &mut groups,
            &mut profiles,
        );
        let level = document.level_mut(target)?;
        let group_index = before
            .and_then(|before| level.groups.iter().position(|group| group.id == before))
            .unwrap_or(level.groups.len());
        level.groups.splice(group_index..group_index, groups);
        let profile_index = before
            .and_then(|before| {
                level
                    .profiles
                    .iter()
                    .position(|profile| profile.id == before)
            })
            .unwrap_or(level.profiles.len());
        level
            .profiles
            .splice(profile_index..profile_index, profiles);
        *self = document;
        Ok(())
    }

    /// Removes groups, with everything in them, and profiles.
    pub fn remove_items(&mut self, ids: &[ItemId]) -> Result<Removed, TreeError> {
        for id in ids {
            if !self.contains_item(*id) {
                return Err(TreeError::ItemNotFound(*id));
            }
        }
        let wanted: HashSet<ItemId> = ids.iter().copied().collect();
        let mut removed = Removed::default();
        take_items(
            &mut self.groups,
            &mut self.profiles,
            &wanted,
            &mut removed.groups,
            &mut removed.profiles,
        );
        Ok(removed)
    }
}

/// Takes the groups and profiles with the wanted IDs out of the tree, in
/// tree order: within a level groups before profiles. Wanted items inside
/// a taken group stay in it.
fn take_items(
    groups: &mut Vec<ProfileGroup>,
    profiles: &mut Vec<Profile>,
    wanted: &HashSet<ItemId>,
    taken_groups: &mut Vec<ProfileGroup>,
    taken_profiles: &mut Vec<Profile>,
) {
    let mut kept = Vec::with_capacity(groups.len());
    for mut group in groups.drain(..) {
        if wanted.contains(&group.id) {
            taken_groups.push(group);
        } else {
            take_items(
                &mut group.groups,
                &mut group.profiles,
                wanted,
                taken_groups,
                taken_profiles,
            );
            kept.push(group);
        }
    }
    *groups = kept;
    let (taken, kept): (Vec<Profile>, Vec<Profile>) = profiles
        .drain(..)
        .partition(|profile| wanted.contains(&profile.id));
    *profiles = kept;
    taken_profiles.extend(taken);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Customer A (Hall 1 (M1), M2), Customer B, top level: Office.
    fn document() -> ProfileDocument {
        let mut hall = ProfileGroup::new("Hall 1");
        hall.profiles.push(Profile::new("M1"));
        let mut a = ProfileGroup::new("Customer A");
        a.groups.push(hall);
        a.profiles.push(Profile::new("M2"));
        ProfileDocument {
            groups: vec![a, ProfileGroup::new("Customer B")],
            profiles: vec![Profile::new("Office")],
        }
    }

    fn id_of(document: &ProfileDocument, name: &str) -> ItemId {
        if let Some(profile) = document.all_profiles().into_iter().find(|p| p.name == name) {
            return profile.id;
        }
        fn find(groups: &[ProfileGroup], name: &str) -> Option<ItemId> {
            groups.iter().find_map(|g| {
                (g.name == name)
                    .then_some(g.id)
                    .or_else(|| find(&g.groups, name))
            })
        }
        find(&document.groups, name).expect("known name")
    }

    /// The tree as text: groups in brackets with their content.
    fn outline(document: &ProfileDocument) -> String {
        fn level(groups: &[ProfileGroup], profiles: &[Profile]) -> Vec<String> {
            groups
                .iter()
                .map(|g| format!("{}[{}]", g.name, level(&g.groups, &g.profiles).join(" ")))
                .chain(profiles.iter().map(|p| p.name.clone()))
                .collect()
        }
        level(&document.groups, &document.profiles).join(" ")
    }

    #[test]
    fn lookups_find_groups_parents_and_paths() {
        let document = document();
        let m1 = id_of(&document, "M1");
        let hall = id_of(&document, "Hall 1");
        let a = id_of(&document, "Customer A");
        assert_eq!(document.find_group(hall).unwrap().name, "Hall 1");
        assert_eq!(document.parent_of(m1), Some(Some(hall)));
        assert_eq!(document.parent_of(a), Some(None));
        assert_eq!(document.parent_of(id_of(&document, "Office")), Some(None));
        assert_eq!(document.parent_of(ItemId::random()), None);
        let path: Vec<&str> = document
            .groups_above(m1)
            .iter()
            .map(|g| g.name.as_str())
            .collect();
        assert_eq!(path, ["Customer A", "Hall 1"]);
        let a = document.find_group(a).unwrap();
        assert_eq!((a.profile_count(), a.group_count()), (2, 1));
        let names: Vec<&str> = a.all_profiles().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["M1", "M2"]);
    }

    #[test]
    fn groups_are_added_and_renamed() {
        let mut document = document();
        let b = id_of(&document, "Customer B");
        document
            .add_group(Some(b), ProfileGroup::new("Hall 9"))
            .unwrap();
        document
            .add_group(None, ProfileGroup::new("Customer C"))
            .unwrap();
        document.rename_group(b, "Customer Beta").unwrap();
        assert_eq!(
            outline(&document),
            "Customer A[Hall 1[M1] M2] Customer Beta[Hall 9[]] Customer C[] Office"
        );
        let unknown = ItemId::random();
        assert_eq!(
            document.add_group(Some(unknown), ProfileGroup::new("x")),
            Err(TreeError::GroupNotFound(unknown))
        );
        let mut taken = ProfileGroup::new("x");
        taken.id = b;
        assert_eq!(document.add_group(None, taken), Err(TreeError::IdInUse(b)));
    }

    #[test]
    fn profiles_are_added_with_new_ids_only() {
        let mut document = document();
        let b = id_of(&document, "Customer B");
        document
            .add_profiles(Some(b), vec![Profile::new("P1"), Profile::new("P2")])
            .unwrap();
        assert_eq!(
            outline(&document),
            "Customer A[Hall 1[M1] M2] Customer B[P1 P2] Office"
        );
        let mut copy = Profile::new("Copy");
        copy.id = id_of(&document, "Office");
        let before = document.clone();
        assert_eq!(
            document.add_profiles(None, vec![Profile::new("ok"), copy.clone()]),
            Err(TreeError::IdInUse(copy.id))
        );
        assert_eq!(document, before);
    }

    #[test]
    fn put_profile_replaces_in_place_or_adds_on_top() {
        let mut document = document();
        let mut m1 = document
            .find_profile(id_of(&document, "M1"))
            .unwrap()
            .clone();
        m1.name = "M1 new".to_owned();
        assert!(!document.put_profile(m1));
        assert!(document.put_profile(Profile::new("Added")));
        assert_eq!(
            outline(&document),
            "Customer A[Hall 1[M1 new] M2] Customer B[] Office Added"
        );
    }

    #[test]
    fn items_move_in_tree_order_before_an_item_or_to_the_end() {
        let mut document = document();
        let ids = [
            id_of(&document, "Office"),
            id_of(&document, "M1"),
            id_of(&document, "Customer B"),
        ];
        let a = id_of(&document, "Customer A");
        let m2 = id_of(&document, "M2");
        document.move_items(&ids, Some(a), Some(m2)).unwrap();
        assert_eq!(
            outline(&document),
            "Customer A[Hall 1[] Customer B[] M1 Office M2]"
        );
        let hall = id_of(&document, "Hall 1");
        document.move_items(&[hall, m2], None, None).unwrap();
        assert_eq!(
            outline(&document),
            "Customer A[Customer B[] M1 Office] Hall 1[] M2"
        );
    }

    #[test]
    fn content_of_a_moved_group_moves_with_it() {
        let mut document = document();
        let a = id_of(&document, "Customer A");
        let m1 = id_of(&document, "M1");
        let b = id_of(&document, "Customer B");
        document.move_items(&[m1, a], Some(b), None).unwrap();
        assert_eq!(
            outline(&document),
            "Customer B[Customer A[Hall 1[M1] M2]] Office"
        );
    }

    #[test]
    fn invalid_moves_leave_the_tree_alone() {
        let mut document = document();
        let before = document.clone();
        let a = id_of(&document, "Customer A");
        let hall = id_of(&document, "Hall 1");
        let office = id_of(&document, "Office");
        let unknown = ItemId::random();
        assert_eq!(
            document.move_items(&[a], Some(hall), None),
            Err(TreeError::IntoItself(a))
        );
        assert_eq!(
            document.move_items(&[a], Some(a), None),
            Err(TreeError::IntoItself(a))
        );
        assert_eq!(
            document.move_items(&[unknown], None, None),
            Err(TreeError::ItemNotFound(unknown))
        );
        assert_eq!(
            document.move_items(&[office], Some(unknown), None),
            Err(TreeError::GroupNotFound(unknown))
        );
        assert_eq!(
            document.move_items(&[a], Some(hall), Some(office)),
            Err(TreeError::IntoItself(a))
        );
        assert_eq!(
            document.move_items(&[hall], None, Some(hall)),
            Err(TreeError::ItemNotFound(hall))
        );
        assert_eq!(
            document.move_items(&[a, office], None, Some(office)),
            Err(TreeError::BeforeMovedItem(office))
        );
        assert_eq!(document, before);
    }

    #[test]
    fn removing_takes_groups_with_their_content() {
        let mut document = document();
        let a = id_of(&document, "Customer A");
        let m1 = id_of(&document, "M1");
        let office = id_of(&document, "Office");
        let removed = document.remove_items(&[m1, a, office]).unwrap();
        assert_eq!(outline(&document), "Customer B[]");
        assert_eq!(removed.groups.len(), 1);
        assert_eq!(removed.profiles.len(), 1);
        assert_eq!(removed.profile_count(), 3);
        let unknown = ItemId::random();
        assert_eq!(
            document.remove_items(&[unknown]),
            Err(TreeError::ItemNotFound(unknown))
        );
    }
}
