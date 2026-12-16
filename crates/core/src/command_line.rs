// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Activation from the command line: finding profiles by name or ID and the
//! exit codes of `netmorph` and `netmorph-app`.

use std::fmt;

use netmorph_i18n::tr;

use crate::activation::StepStatus;
use crate::profile::{ItemId, Profile, ProfileDocument, ProfileGroup};

/// Result of a program run, the same for the console program and the app.
///
/// The codes 0 to 3 follow the overall status of an activation. With several
/// profiles the worst result counts: canceled before failed before warning
/// before success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExitStatus {
    /// Every step succeeded or was unchanged; any other command succeeded.
    Success,
    /// A step ended with a warning.
    Warning,
    /// A step failed, a profile could not be activated, for example because
    /// another activation runs, or another command failed.
    Failed,
    /// The activation was canceled.
    Canceled,
    /// The service is not available or the profiles cannot be read; nothing
    /// was activated.
    ServiceUnavailable,
    /// A profile was not found or its name is ambiguous; nothing was
    /// activated.
    ProfileNotFound,
    /// Unknown command or wrong arguments.
    Usage,
}

impl ExitStatus {
    /// The exit code of the process.
    pub fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::Warning => 1,
            Self::Failed => 2,
            Self::Canceled => 3,
            Self::ServiceUnavailable => 4,
            Self::ProfileNotFound => 5,
            Self::Usage => 6,
        }
    }

    /// The status for the overall status of one activation.
    pub fn of_activation(status: StepStatus) -> Self {
        match status {
            StepStatus::Succeeded | StepStatus::Skipped => Self::Success,
            StepStatus::Warning => Self::Warning,
            StepStatus::Failed => Self::Failed,
            StepStatus::Canceled => Self::Canceled,
        }
    }

    /// The worst status of several activations, [`Self::Success`] without
    /// any.
    pub fn of_activations(statuses: impl IntoIterator<Item = StepStatus>) -> Self {
        statuses
            .into_iter()
            .map(Self::of_activation)
            .max()
            .unwrap_or(Self::Success)
    }
}

/// A profile found for an argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedProfile {
    /// ID of the profile.
    pub id: ItemId,
    /// Its name.
    pub name: String,
}

impl From<&Profile> for SelectedProfile {
    fn from(profile: &Profile) -> Self {
        Self {
            id: profile.id,
            name: profile.name.clone(),
        }
    }
}

/// Why an argument names no single profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectError {
    /// No profile has this name or ID.
    NotFound(String),
    /// Several profiles have this name; the IDs of all of them.
    Ambiguous(String, Vec<ItemId>),
    /// No group or profile has this name or ID.
    ItemNotFound(String),
    /// Several groups or profiles have this name; the IDs of all of them.
    ItemAmbiguous(String, Vec<ItemId>),
    /// No group has this name or ID.
    GroupNotFound(String),
    /// Several groups have this name; the IDs of all of them.
    GroupAmbiguous(String, Vec<ItemId>),
}

impl fmt::Display for SelectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (argument, what, ids) = match self {
            Self::NotFound(argument) => {
                return f.write_str(&tr!("command-line.no-profile", argument));
            }
            Self::ItemNotFound(argument) => {
                return f.write_str(&tr!("command-line.no-group-or-profile", argument));
            }
            Self::GroupNotFound(argument) => {
                return f.write_str(&tr!("command-line.no-group", argument));
            }
            Self::Ambiguous(argument, ids) => (argument, tr!("command-line.profiles"), ids),
            Self::ItemAmbiguous(argument, ids) => {
                (argument, tr!("command-line.groups-or-profiles"), ids)
            }
            Self::GroupAmbiguous(argument, ids) => (argument, tr!("command-line.groups"), ids),
        };
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        f.write_str(&tr!(
            "command-line.are-named-give-the-id",
            count = ids.len(),
            what,
            argument,
            ids = ids.join(", ")
        ))
    }
}

/// Finds the profile for every argument: an ID in any notation of a UUID,
/// or a name with case ignored. Groups play no part. All arguments are
/// looked up first; if one names no single profile, the errors of all of
/// them are returned and nothing should be activated.
pub fn select_profiles(
    document: &ProfileDocument,
    arguments: &[String],
) -> Result<Vec<SelectedProfile>, Vec<SelectError>> {
    let profiles = document.all_profiles();
    let mut selected = Vec::new();
    let mut errors = Vec::new();
    for argument in arguments {
        match select(&profiles, argument) {
            Ok(profile) => selected.push(SelectedProfile::from(profile)),
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(selected)
    } else {
        Err(errors)
    }
}

fn select<'a>(profiles: &[&'a Profile], argument: &str) -> Result<&'a Profile, SelectError> {
    let wanted = argument.trim();
    if let Ok(id) = wanted.parse::<ItemId>()
        && let Some(profile) = profiles.iter().find(|profile| profile.id == id)
    {
        return Ok(profile);
    }
    let wanted = wanted.to_lowercase();
    let named: Vec<&Profile> = profiles
        .iter()
        .copied()
        .filter(|profile| profile.name.trim().to_lowercase() == wanted)
        .collect();
    match named.as_slice() {
        [] => Err(SelectError::NotFound(argument.to_owned())),
        [profile] => Ok(profile),
        several => Err(SelectError::Ambiguous(
            argument.to_owned(),
            several.iter().map(|profile| profile.id).collect(),
        )),
    }
}

/// All groups of the document with their ID and name, depth first.
fn all_groups(document: &ProfileDocument) -> Vec<(ItemId, &str)> {
    fn collect<'a>(groups: &'a [ProfileGroup], out: &mut Vec<(ItemId, &'a str)>) {
        for group in groups {
            out.push((group.id, &group.name));
            collect(&group.groups, out);
        }
    }
    let mut out = Vec::new();
    collect(&document.groups, &mut out);
    out
}

/// The one of `items` the argument names: by ID in any notation of a UUID,
/// or by name with case ignored. `Err` holds the IDs of all items with the
/// name, none if there is no such item.
fn select_one(items: &[(ItemId, &str)], argument: &str) -> Result<ItemId, Vec<ItemId>> {
    let wanted = argument.trim();
    if let Ok(id) = wanted.parse::<ItemId>()
        && items.iter().any(|(item, _)| *item == id)
    {
        return Ok(id);
    }
    let wanted = wanted.to_lowercase();
    let named: Vec<ItemId> = items
        .iter()
        .filter(|(_, name)| name.trim().to_lowercase() == wanted)
        .map(|(id, _)| *id)
        .collect();
    match named.as_slice() {
        [id] => Ok(*id),
        _ => Err(named),
    }
}

/// Finds the group or profile for every argument, like [`select_profiles`]
/// with groups: for the items of an export.
pub fn select_items(
    document: &ProfileDocument,
    arguments: &[String],
) -> Result<Vec<ItemId>, Vec<SelectError>> {
    let mut items = all_groups(document);
    items.extend(
        document
            .all_profiles()
            .into_iter()
            .map(|profile| (profile.id, profile.name.as_str())),
    );
    let mut selected = Vec::new();
    let mut errors = Vec::new();
    for argument in arguments {
        match select_one(&items, argument) {
            Ok(id) => {
                if !selected.contains(&id) {
                    selected.push(id);
                }
            }
            Err(ids) if ids.is_empty() => errors.push(SelectError::ItemNotFound(argument.clone())),
            Err(ids) => errors.push(SelectError::ItemAmbiguous(argument.clone(), ids)),
        }
    }
    if errors.is_empty() {
        Ok(selected)
    } else {
        Err(errors)
    }
}

/// Finds the group an argument names by name or ID: the target of an
/// import.
pub fn select_group(document: &ProfileDocument, argument: &str) -> Result<ItemId, SelectError> {
    select_one(&all_groups(document), argument).map_err(|ids| {
        if ids.is_empty() {
            SelectError::GroupNotFound(argument.to_owned())
        } else {
            SelectError::GroupAmbiguous(argument.to_owned(), ids)
        }
    })
}

/// A profile in the list of `netmorph profiles`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileListing {
    /// Name of the profile.
    pub name: String,
    /// Names of its groups from the top, joined with " / "; empty outside
    /// any group.
    pub group: String,
    /// ID of the profile.
    pub id: ItemId,
}

/// All profiles with their group, in the order of
/// [`ProfileDocument::all_profiles`].
pub fn profile_listing(document: &ProfileDocument) -> Vec<ProfileListing> {
    fn collect(groups: &[ProfileGroup], path: &[&str], out: &mut Vec<ProfileListing>) {
        for group in groups {
            let mut inner = path.to_vec();
            inner.push(&group.name);
            collect(&group.groups, &inner, out);
            out.extend(group.profiles.iter().map(|profile| ProfileListing {
                name: profile.name.clone(),
                group: inner.join(" / "),
                id: profile.id,
            }));
        }
    }
    let mut out = Vec::new();
    collect(&document.groups, &[], &mut out);
    out.extend(document.profiles.iter().map(|profile| ProfileListing {
        name: profile.name.clone(),
        group: String::new(),
        id: profile.id,
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> ProfileDocument {
        let mut inner = ProfileGroup::new("Line 1");
        inner.profiles.push(Profile::new("Office"));
        let mut outer = ProfileGroup::new("Plant");
        outer.groups.push(inner);
        outer.profiles.push(Profile::new("Machine"));
        ProfileDocument {
            groups: vec![outer],
            profiles: vec![Profile::new("DHCP"), Profile::new("office")],
        }
    }

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn exit_codes_are_fixed() {
        let codes: Vec<u8> = [
            ExitStatus::Success,
            ExitStatus::Warning,
            ExitStatus::Failed,
            ExitStatus::Canceled,
            ExitStatus::ServiceUnavailable,
            ExitStatus::ProfileNotFound,
            ExitStatus::Usage,
        ]
        .into_iter()
        .map(ExitStatus::code)
        .collect();
        assert_eq!(codes, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn the_worst_activation_counts() {
        use StepStatus::{Canceled, Failed, Skipped, Succeeded, Warning};
        assert_eq!(ExitStatus::of_activations([]), ExitStatus::Success);
        assert_eq!(
            ExitStatus::of_activations([Succeeded, Skipped]),
            ExitStatus::Success
        );
        assert_eq!(
            ExitStatus::of_activations([Warning, Succeeded]),
            ExitStatus::Warning
        );
        assert_eq!(
            ExitStatus::of_activations([Failed, Warning]),
            ExitStatus::Failed
        );
        assert_eq!(
            ExitStatus::of_activations([Failed, Canceled, Warning]),
            ExitStatus::Canceled
        );
    }

    #[test]
    fn profiles_are_found_by_name_or_id_in_any_group() {
        let document = document();
        let dhcp = document.profiles[0].id;
        let machine = document.groups[0].profiles[0].id;
        let braced = format!("{{{}}}", machine.to_string().to_uppercase());
        let selected =
            select_profiles(&document, &arguments(&["dhcp", &braced, " DHCP "])).unwrap();
        assert_eq!(
            selected,
            [
                SelectedProfile {
                    id: dhcp,
                    name: "DHCP".to_owned()
                },
                SelectedProfile {
                    id: machine,
                    name: "Machine".to_owned()
                },
                SelectedProfile {
                    id: dhcp,
                    name: "DHCP".to_owned()
                },
            ]
        );
    }

    #[test]
    fn missing_and_ambiguous_names_are_all_reported() {
        let document = document();
        let errors =
            select_profiles(&document, &arguments(&["Lab", "DHCP", "OFFICE"])).expect_err("errors");
        let office = document.groups[0].groups[0].profiles[0].id;
        let other_office = document.profiles[1].id;
        assert_eq!(
            errors,
            [
                SelectError::NotFound("Lab".to_owned()),
                SelectError::Ambiguous("OFFICE".to_owned(), vec![office, other_office]),
            ]
        );
        assert_eq!(errors[0].to_string(), "no profile 'Lab'");
        assert_eq!(
            errors[1].to_string(),
            format!("2 profiles are named 'OFFICE', give the ID of one: {office}, {other_office}")
        );
        // An ID of no profile is looked up as a name.
        let unknown = ItemId::random().to_string();
        assert_eq!(
            select_profiles(&document, std::slice::from_ref(&unknown)),
            Err(vec![SelectError::NotFound(unknown)])
        );
    }

    #[test]
    fn groups_and_profiles_are_found_for_an_export() {
        let mut document = document();
        document.groups.push(ProfileGroup::new("DHCP"));
        let plant = document.groups[0].id;
        let machine = document.groups[0].profiles[0].id;
        let line = document.groups[0].groups[0].id;
        assert_eq!(
            select_items(
                &document,
                &arguments(&["plant", "Machine", &line.to_string(), "PLANT"])
            ),
            Ok(vec![plant, machine, line])
        );
        let errors = select_items(&document, &arguments(&["Lab", "dhcp"])).expect_err("errors");
        assert_eq!(errors[0].to_string(), "no group or profile 'Lab'");
        assert!(
            errors[1]
                .to_string()
                .starts_with("2 groups or profiles are named 'dhcp', give the ID of one: ")
        );
        assert_eq!(select_group(&document, " line 1 "), Ok(line));
        assert_eq!(
            select_group(&document, "Machine").unwrap_err().to_string(),
            "no group 'Machine'"
        );
        document.groups[0].groups.push(ProfileGroup::new("dhcp"));
        assert!(matches!(
            select_group(&document, "DHCP"),
            Err(SelectError::GroupAmbiguous(_, ids)) if ids.len() == 2
        ));
    }

    #[test]
    fn listing_names_the_group_path() {
        let listing = profile_listing(&document());
        let rows: Vec<(&str, &str)> = listing
            .iter()
            .map(|row| (row.name.as_str(), row.group.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Office", "Plant / Line 1"),
                ("Machine", "Plant"),
                ("DHCP", ""),
                ("office", ""),
            ]
        );
    }
}
