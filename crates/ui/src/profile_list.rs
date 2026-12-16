// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The profile column: the tree of groups and profiles with selection,
//! search, filter, sorting and the texts of tooltips and overviews.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

use netmorph_core::profile::{ItemId, Profile, ProfileDocument, ProfileGroup};
use netmorph_core::statistics::{ProfileStatistics, Statistics};
use netmorph_i18n::tr;
use serde_json::Value;

/// Longest name of a profile or group in characters.
pub const MAX_NAME_LEN: usize = 64;

/// Name of a profile added with "+ Profile".
pub fn new_profile_name() -> &'static str {
    tr!("profile-list.new-profile")
}

/// Name of a group added with "+ Group".
pub fn new_group_name() -> &'static str {
    tr!("profile-list.new-group")
}

/// The setting kinds the filter offers, with their names in the menu.
pub fn filter_kinds() -> [(&'static str, &'static str); 23] {
    [
        ("ipv4", "IPv4"),
        ("ipv6", "IPv6"),
        ("adapter-state", tr!("common.adapter-state")),
        ("driver-properties", tr!("common.driver-properties")),
        ("mac-address", tr!("common.mac-address")),
        ("bindings", tr!("common.protocol-bindings")),
        ("wifi-connection", tr!("common.wi-fi-connection")),
        ("network-category", tr!("common.network-category")),
        ("routes", tr!("common.routes")),
        ("interface-metric", tr!("common.interface-metric")),
        ("dns-suffix", tr!("common.dns-suffix")),
        ("netbios", tr!("common.netbios-over-tcp-ip")),
        ("primary-dns-suffix", tr!("common.primary-dns-suffix")),
        ("dns-search-list", tr!("common.dns-search-list")),
        ("hosts", tr!("common.hosts-file")),
        ("network-drives", tr!("common.network-drives")),
        ("default-printer", tr!("common.default-printer")),
        ("proxy", tr!("common.proxy")),
        ("winhttp-proxy", tr!("common.winhttp-proxy")),
        ("script-before", tr!("common.script-before")),
        ("script-after", tr!("common.script-after")),
        ("stop-programs", tr!("common.stop-programs")),
        ("start-programs", tr!("common.start-programs")),
    ]
}

/// Why a name of a profile or group was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError {
    /// The name is empty or consists of whitespace only.
    Empty,
    /// The name is longer than [`MAX_NAME_LEN`] characters.
    TooLong,
    /// Another profile in the same group already has this name (case is
    /// ignored).
    Duplicate,
    /// Another group in the same group already has this name.
    DuplicateGroup,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str(tr!("profile-list.enter-a-name")),
            Self::TooLong => f.write_str(&tr!(
                "profile-list.a-name-has-at-most",
                max_name_len = MAX_NAME_LEN
            )),
            Self::Duplicate => f.write_str(tr!("profile-list.another-profile-in-this-group")),
            Self::DuplicateGroup => f.write_str(tr!("profile-list.another-group-here-has-this")),
        }
    }
}

impl std::error::Error for NameError {}

/// The data the service hands out: the profiles and their statistics.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileData {
    /// All groups and profiles.
    pub document: ProfileDocument,
    /// How often and when the profiles were activated and changed.
    pub statistics: Statistics,
    /// IDs of the groups and profiles provided centrally, at any depth.
    /// They cannot be changed.
    pub central: BTreeSet<ItemId>,
}

impl From<ProfileDocument> for ProfileData {
    fn from(document: ProfileDocument) -> Self {
        Self {
            document,
            statistics: Statistics::default(),
            central: BTreeSet::new(),
        }
    }
}

/// Order of the profiles within a group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortOrder {
    /// As in the profile file; the only order that can be changed by
    /// dragging.
    #[default]
    Manual,
    /// By name.
    Name,
    /// Most recently activated first.
    LastActivated,
    /// Most often activated first.
    Activations,
    /// Most recently changed first.
    LastChanged,
}

impl SortOrder {
    /// All orders in the order of the menu.
    pub const ALL: [Self; 5] = [
        Self::Manual,
        Self::Name,
        Self::LastActivated,
        Self::Activations,
        Self::LastChanged,
    ];

    /// Text in the menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => tr!("profile-list.manual-order"),
            Self::Name => tr!("common.name"),
            Self::LastActivated => tr!("profile-list.last-activated"),
            Self::Activations => tr!("profile-list.number-of-activations"),
            Self::LastChanged => tr!("profile-list.last-changed"),
        }
    }

    /// Name in the preferences file.
    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Name => "name",
            Self::LastActivated => "lastActivated",
            Self::Activations => "activations",
            Self::LastChanged => "lastChanged",
        }
    }

    /// The order with this name in the preferences file.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|order| order.name() == name)
    }
}

/// How a click changes the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectMode {
    /// Only the item clicked (plain click).
    Single,
    /// Adds or removes the item (Ctrl+click).
    Toggle,
    /// All rows from the last plain or Ctrl click to the item (Shift+click).
    Range,
}

/// What a line of the tree shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A group.
    Group {
        /// Whether its content is shown below it.
        expanded: bool,
        /// Number of profiles in it, at any depth.
        profiles: usize,
    },
    /// A profile.
    Profile,
}

/// A line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// ID of the group or profile.
    pub id: ItemId,
    /// Group or profile.
    pub kind: RowKind,
    /// Its name.
    pub name: String,
    /// Indentation: 0 on the top level.
    pub depth: usize,
    /// Group it is in, `None` on the top level.
    pub parent: Option<ItemId>,
    /// Whether the automation considers the profile: its conditions are
    /// switched on.
    pub automatic: bool,
    /// Whether the item is provided centrally and cannot be changed.
    pub central: bool,
}

impl TreeRow {
    /// Whether the row is a group.
    pub fn is_group(&self) -> bool {
        matches!(self.kind, RowKind::Group { .. })
    }
}

/// A profile in the overview of a group or of several selected items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewRow {
    /// ID of the profile.
    pub id: ItemId,
    /// Name of the profile.
    pub name: String,
    /// Groups below the group shown, joined with " / "; empty directly in it.
    pub path: String,
    /// What the profile sets, e.g. `LAN: IPv4 192.168.0.10/24, DNS DHCP`.
    pub summary: String,
    /// Number of activations.
    pub activations: u64,
    /// Last activation, `yyyy-MM-dd HH:mm` local time.
    pub last_activated: Option<String>,
}

/// What a profile does as text, for the view of one that cannot be changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDetails {
    /// Name of the profile.
    pub name: String,
    /// Its note; empty without one.
    pub note: String,
    /// The conditions, if the automation considers the profile.
    pub automation: Option<String>,
    /// The subprofiles in their order.
    pub subprofiles: Vec<SubprofileDetails>,
}

/// A subprofile of [`ProfileDetails`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprofileDetails {
    /// Its name, with the adapter in parentheses.
    pub title: String,
    /// Whether the subprofile is applied.
    pub applies: bool,
    /// What each setting does and whether it is applied.
    pub settings: Vec<(String, bool)>,
}

/// Where dragged items are dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    /// Into a group, at the end.
    Into(ItemId),
    /// Before a group or profile, in its group.
    Before(ItemId),
    /// On the top level, at the end.
    TopLevel,
}

/// The tree of profiles from the service, the selection, search, filter,
/// sorting and the groups shown collapsed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileList {
    document: Option<ProfileDocument>,
    statistics: Statistics,
    central: BTreeSet<ItemId>,
    /// Selected groups and profiles in the order they were selected.
    selection: Vec<ItemId>,
    /// Start of a range selection.
    anchor: Option<ItemId>,
    search: String,
    filter: BTreeSet<&'static str>,
    sort: SortOrder,
    collapsed: BTreeSet<ItemId>,
}

impl ProfileList {
    /// Takes the profiles and statistics from the service. Selected items
    /// that are gone leave the selection.
    pub fn set_data(&mut self, data: ProfileData) {
        self.selection.retain(|id| data.document.contains_item(*id));
        if self
            .anchor
            .is_some_and(|id| !data.document.contains_item(id))
        {
            self.anchor = None;
        }
        self.document = Some(data.document);
        self.statistics = data.statistics;
        self.central = data.central;
    }

    /// Takes the profiles from the service, keeping the statistics and
    /// which items are provided centrally.
    pub fn set_document(&mut self, document: ProfileDocument) {
        let statistics = std::mem::take(&mut self.statistics);
        let central = std::mem::take(&mut self.central);
        self.set_data(ProfileData {
            document,
            statistics,
            central,
        });
    }

    /// Whether the group or profile is provided centrally and cannot be
    /// changed.
    pub fn is_central(&self, id: ItemId) -> bool {
        self.central.contains(&id)
    }

    /// The groups and profiles of the computer, without the central ones.
    fn own(&self) -> Option<ProfileDocument> {
        let mut document = self.document.clone()?;
        document.groups.retain(|group| !self.is_central(group.id));
        document
            .profiles
            .retain(|profile| !self.is_central(profile.id));
        Some(document)
    }

    /// Whether the profiles have been read from the service.
    pub fn is_loaded(&self) -> bool {
        self.document.is_some()
    }

    /// The profiles as read from the service.
    pub fn document(&self) -> Option<&ProfileDocument> {
        self.document.as_ref()
    }

    /// The statistics as read from the service.
    pub fn statistics(&self) -> &Statistics {
        &self.statistics
    }

    /// Whether there is no profile at all.
    pub fn has_profiles(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| !document.all_profiles().is_empty())
    }

    /// Whether there is neither a group nor a profile.
    pub fn is_empty(&self) -> bool {
        self.document
            .as_ref()
            .is_none_or(|document| document.groups.is_empty() && document.profiles.is_empty())
    }

    /// The saved profile with the ID.
    pub fn find(&self, id: ItemId) -> Option<&Profile> {
        self.document.as_ref()?.find_profile(id)
    }

    /// The group with the ID.
    pub fn find_group(&self, id: ItemId) -> Option<&ProfileGroup> {
        self.document.as_ref()?.find_group(id)
    }

    /// The group an item is in: `Some(None)` on the top level, `None` for
    /// an unknown item.
    pub fn parent_of(&self, id: ItemId) -> Option<Option<ItemId>> {
        self.document.as_ref()?.parent_of(id)
    }

    /// Names of the groups from the top to the item, joined with " / ".
    pub fn path_of(&self, id: ItemId) -> String {
        self.document.as_ref().map_or_else(String::new, |document| {
            document
                .groups_above(id)
                .iter()
                .map(|group| group.name.as_str())
                .collect::<Vec<_>>()
                .join(" / ")
        })
    }

    // --- view: search, filter, sorting, collapsed groups --------------

    /// The search text.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Changes the search text.
    pub fn set_search(&mut self, search: &str) {
        search.clone_into(&mut self.search);
    }

    /// The setting kinds a profile must apply one of to be shown; empty
    /// shows all.
    pub fn filter(&self) -> &BTreeSet<&'static str> {
        &self.filter
    }

    /// Adds a kind of [`filter_kinds`] to the filter or removes it.
    pub fn toggle_filter(&mut self, kind: &str) {
        if let Some((kind, _)) = filter_kinds().iter().find(|(name, _)| *name == kind)
            && !self.filter.remove(kind)
        {
            self.filter.insert(kind);
        }
    }

    /// Shows all profiles again, whatever they apply.
    pub fn clear_filter(&mut self) {
        self.filter.clear();
    }

    /// Whether search or filter hide profiles.
    pub fn is_filtered(&self) -> bool {
        !self.search.trim().is_empty() || !self.filter.is_empty()
    }

    /// The order of the profiles.
    pub fn sort(&self) -> SortOrder {
        self.sort
    }

    /// Changes the order of the profiles.
    pub fn set_sort(&mut self, sort: SortOrder) {
        self.sort = sort;
    }

    /// The groups shown collapsed.
    pub fn collapsed(&self) -> &BTreeSet<ItemId> {
        &self.collapsed
    }

    /// Shows these groups collapsed, e.g. as saved in the preferences.
    pub fn set_collapsed(&mut self, collapsed: BTreeSet<ItemId>) {
        self.collapsed = collapsed;
    }

    /// Shows or hides the content of a group. Returns whether this changed
    /// anything.
    pub fn set_expanded(&mut self, id: ItemId, expanded: bool) -> bool {
        if self.find_group(id).is_none() {
            return false;
        }
        if expanded {
            self.collapsed.remove(&id)
        } else {
            self.collapsed.insert(id)
        }
    }

    /// Whether a profile is shown with the current search and filter.
    fn shows(&self, profile: &Profile, path: &[&str]) -> bool {
        let applies_filter = self.filter.is_empty()
            || profile
                .settings_to_apply()
                .any(|selected| self.filter.contains(selected.setting.kind.name()));
        if !applies_filter {
            return false;
        }
        let search = self.search.trim().to_lowercase();
        if search.is_empty() {
            return true;
        }
        let text = search_text(profile, path).to_lowercase();
        search.split_whitespace().all(|word| text.contains(word))
    }

    /// The lines of the tree as shown: groups before profiles, sorted, the
    /// content of collapsed groups left out. With search or filter only the
    /// profiles shown and the groups above them appear, all expanded.
    pub fn rows(&self) -> Vec<TreeRow> {
        let Some(document) = &self.document else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        self.level_rows(
            &document.groups,
            &document.profiles,
            None,
            &mut Vec::new(),
            &mut rows,
        );
        rows
    }

    /// Adds the rows of one level; returns whether it shows anything.
    fn level_rows(
        &self,
        groups: &[ProfileGroup],
        profiles: &[Profile],
        parent: Option<ItemId>,
        path: &mut Vec<String>,
        rows: &mut Vec<TreeRow>,
    ) -> bool {
        let filtered = self.is_filtered();
        let depth = path.len();
        let start = rows.len();
        let mut groups: Vec<&ProfileGroup> = groups.iter().collect();
        if self.sort != SortOrder::Manual {
            groups.sort_by(|a, b| compare_names(&a.name, &b.name));
        }
        for group in groups {
            let at = rows.len();
            let expanded = filtered || !self.collapsed.contains(&group.id);
            rows.push(TreeRow {
                id: group.id,
                kind: RowKind::Group {
                    expanded,
                    profiles: group.profile_count(),
                },
                name: group.name.clone(),
                depth,
                parent,
                automatic: false,
                central: self.is_central(group.id),
            });
            path.push(group.name.clone());
            let mut inner = Vec::new();
            let shows = self.level_rows(
                &group.groups,
                &group.profiles,
                Some(group.id),
                path,
                &mut inner,
            );
            path.pop();
            if filtered && !shows {
                rows.truncate(at);
            } else if expanded {
                rows.extend(inner);
            }
        }
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        let mut shown: Vec<&Profile> = profiles
            .iter()
            .filter(|profile| !filtered || self.shows(profile, &names))
            .collect();
        self.sort_profiles(&mut shown);
        rows.extend(shown.into_iter().map(|profile| {
            TreeRow {
                id: profile.id,
                kind: RowKind::Profile,
                name: profile.name.clone(),
                depth,
                parent,
                automatic: profile
                    .automation
                    .as_ref()
                    .is_some_and(|automation| automation.is_active()),
                central: self.is_central(profile.id),
            }
        }));
        rows.len() > start
    }

    fn sort_profiles(&self, profiles: &mut [&Profile]) {
        let numbers =
            |profile: &Profile| self.statistics.get(profile.id).cloned().unwrap_or_default();
        let newest_first = |a: &Option<String>, b: &Option<String>| match (a, b) {
            (Some(a), Some(b)) => b.cmp(a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        let order = |a: &ProfileStatistics, b: &ProfileStatistics| match self.sort {
            SortOrder::Manual | SortOrder::Name => Ordering::Equal,
            SortOrder::LastActivated => newest_first(&a.last_activated, &b.last_activated),
            SortOrder::Activations => b.activations.cmp(&a.activations),
            SortOrder::LastChanged => newest_first(&a.last_changed, &b.last_changed),
        };
        if self.sort != SortOrder::Manual {
            profiles.sort_by(|a, b| {
                order(&numbers(a), &numbers(b)).then_with(|| compare_names(&a.name, &b.name))
            });
        }
    }

    // --- selection ----------------------------------------------------

    /// The selected groups and profiles.
    pub fn selection(&self) -> &[ItemId] {
        &self.selection
    }

    /// Whether the item is selected.
    pub fn is_selected(&self, id: ItemId) -> bool {
        self.selection.contains(&id)
    }

    /// The profile, if it is the only item selected.
    pub fn selected_profile(&self) -> Option<ItemId> {
        match self.selection.as_slice() {
            [id] if self.find(*id).is_some() => Some(*id),
            _ => None,
        }
    }

    /// The group, if it is the only item selected.
    pub fn selected_group(&self) -> Option<ItemId> {
        match self.selection.as_slice() {
            [id] if self.find_group(*id).is_some() => Some(*id),
            _ => None,
        }
    }

    /// Selects exactly these items; unknown ones are left out.
    pub fn select_only(&mut self, ids: &[ItemId]) {
        self.selection = ids
            .iter()
            .copied()
            .filter(|id| self.document.as_ref().is_some_and(|d| d.contains_item(*id)))
            .collect();
        self.anchor = self.selection.last().copied();
    }

    /// The selection after a click on an item.
    pub fn selection_after(&self, id: ItemId, mode: SelectMode) -> Vec<ItemId> {
        let known = self.document.as_ref().is_some_and(|d| d.contains_item(id));
        if !known {
            return self.selection.clone();
        }
        match mode {
            SelectMode::Single => vec![id],
            SelectMode::Toggle => {
                let mut selection = self.selection.clone();
                if let Some(index) = selection.iter().position(|selected| *selected == id) {
                    selection.remove(index);
                } else {
                    selection.push(id);
                }
                selection
            }
            SelectMode::Range => {
                let rows = self.rows();
                let position = |id: ItemId| rows.iter().position(|row| row.id == id);
                match (self.anchor.and_then(position), position(id)) {
                    (Some(from), Some(to)) => {
                        let (low, high) = (from.min(to), from.max(to));
                        rows[low..=high].iter().map(|row| row.id).collect()
                    }
                    _ => vec![id],
                }
            }
        }
    }

    /// Changes the selection for a click on an item.
    pub fn select(&mut self, id: ItemId, mode: SelectMode) {
        let anchor = self.anchor;
        self.selection = self.selection_after(id, mode);
        self.anchor = match mode {
            SelectMode::Range => anchor.or(Some(id)),
            SelectMode::Single | SelectMode::Toggle => Some(id),
        };
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.anchor = None;
    }

    /// The row `delta` lines below (above, if negative) the last item
    /// clicked, or the first row if none is.
    pub fn neighbour(&self, delta: isize) -> Option<ItemId> {
        let rows = self.rows();
        let current = self
            .anchor
            .and_then(|id| rows.iter().position(|row| row.id == id));
        let index = match current {
            None => 0,
            Some(index) => index
                .checked_add_signed(delta)
                .unwrap_or(0)
                .min(rows.len().saturating_sub(1)),
        };
        rows.get(index).map(|row| row.id)
    }

    /// The group new items go into: the group selected, or the group of the
    /// item clicked last, or the top level. Nothing goes into a central
    /// group.
    pub fn target_group(&self) -> Option<ItemId> {
        let id = self
            .anchor
            .filter(|id| self.selection.contains(id) && !self.is_central(*id))?;
        if self.find_group(id).is_some() {
            Some(id)
        } else {
            self.parent_of(id).flatten()
        }
    }

    /// The selected profiles and those in selected groups, in tree order,
    /// each once.
    pub fn selected_profiles(&self) -> Vec<&Profile> {
        let Some(document) = &self.document else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for profile in document.all_profiles() {
            let inside = self.selection.contains(&profile.id)
                || document
                    .groups_above(profile.id)
                    .iter()
                    .any(|group| self.selection.contains(&group.id));
            if inside && seen.insert(profile.id) {
                out.push(profile);
            }
        }
        out
    }

    /// What dropping the dragged item moves where: the items (the
    /// selection if the item is part of it), the target group and the item
    /// to place them before. `None` if the drop changes nothing or is not
    /// allowed, such as a group into itself or anything central.
    pub fn plan_drop(
        &self,
        dragged: ItemId,
        target: DropTarget,
    ) -> Option<(Vec<ItemId>, Option<ItemId>, Option<ItemId>)> {
        // Central items are not in it, so they neither move nor take any.
        let document = self.own()?;
        let items: Vec<ItemId> = if self.selection.contains(&dragged) {
            self.selection.clone()
        } else {
            vec![dragged]
        };
        let (group, before) = match target {
            DropTarget::Into(group) => (Some(group), None),
            DropTarget::TopLevel => (None, None),
            // The central items stand behind the own ones.
            DropTarget::Before(item) if self.is_central(item) => {
                self.parent_of(item)?.is_none().then_some((None, None))?
            }
            DropTarget::Before(item) => {
                let parent = document.parent_of(item)?;
                // Without manual order the place within the group is given
                // by the sorting.
                if self.sort == SortOrder::Manual && !items.contains(&item) {
                    (parent, Some(item))
                } else {
                    (parent, None)
                }
            }
        };
        let mut moved = document.clone();
        moved.move_items(&items, group, before).ok()?;
        (moved != document).then_some((items, group, before))
    }

    // --- names --------------------------------------------------------

    /// Checks a profile name and returns it trimmed. Names are unique among
    /// the profiles of a group; `group` is the group the profile is in or
    /// goes to, `except` the profile being renamed. The names of central
    /// profiles are free: one that arrives later must not block saving.
    pub fn validate(
        &self,
        name: &str,
        group: Option<ItemId>,
        except: Option<ItemId>,
    ) -> Result<String, NameError> {
        let name = check_name(name)?;
        if self.profile_name_taken(&name, group, except, false) {
            return Err(NameError::Duplicate);
        }
        Ok(name)
    }

    /// Checks a group name among the groups of `parent` and returns it
    /// trimmed; `except` is the group being renamed.
    pub fn validate_group(
        &self,
        name: &str,
        parent: Option<ItemId>,
        except: Option<ItemId>,
    ) -> Result<String, NameError> {
        let name = check_name(name)?;
        if self.group_name_taken(&name, parent, except, false) {
            return Err(NameError::DuplicateGroup);
        }
        Ok(name)
    }

    fn level(&self, group: Option<ItemId>) -> (&[ProfileGroup], &[Profile]) {
        match (group, &self.document) {
            (_, None) => (&[], &[]),
            (None, Some(document)) => (&document.groups, &document.profiles),
            (Some(id), Some(document)) => document
                .find_group(id)
                .map_or((&[][..], &[][..]), |group| (&group.groups, &group.profiles)),
        }
    }

    fn profile_name_taken(
        &self,
        name: &str,
        group: Option<ItemId>,
        except: Option<ItemId>,
        with_central: bool,
    ) -> bool {
        let lower = name.to_lowercase();
        self.level(group).1.iter().any(|profile| {
            Some(profile.id) != except
                && (with_central || !self.is_central(profile.id))
                && profile.name.to_lowercase() == lower
        })
    }

    fn group_name_taken(
        &self,
        name: &str,
        parent: Option<ItemId>,
        except: Option<ItemId>,
        with_central: bool,
    ) -> bool {
        let lower = name.to_lowercase();
        self.level(parent).0.iter().any(|group| {
            Some(group.id) != except
                && (with_central || !self.is_central(group.id))
                && group.name.to_lowercase() == lower
        })
    }

    /// `base`, or `base 2`, `base 3` … if another profile of the group has
    /// the name.
    pub fn unique_name(&self, base: &str, group: Option<ItemId>) -> String {
        unique(base, |name| {
            self.profile_name_taken(name, group, None, true)
        })
    }

    /// Like [`ProfileList::unique_name`], also avoiding the names in `also`,
    /// e.g. of profiles pasted together.
    pub fn unique_name_besides(
        &self,
        base: &str,
        group: Option<ItemId>,
        also: &[String],
    ) -> String {
        unique(base, |name| {
            let lower = name.to_lowercase();
            self.profile_name_taken(name, group, None, true)
                || also.iter().any(|taken| taken.to_lowercase() == lower)
        })
    }

    /// Like [`ProfileList::unique_name`] for a group in `parent`.
    pub fn unique_group_name(&self, base: &str, parent: Option<ItemId>) -> String {
        unique(base, |name| self.group_name_taken(name, parent, None, true))
    }

    // --- texts --------------------------------------------------------

    /// Tooltip of a profile: name, note, what each subprofile applies and
    /// how often it was activated.
    pub fn tooltip(&self, id: ItemId, utc_offset_minutes: i32) -> Option<String> {
        let profile = self.find(id)?;
        let mut lines = vec![profile.name.clone()];
        if let Some(note) = profile
            .note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            lines.extend(note.lines().map(str::to_owned));
        }
        let summary = summary_lines(profile);
        if summary.is_empty() {
            lines.push(tr!("profile-list.applies-nothing").to_owned());
        } else {
            lines.extend(summary);
        }
        if let Some(automation) = profile.automation.as_ref().filter(|a| a.is_active()) {
            lines.push(tr!(
                "profile-list.automatic",
                automation = automation.describe()
            ));
        }
        if self.is_central(id) {
            lines.push(tr!("common.provided-centrally-read-only").to_owned());
        }
        lines.push(self.use_text(id, utc_offset_minutes));
        Some(lines.join("\n"))
    }

    /// What a profile does, for the view of one that cannot be changed.
    pub fn details(&self, id: ItemId) -> Option<ProfileDetails> {
        let profile = self.find(id)?;
        Some(ProfileDetails {
            name: profile.name.clone(),
            note: profile
                .note
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned(),
            automation: profile
                .automation
                .as_ref()
                .filter(|automation| automation.is_active())
                .map(|automation| automation.describe()),
            subprofiles: profile
                .subprofiles
                .iter()
                .map(|subprofile| SubprofileDetails {
                    title: match &subprofile.adapter {
                        Some(adapter) => {
                            format!("{} ({})", subprofile.name, adapter.describe())
                        }
                        None => subprofile.name.clone(),
                    },
                    applies: subprofile.apply,
                    settings: subprofile
                        .settings
                        .iter()
                        .map(|setting| (setting.kind.describe(), setting.apply))
                        .collect(),
                })
                .collect(),
        })
    }

    /// How often a profile was activated, e.g. `Activated 3 times, last
    /// 2026-12-05 14:03` or `Never activated`.
    pub fn use_text(&self, id: ItemId, utc_offset_minutes: i32) -> String {
        let numbers = self.statistics.get(id).cloned().unwrap_or_default();
        let last = numbers
            .last_activated
            .as_deref()
            .and_then(|time| short_time(time, utc_offset_minutes));
        match (numbers.activations, last) {
            (0, _) => tr!("profile-list.never-activated").to_owned(),
            (1, Some(last)) => tr!("profile-list.activated-once-with-time", last),
            (count, Some(last)) => tr!("profile-list.activated-times-last", count, last),
            (1, None) => tr!("profile-list.activated-once").to_owned(),
            (count, None) => tr!("profile-list.activated-times", count),
        }
    }

    /// The profiles of the overview of a group: all profiles in it at any
    /// depth, in the order of the tree.
    pub fn group_overview(&self, group: ItemId, utc_offset_minutes: i32) -> Vec<OverviewRow> {
        let Some(found) = self.find_group(group) else {
            return Vec::new();
        };
        let top = self.path_of(group);
        let ids: Vec<ItemId> = self
            .profiles_in_tree_order(found)
            .into_iter()
            .map(|profile| profile.id)
            .collect();
        ids.into_iter()
            .filter_map(|id| self.overview_row(id, utc_offset_minutes, Some((&top, &found.name))))
            .collect()
    }

    /// The profiles of the overview of several selected items.
    pub fn selection_overview(&self, utc_offset_minutes: i32) -> Vec<OverviewRow> {
        let ids: Vec<ItemId> = self.selected_profiles().iter().map(|p| p.id).collect();
        ids.into_iter()
            .filter_map(|id| self.overview_row(id, utc_offset_minutes, None))
            .collect()
    }

    /// The profiles of a group as the tree shows them: sorted, subgroups
    /// first.
    fn profiles_in_tree_order<'a>(&self, group: &'a ProfileGroup) -> Vec<&'a Profile> {
        let mut groups: Vec<&ProfileGroup> = group.groups.iter().collect();
        if self.sort != SortOrder::Manual {
            groups.sort_by(|a, b| compare_names(&a.name, &b.name));
        }
        let mut out = Vec::new();
        for inner in groups {
            out.extend(self.profiles_in_tree_order(inner));
        }
        let mut profiles: Vec<&Profile> = group.profiles.iter().collect();
        self.sort_profiles(&mut profiles);
        out.extend(profiles);
        out
    }

    fn overview_row(
        &self,
        id: ItemId,
        utc_offset_minutes: i32,
        below: Option<(&str, &str)>,
    ) -> Option<OverviewRow> {
        let profile = self.find(id)?;
        let full = self.path_of(id);
        let path = match below {
            // The path below the group shown.
            Some((top, name)) => {
                let shown = if top.is_empty() {
                    name.to_owned()
                } else {
                    format!("{top} / {name}")
                };
                full.strip_prefix(&shown)
                    .map(|rest| rest.trim_start_matches(" / ").to_owned())
                    .unwrap_or(full)
            }
            None => full,
        };
        let numbers = self.statistics.get(id).cloned().unwrap_or_default();
        Some(OverviewRow {
            id,
            name: profile.name.clone(),
            path,
            summary: summary_lines(profile).join("; "),
            activations: numbers.activations,
            last_activated: numbers
                .last_activated
                .as_deref()
                .and_then(|time| short_time(time, utc_offset_minutes)),
        })
    }
}

/// Compares names for sorting: case ignored, then as written.
fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn check_name(name: &str) -> Result<String, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(NameError::TooLong);
    }
    Ok(name.to_owned())
}

fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !taken(name))
        .expect("some number is free")
}

/// A time of the statistics as `yyyy-MM-dd HH:mm` local time.
fn short_time(time: &str, utc_offset_minutes: i32) -> Option<String> {
    netmorph_core::log::display_time(time, utc_offset_minutes).map(|text| text[..16].to_owned())
}

/// One line per applied subprofile: its name, adapter and what its applied
/// settings do, e.g. `LAN (Ethernet 5): IPv4 192.168.0.10/24, DNS DHCP`.
fn summary_lines(profile: &Profile) -> Vec<String> {
    profile
        .subprofiles
        .iter()
        .filter(|subprofile| subprofile.apply)
        .filter_map(|subprofile| {
            let settings: Vec<String> = subprofile
                .settings
                .iter()
                .filter(|setting| setting.apply)
                .map(|setting| setting.kind.describe())
                .collect();
            if settings.is_empty() {
                return None;
            }
            let adapter = subprofile
                .adapter
                .as_ref()
                .map(|adapter| format!(" ({})", adapter.describe()))
                .unwrap_or_default();
            Some(format!(
                "{}{adapter}: {}",
                subprofile.name,
                settings.join(", ")
            ))
        })
        .collect()
}

/// The text the search looks in: names of the profile, its groups and
/// subprofiles, the note, the adapters and every value of the settings,
/// such as addresses and host names.
fn search_text(profile: &Profile, path: &[&str]) -> String {
    fn values(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Number(number) => out.push(number.to_string()),
            Value::Array(items) => items.iter().for_each(|item| values(item, out)),
            Value::Object(map) => map.values().for_each(|item| values(item, out)),
            Value::Bool(_) | Value::Null => {}
        }
    }
    let mut parts: Vec<String> = vec![profile.name.clone()];
    parts.extend(path.iter().map(|name| (*name).to_owned()));
    parts.extend(profile.note.clone());
    for subprofile in &profile.subprofiles {
        parts.push(subprofile.name.clone());
        if let Some(adapter) = &subprofile.adapter
            && let Ok(value) = serde_json::to_value(adapter)
        {
            values(&value, &mut parts);
        }
        for setting in &subprofile.settings {
            if let Ok(value) = serde_json::to_value(&setting.kind) {
                values(&value, &mut parts);
            }
        }
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use netmorph_core::interface_metric::InterfaceMetricSetting;
    use netmorph_core::profile::Subprofile;
    use netmorph_core::setting::{Setting, SettingKind};

    fn metric(metric: u32) -> Setting {
        Setting::new(SettingKind::InterfaceMetric(InterfaceMetricSetting {
            metric: Some(metric),
        }))
    }

    /// Customer (Hall 3 (M1), M2), Customer B (empty), top level: DHCP,
    /// Machine 192.168.0.x.
    fn document() -> ProfileDocument {
        let mut hall = ProfileGroup::new("Hall 3");
        hall.profiles.push(Profile::new("M1"));
        let mut customer = ProfileGroup::new("Customer");
        customer.groups.push(hall);
        customer.profiles.push(Profile::new("M2"));
        ProfileDocument {
            groups: vec![customer, ProfileGroup::new("Customer B")],
            profiles: vec![Profile::new("DHCP"), Profile::new("Machine 192.168.0.x")],
        }
    }

    fn list() -> ProfileList {
        let mut list = ProfileList::default();
        list.set_document(document());
        list
    }

    fn id(list: &ProfileList, name: &str) -> ItemId {
        list.rows()
            .into_iter()
            .find(|row| row.name == name)
            .map(|row| row.id)
            .unwrap_or_else(|| panic!("no row {name}"))
    }

    /// The rows as text: indentation, `+` or `-` for groups.
    fn outline(list: &ProfileList) -> Vec<String> {
        list.rows()
            .into_iter()
            .map(|row| {
                let marker = match row.kind {
                    RowKind::Group { expanded: true, .. } => "- ",
                    RowKind::Group {
                        expanded: false, ..
                    } => "+ ",
                    RowKind::Profile => "",
                };
                format!("{}{marker}{}", "  ".repeat(row.depth), row.name)
            })
            .collect()
    }

    #[test]
    fn rows_show_groups_before_profiles_with_depth() {
        let list = list();
        assert!(list.is_loaded());
        assert_eq!(
            outline(&list),
            [
                "- Customer",
                "  - Hall 3",
                "    M1",
                "  M2",
                "- Customer B",
                "DHCP",
                "Machine 192.168.0.x"
            ]
        );
        let rows = list.rows();
        assert_eq!(
            rows[0].kind,
            RowKind::Group {
                expanded: true,
                profiles: 2
            }
        );
        assert_eq!(rows[2].parent, Some(rows[1].id));
        assert_eq!(list.path_of(rows[2].id), "Customer / Hall 3");
    }

    #[test]
    fn collapsed_groups_hide_their_content() {
        let mut list = list();
        let customer = id(&list, "Customer");
        assert!(list.set_expanded(customer, false));
        assert!(!list.set_expanded(customer, false));
        assert_eq!(outline(&list)[..2], ["+ Customer", "- Customer B"]);
        assert!(!list.set_expanded(id(&list, "DHCP"), false));
        list.set_search("m1");
        assert_eq!(outline(&list), ["- Customer", "  - Hall 3", "    M1"]);
    }

    #[test]
    fn search_looks_in_names_groups_notes_and_settings() {
        let mut document = document();
        let mut profile = Profile::new("Line 4");
        profile.note = Some("Cabinet left".to_owned());
        let mut lan = Subprofile::new("Profinet");
        lan.settings.push(metric(4711));
        profile.subprofiles.push(lan);
        document.groups[1].profiles.push(profile);
        let mut list = ProfileList::default();
        list.set_document(document);
        for (search, shown) in [
            (" machine ", vec!["Machine 192.168.0.x"]),
            ("hall", vec!["Customer", "Hall 3", "M1"]),
            ("cabinet", vec!["Customer B", "Line 4"]),
            ("profinet 4711", vec!["Customer B", "Line 4"]),
            ("4711 office", vec![]),
        ] {
            list.set_search(search);
            let names: Vec<String> = list.rows().into_iter().map(|row| row.name).collect();
            assert_eq!(names, shown, "{search}");
        }
        assert!(list.is_filtered());
        list.set_search("");
        assert!(!list.is_filtered());
        assert_eq!(list.rows().len(), 8);
    }

    #[test]
    fn filter_shows_profiles_that_apply_a_kind() {
        let mut document = document();
        let mut lan = Subprofile::new("LAN");
        lan.settings
            .push(Setting::new(SettingKind::Ipv4(Default::default())));
        document.profiles[0].subprofiles.push(lan.clone());
        lan.apply = false;
        document.profiles[1].subprofiles.push(lan);
        let mut list = ProfileList::default();
        list.set_document(document);
        list.toggle_filter("ipv4");
        list.toggle_filter("unknown");
        assert_eq!(list.filter().len(), 1);
        let names: Vec<String> = list.rows().into_iter().map(|row| row.name).collect();
        assert_eq!(names, ["DHCP"]);
        list.toggle_filter("ipv4");
        assert!(!list.is_filtered());
        list.toggle_filter("hosts");
        assert!(list.rows().is_empty());
        list.clear_filter();
        assert_eq!(list.rows().len(), 7);
    }

    #[test]
    fn sorting_orders_profiles_within_their_group() {
        let mut list = list();
        let m1 = id(&list, "M1");
        let dhcp = id(&list, "DHCP");
        let machine = id(&list, "Machine 192.168.0.x");
        let mut statistics = Statistics::default();
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        statistics.record_activation(dhcp, at(10));
        statistics.record_activation(machine, at(20));
        statistics.record_activation(machine, at(30));
        statistics.record_change(dhcp, at(40));
        list.set_data(ProfileData {
            document: document_with_ids(&list),
            statistics,
            central: BTreeSet::new(),
        });
        let top = |list: &ProfileList| -> Vec<String> {
            list.rows()
                .into_iter()
                .filter(|row| row.depth == 0)
                .map(|row| row.name)
                .collect()
        };
        list.set_sort(SortOrder::Activations);
        assert_eq!(
            top(&list),
            ["Customer", "Customer B", "Machine 192.168.0.x", "DHCP"]
        );
        list.set_sort(SortOrder::LastChanged);
        assert_eq!(
            top(&list),
            ["Customer", "Customer B", "DHCP", "Machine 192.168.0.x"]
        );
        list.set_sort(SortOrder::LastActivated);
        assert_eq!(top(&list)[2..], ["Machine 192.168.0.x", "DHCP"]);
        list.set_sort(SortOrder::Name);
        assert_eq!(top(&list)[2..], ["DHCP", "Machine 192.168.0.x"]);
        assert!(
            list.use_text(machine, 60)
                .starts_with("Activated 2 times, last 1970-01-01 01:00")
        );
        assert_eq!(list.use_text(m1, 0), "Never activated");
        for order in SortOrder::ALL {
            assert_eq!(SortOrder::from_name(order.name()), Some(order));
        }
    }

    fn document_with_ids(list: &ProfileList) -> ProfileDocument {
        list.document().unwrap().clone()
    }

    #[test]
    fn selection_follows_clicks_with_ctrl_and_shift() {
        let mut list = list();
        let hall = id(&list, "Hall 3");
        let m2 = id(&list, "M2");
        let dhcp = id(&list, "DHCP");
        list.select(m2, SelectMode::Single);
        assert_eq!(list.selected_profile(), Some(m2));
        assert_eq!(list.target_group(), Some(id(&list, "Customer")));
        list.select(dhcp, SelectMode::Toggle);
        assert_eq!(list.selection(), [m2, dhcp]);
        assert_eq!(list.selected_profile(), None);
        list.select(m2, SelectMode::Toggle);
        assert_eq!(list.selection(), [dhcp]);
        // The last Ctrl+click is the start of the range, also if it removed
        // the item.
        list.select(hall, SelectMode::Range);
        assert_eq!(list.selection(), [hall, id(&list, "M1"), m2]);
        list.select(dhcp, SelectMode::Single);
        list.select(hall, SelectMode::Range);
        assert_eq!(list.selection().len(), 5);
        list.select(hall, SelectMode::Single);
        assert_eq!(list.selected_group(), Some(hall));
        assert_eq!(list.target_group(), Some(hall));
        assert_eq!(list.neighbour(1), Some(id(&list, "M1")));
        assert_eq!(list.neighbour(-5), Some(id(&list, "Customer")));
        list.clear_selection();
        assert_eq!(list.target_group(), None);
        assert_eq!(list.neighbour(1), Some(id(&list, "Customer")));
    }

    #[test]
    fn selection_survives_a_reload_only_for_existing_items() {
        let mut list = list();
        let dhcp = id(&list, "DHCP");
        list.select(dhcp, SelectMode::Single);
        assert_eq!(list.find(dhcp).map(|p| p.name.as_str()), Some("DHCP"));
        let mut document = list.document().unwrap().clone();
        list.set_document(document.clone());
        assert_eq!(list.selection(), [dhcp]);
        document.profiles.remove(0);
        list.set_document(document);
        assert!(list.selection().is_empty());
        list.select(ItemId::random(), SelectMode::Single);
        assert!(list.selection().is_empty());
    }

    #[test]
    fn selected_profiles_include_those_of_selected_groups() {
        let mut list = list();
        let customer = id(&list, "Customer");
        let m1 = id(&list, "M1");
        let dhcp = id(&list, "DHCP");
        list.select_only(&[dhcp, m1, customer]);
        let names: Vec<&str> = list
            .selected_profiles()
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["M1", "M2", "DHCP"]);
    }

    #[test]
    fn drops_move_the_selection_or_the_dragged_item() {
        let mut list = list();
        let customer = id(&list, "Customer");
        let hall = id(&list, "Hall 3");
        let m2 = id(&list, "M2");
        let dhcp = id(&list, "DHCP");
        let machine = id(&list, "Machine 192.168.0.x");
        list.select_only(&[dhcp, machine]);
        assert_eq!(
            list.plan_drop(dhcp, DropTarget::Into(hall)),
            Some((vec![dhcp, machine], Some(hall), None))
        );
        assert_eq!(
            list.plan_drop(m2, DropTarget::Before(dhcp)),
            Some((vec![m2], None, Some(dhcp)))
        );
        // Nothing changes or not allowed.
        assert_eq!(list.plan_drop(dhcp, DropTarget::TopLevel), None);
        assert_eq!(list.plan_drop(customer, DropTarget::Into(hall)), None);
        assert_eq!(list.plan_drop(machine, DropTarget::Before(dhcp)), None);
        list.set_sort(SortOrder::Name);
        assert_eq!(
            list.plan_drop(m2, DropTarget::Before(dhcp)),
            Some((vec![m2], None, None))
        );
    }

    #[test]
    fn central_items_take_and_give_nothing() {
        let mut list = list();
        let customer = id(&list, "Customer");
        let m1 = id(&list, "M1");
        let hall = id(&list, "Hall 3");
        let dhcp = id(&list, "DHCP");
        let machine = id(&list, "Machine 192.168.0.x");
        let own = ProfileGroup::new("Own");
        let mut document = document_with_ids(&list);
        document.groups.insert(0, own.clone());
        list.set_data(ProfileData {
            central: netmorph_core::central::items_below(
                &document,
                &BTreeSet::from([customer, machine]),
            ),
            document,
            statistics: Statistics::default(),
        });
        let central = |id: ItemId| list.rows().iter().any(|row| row.id == id && row.central);
        assert!(central(customer) && central(hall) && central(m1) && central(machine));
        assert!(!central(dhcp) && !central(own.id));

        for (dragged, target) in [
            (customer, DropTarget::Into(own.id)),
            (m1, DropTarget::TopLevel),
            (dhcp, DropTarget::Into(customer)),
            (dhcp, DropTarget::Before(m1)),
            // It is the last of the own ones already.
            (dhcp, DropTarget::Before(machine)),
        ] {
            assert_eq!(list.plan_drop(dragged, target), None, "{target:?}");
        }
        assert_eq!(
            list.plan_drop(dhcp, DropTarget::Into(own.id)),
            Some((vec![dhcp], Some(own.id), None))
        );

        list.select(m1, SelectMode::Single);
        assert_eq!(list.target_group(), None);
        list.select(own.id, SelectMode::Single);
        assert_eq!(list.target_group(), Some(own.id));

        // An own name may be one of a central profile, a new one avoids it.
        let name = "Machine 192.168.0.x";
        assert!(list.validate(name, None, Some(dhcp)).is_ok());
        assert_ne!(list.unique_name(name, None), name);
        assert!(list.tooltip(machine, 0).unwrap().contains("read-only"));
        assert!(!list.tooltip(dhcp, 0).unwrap().contains("read-only"));
    }

    #[test]
    fn details_tell_what_a_profile_does() {
        let mut profile = Profile::new("Line 1");
        profile.note = Some(" Cabinet left ".to_owned());
        let mut lan = Subprofile::new("LAN");
        lan.settings = vec![metric(5)];
        let mut off = metric(6);
        off.apply = false;
        lan.settings.push(off);
        profile.subprofiles.push(lan);
        let mut list = ProfileList::default();
        let id = profile.id;
        list.set_document(ProfileDocument {
            groups: Vec::new(),
            profiles: vec![profile],
        });
        let details = list.details(id).unwrap();
        assert_eq!(
            (details.name.as_str(), details.note.as_str()),
            ("Line 1", "Cabinet left")
        );
        assert_eq!(details.automation, None);
        let [lan] = details.subprofiles.as_slice() else {
            panic!("one subprofile");
        };
        assert_eq!((lan.title.as_str(), lan.applies), ("LAN", true));
        let applied: Vec<bool> = lan.settings.iter().map(|setting| setting.1).collect();
        assert_eq!(applied, [true, false]);
        assert!(lan.settings[0].0.contains('5'));
    }

    #[test]
    fn names_are_unique_within_their_group() {
        let list = list();
        let customer = id(&list, "Customer");
        let dhcp = id(&list, "DHCP");
        assert_eq!(
            list.validate("  Line 3 ", None, None),
            Ok("Line 3".to_owned())
        );
        assert_eq!(list.validate("  ", None, None), Err(NameError::Empty));
        assert_eq!(
            list.validate(&"x".repeat(MAX_NAME_LEN + 1), None, None),
            Err(NameError::TooLong)
        );
        assert_eq!(list.validate("dhcp", None, None), Err(NameError::Duplicate));
        assert_eq!(
            list.validate("dhcp", None, Some(dhcp)),
            Ok("dhcp".to_owned())
        );
        assert_eq!(
            list.validate("dhcp", Some(customer), None),
            Ok("dhcp".to_owned())
        );
        let long = "ä".repeat(MAX_NAME_LEN);
        assert_eq!(list.validate(&long, None, None), Ok(long.clone()));
        assert_eq!(
            list.validate_group("hall 3", Some(customer), None),
            Err(NameError::DuplicateGroup)
        );
        assert_eq!(
            list.validate_group("hall 3", None, None),
            Ok("hall 3".to_owned())
        );
    }

    #[test]
    fn unique_names_get_a_number() {
        let mut list = list();
        let customer = id(&list, "Customer");
        assert_eq!(list.unique_name("Office", None), "Office");
        assert_eq!(list.unique_name("dhcp", None), "dhcp 2");
        assert_eq!(list.unique_name("dhcp", Some(customer)), "dhcp");
        assert_eq!(list.unique_group_name("Customer", None), "Customer 2");
        let mut document = list.document().unwrap().clone();
        document.profiles.push(Profile::new("DHCP 2"));
        list.set_document(document);
        assert_eq!(list.unique_name("DHCP", None), "DHCP 3");
    }

    #[test]
    fn tooltip_names_the_conditions_of_an_automatic_profile() {
        use netmorph_core::adapter::ConnectionKind;
        use netmorph_core::automation::{
            AdapterCondition, Automation, Condition, LinkState, any_adapter,
        };

        let mut document = document();
        let mut automation = Automation::default();
        automation
            .conditions
            .push(Condition::Adapter(AdapterCondition {
                adapter: any_adapter(ConnectionKind::Lan),
                state: LinkState::Connected,
            }));
        document.groups[0].groups[0].profiles[0].automation = Some(automation.clone());
        let mut list = ProfileList::default();
        list.set_document(document.clone());
        let m1 = id(&list, "M1");
        assert_eq!(
            list.tooltip(m1, 0).unwrap(),
            "M1\nApplies nothing\nAutomatic: any LAN adapter connected\nNever activated"
        );
        // Switched off, the conditions are not named.
        automation.apply = false;
        document.groups[0].groups[0].profiles[0].automation = Some(automation);
        list.set_document(document);
        assert_eq!(
            list.tooltip(m1, 0).unwrap(),
            "M1\nApplies nothing\nNever activated"
        );
    }

    #[test]
    fn tooltip_and_overview_summarize_the_profiles() {
        let mut document = document();
        let profile = &mut document.groups[0].groups[0].profiles[0];
        profile.note = Some("Cabinet left\nDoor 2".to_owned());
        let mut lan = Subprofile::new("LAN");
        lan.settings.push(metric(4));
        let mut off = Subprofile::new("Off");
        off.apply = false;
        off.settings.push(metric(5));
        profile.subprofiles = vec![lan, off];
        let mut list = ProfileList::default();
        list.set_document(document);
        let m1 = id(&list, "M1");
        assert_eq!(
            list.tooltip(m1, 0).unwrap(),
            "M1\nCabinet left\nDoor 2\nLAN: Interface metric 4\nNever activated"
        );
        assert_eq!(
            list.tooltip(id(&list, "M2"), 0).unwrap(),
            "M2\nApplies nothing\nNever activated"
        );
        let overview = list.group_overview(id(&list, "Customer"), 0);
        let rows: Vec<(&str, &str, &str)> = overview
            .iter()
            .map(|row| (row.name.as_str(), row.path.as_str(), row.summary.as_str()))
            .collect();
        assert_eq!(
            rows,
            [("M1", "Hall 3", "LAN: Interface metric 4"), ("M2", "", "")]
        );
        list.select_only(&[m1, id(&list, "DHCP")]);
        let paths: Vec<String> = list
            .selection_overview(0)
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(paths, ["Customer / Hall 3", ""]);
    }

    #[test]
    fn errors_have_messages() {
        for error in [
            NameError::Empty,
            NameError::TooLong,
            NameError::Duplicate,
            NameError::DuplicateGroup,
        ] {
            assert!(!error.to_string().is_empty());
        }
    }
}
