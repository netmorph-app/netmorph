// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Dialog of an import whose groups or profiles have names that are taken:
//! one row per conflict with what to do about it.

use std::collections::HashMap;

use netmorph_core::exchange::{self, Conflict, Decision};
use netmorph_core::profile::{ItemId, ItemKind, ProfileDocument};

/// A conflict as a row of the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRow {
    /// Position of the row, for [`ImportDialog::set_decision`].
    pub index: usize,
    /// How deep the row is indented: conflicts inside a group stand below
    /// the row of the group.
    pub depth: usize,
    /// Whether the item is a group.
    pub is_group: bool,
    /// Name of the imported item.
    pub name: String,
    /// Where the item with the same name is, e.g. `in "Plant A / Hall 1"`.
    pub place: String,
    /// What the import does with it.
    pub decision: Decision,
    /// Whether the item that is there is provided centrally, so that it can
    /// be neither replaced nor merged.
    pub central: bool,
    /// Whether the decision counts. It does not inside a group that is
    /// kept twice or skipped.
    pub counts: bool,
}

/// The choices of a row in their order, with the text of their button.
pub fn decision_labels(is_group: bool) -> [(Decision, &'static str); 3] {
    [
        (
            Decision::Replace,
            if is_group { "Merge" } else { "Replace" },
        ),
        (Decision::KeepBoth, "Keep both"),
        (Decision::Skip, "Skip"),
    ]
}

/// State of the dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportDialog {
    file: String,
    content: ProfileDocument,
    group: Option<ItemId>,
    conflicts: Vec<Conflict>,
    /// Per conflict whether the item that is there is provided centrally.
    central: Vec<bool>,
    choices: Vec<Decision>,
}

impl ImportDialog {
    /// A dialog for the content of the file with this name, to be imported
    /// into `group`. Nothing is lost with the first choices: groups are
    /// merged, profiles kept twice. What `is_central` names by its ID
    /// cannot be changed and is kept twice.
    pub fn new(
        file: impl Into<String>,
        content: ProfileDocument,
        group: Option<ItemId>,
        conflicts: Vec<Conflict>,
        is_central: impl Fn(ItemId) -> bool,
    ) -> Self {
        let central: Vec<bool> = conflicts
            .iter()
            .map(|conflict| is_central(conflict.existing))
            .collect();
        let choices = conflicts
            .iter()
            .zip(&central)
            .map(|(conflict, central)| match conflict.kind {
                ItemKind::Group if !central => Decision::Replace,
                _ => Decision::KeepBoth,
            })
            .collect();
        Self {
            file: file.into(),
            content,
            group,
            conflicts,
            central,
            choices,
        }
    }

    /// Name of the file.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The content to import, with new IDs.
    pub fn content(&self) -> &ProfileDocument {
        &self.content
    }

    /// The group to import into.
    pub fn group(&self) -> Option<ItemId> {
        self.group
    }

    /// Text above the rows.
    pub fn text(&self) -> String {
        let count = self.conflicts.len();
        format!(
            "\"{}\" holds {} with {} that {} taken. Choose what to do with {}.",
            self.file,
            if count == 1 { "an item" } else { "items" },
            if count == 1 { "a name" } else { "names" },
            if count == 1 { "is" } else { "are" },
            if count == 1 { "it" } else { "each" },
        )
    }

    /// The rows in the order of the import.
    pub fn rows(&self) -> Vec<ConflictRow> {
        let decisions = self.decisions();
        self.conflicts
            .iter()
            .zip(&self.choices)
            .zip(&self.central)
            .enumerate()
            .map(|(index, ((conflict, decision), central))| ConflictRow {
                index,
                depth: self.depth(conflict),
                is_group: conflict.kind == ItemKind::Group,
                name: conflict.name.clone(),
                place: if conflict.place.is_empty() {
                    "on the top level".to_owned()
                } else {
                    format!("in \"{}\"", conflict.place.join(" / "))
                },
                decision: *decision,
                central: *central,
                counts: decisions.contains_key(&conflict.id),
            })
            .collect()
    }

    fn depth(&self, conflict: &Conflict) -> usize {
        let mut depth = 0;
        let mut inside = conflict.inside;
        while let Some(group) = inside {
            depth += 1;
            inside = self
                .conflicts
                .iter()
                .find(|conflict| conflict.id == group)
                .and_then(|conflict| conflict.inside);
        }
        depth
    }

    /// Chooses what to do with the conflict of a row. Replacing a central
    /// item is not possible.
    pub fn set_decision(&mut self, index: usize, decision: Decision) {
        let central = self.central.get(index).copied().unwrap_or_default();
        if let Some(choice) = self.choices.get_mut(index)
            && !(central && decision == Decision::Replace)
        {
            *choice = decision;
        }
    }

    /// Chooses the same for every conflict where it is possible.
    pub fn set_all(&mut self, decision: Decision) {
        for index in 0..self.choices.len() {
            self.set_decision(index, decision);
        }
    }

    /// The choice all rows share, if they do.
    pub fn common_decision(&self) -> Option<Decision> {
        let first = *self.choices.first()?;
        self.choices
            .iter()
            .all(|choice| *choice == first)
            .then_some(first)
    }

    /// The decisions that count, by the ID of the imported item.
    pub fn decisions(&self) -> HashMap<ItemId, Decision> {
        let chosen: HashMap<ItemId, Decision> = self
            .conflicts
            .iter()
            .map(|conflict| conflict.id)
            .zip(self.choices.iter().copied())
            .collect();
        exchange::decide(&self.conflicts, |conflict| {
            chosen.get(&conflict.id).copied()
        })
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::profile::{Profile, ProfileGroup};

    fn document() -> ProfileDocument {
        let mut hall = ProfileGroup::new("Hall 1");
        hall.profiles.push(Profile::new("M1"));
        let mut plant = ProfileGroup::new("Plant A");
        plant.groups.push(hall);
        ProfileDocument {
            groups: vec![plant],
            profiles: vec![Profile::new("Office")],
        }
    }

    fn dialog() -> ImportDialog {
        let document = document();
        let mut content = document.clone();
        exchange::renew_ids(&mut content);
        let conflicts = exchange::conflicts(&document, None, &content).unwrap();
        ImportDialog::new("plant.json", content, None, conflicts, |_| false)
    }

    #[test]
    fn central_items_are_neither_merged_nor_replaced() {
        let document = document();
        let mut content = document.clone();
        exchange::renew_ids(&mut content);
        let conflicts = exchange::conflicts(&document, None, &content).unwrap();
        let central = document.groups[0].id;
        let mut dialog =
            ImportDialog::new("plant.json", content, None, conflicts, |id| id == central);
        let first = |dialog: &ImportDialog| dialog.rows()[0].clone();
        assert!(first(&dialog).central);
        assert_eq!(first(&dialog).decision, Decision::KeepBoth);
        // What is inside is not merged either.
        assert!(!dialog.rows()[1].counts);

        dialog.set_all(Decision::Replace);
        assert_eq!(first(&dialog).decision, Decision::KeepBoth);
        assert_eq!(dialog.rows()[3].decision, Decision::Replace);
        dialog.set_decision(0, Decision::Skip);
        assert_eq!(first(&dialog).decision, Decision::Skip);
    }

    #[test]
    fn rows_follow_the_import_and_lose_nothing_at_first() {
        let dialog = dialog();
        let all = dialog.rows();
        let rows: Vec<(usize, &str, &str, Decision, bool)> = all
            .iter()
            .map(|row| {
                (
                    row.depth,
                    row.name.as_str(),
                    row.place.as_str(),
                    row.decision,
                    row.counts,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (0, "Plant A", "on the top level", Decision::Replace, true),
                (1, "Hall 1", "in \"Plant A\"", Decision::Replace, true),
                (2, "M1", "in \"Plant A / Hall 1\"", Decision::KeepBoth, true),
                (0, "Office", "on the top level", Decision::KeepBoth, true),
            ]
        );
        assert_eq!(dialog.decisions().len(), 4);
        assert_eq!(dialog.common_decision(), None);
        assert_eq!(
            dialog.text(),
            "\"plant.json\" holds items with names that are taken. Choose what to do with each."
        );
        assert_eq!(decision_labels(true)[0].1, "Merge");
        assert_eq!(decision_labels(false)[0].1, "Replace");
    }

    #[test]
    fn decisions_inside_a_group_count_only_if_it_is_merged() {
        let mut dialog = dialog();
        dialog.set_decision(0, Decision::Skip);
        let counts: Vec<bool> = dialog.rows().iter().map(|row| row.counts).collect();
        assert_eq!(counts, [true, false, false, true]);
        assert_eq!(dialog.decisions().len(), 2);
        dialog.set_all(Decision::Replace);
        assert_eq!(dialog.common_decision(), Some(Decision::Replace));
        assert_eq!(dialog.decisions().len(), 4);
        dialog.set_decision(9, Decision::Skip);
        assert_eq!(dialog.common_decision(), Some(Decision::Replace));
    }
}
