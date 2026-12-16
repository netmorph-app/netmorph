// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Choice of the adapter of a subprofile and how the current adapter list
//! matches it, for the adapter row of the editor.

use std::collections::BTreeSet;

use netmorph_core::adapter::{
    AdapterId, AdapterReference, AdapterStatus, ConnectionKind, FixedAdapter, MatchedBy,
    NetworkAdapter, Resolution,
};
use netmorph_i18n::tr;

/// The adapter reference "first connected adapter" that the choice offers:
/// LAN before WLAN.
pub fn first_connected() -> AdapterReference {
    AdapterReference::FirstConnected(vec![ConnectionKind::Lan, ConnectionKind::Wlan])
}

/// One entry of the adapter choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterOption {
    /// Text of the entry.
    pub label: String,
    /// What the subprofile stores when the entry is chosen.
    pub reference: Option<AdapterReference>,
}

/// The entries of the adapter choice and the one that stands for
/// `current`.
///
/// Entries: no adapter, the first connected adapter, then every adapter of
/// the list the user has not hidden. A reference that none of them stands
/// for, such as an adapter that is not present, gets an entry of its own at
/// the end, so that the choice always shows what the profile has.
pub fn adapter_options(
    adapters: &[NetworkAdapter],
    hidden: &BTreeSet<AdapterId>,
    current: Option<&AdapterReference>,
) -> (Vec<AdapterOption>, usize) {
    let mut options = vec![
        AdapterOption {
            label: tr!("adapter-choice.no-adapter").to_owned(),
            reference: None,
        },
        AdapterOption {
            label: capitalize(&first_connected().describe()),
            reference: Some(first_connected()),
        },
    ];
    options.extend(
        adapters
            .iter()
            .filter(|adapter| {
                !hidden.contains(&adapter.id)
                    || matches!(current, Some(AdapterReference::Fixed(fixed)) if fixed.id == adapter.id)
            })
            .map(|adapter| AdapterOption {
                label: adapter_label(adapter),
                reference: Some(AdapterReference::Fixed(FixedAdapter::from_adapter(adapter))),
            }),
    );
    let selected = options
        .iter()
        .position(|option| same_choice(option.reference.as_ref(), current));
    let selected = selected.unwrap_or_else(|| {
        let label = match current {
            Some(AdapterReference::Fixed(fixed)) => tr!("common.not-present", name = fixed.name),
            Some(reference) => capitalize(&reference.describe()),
            None => String::new(),
        };
        options.push(AdapterOption {
            label,
            reference: current.cloned(),
        });
        options.len() - 1
    });
    (options, selected)
}

/// Whether two references stand for the same entry of the choice. A fixed
/// adapter counts by its ID, so that a renamed adapter is still the same.
pub fn same_choice(a: Option<&AdapterReference>, b: Option<&AdapterReference>) -> bool {
    match (a, b) {
        (Some(AdapterReference::Fixed(a)), Some(AdapterReference::Fixed(b))) => a.id == b.id,
        (a, b) => a == b,
    }
}

fn adapter_label(adapter: &NetworkAdapter) -> String {
    if adapter.description.is_empty() {
        adapter.name.clone()
    } else {
        format!("{} ({})", adapter.name, adapter.description)
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// How prominent the text next to the adapter choice is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    /// Neutral information.
    Info,
    /// The adapter was found in another way than by its ID, or not at all.
    Warning,
}

/// How the current adapter list matches the adapter of a subprofile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterMatch {
    /// Text next to the choice, e.g. `matched by ID` or `not found`.
    pub text: String,
    /// How prominent it is.
    pub kind: MatchKind,
    /// Whether the found adapter is connected, `None` if none was found.
    pub connected: Option<bool>,
}

/// How `reference` matches the adapter list. `None` while the list has not
/// been read yet or without adapter.
pub fn adapter_match(
    reference: Option<&AdapterReference>,
    adapters: &[NetworkAdapter],
    loaded: bool,
) -> Option<AdapterMatch> {
    let reference = reference?;
    if !loaded {
        return None;
    }
    let found = |text: String, kind, adapter: &NetworkAdapter| AdapterMatch {
        text,
        kind,
        connected: Some(adapter.status == AdapterStatus::Connected),
    };
    let not_found = |text: &str| AdapterMatch {
        text: text.to_owned(),
        kind: MatchKind::Warning,
        connected: None,
    };
    Some(match reference.resolve(adapters) {
        Resolution::Found { adapter, by } => match by {
            MatchedBy::Id => found(
                tr!(
                    "adapter-choice.matched-by-id",
                    status = status_text(adapter.status)
                ),
                MatchKind::Info,
                adapter,
            ),
            MatchedBy::MacAddress => found(
                tr!("adapter-choice.found-by-mac-address", name = adapter.name),
                MatchKind::Warning,
                adapter,
            ),
            MatchedBy::Name => found(
                tr!(
                    "adapter-choice.found-by-name",
                    description = adapter.description
                ),
                MatchKind::Warning,
                adapter,
            ),
            MatchedBy::FirstConnected(_) => found(
                tr!("adapter-choice.now", name = adapter.name),
                MatchKind::Info,
                adapter,
            ),
        },
        Resolution::Ambiguous => not_found(tr!("adapter-choice.several-adapters-match")),
        Resolution::NotFound => match reference {
            AdapterReference::FirstConnected(_) => {
                not_found(tr!("adapter-choice.no-adapter-connected"))
            }
            AdapterReference::Fixed(_) => not_found(tr!("common.not-found")),
        },
    })
}

fn status_text(status: AdapterStatus) -> String {
    status.to_string().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::AdapterKind;

    fn adapter(id: &str, name: &str, status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: id.parse().unwrap(),
            name: name.to_owned(),
            description: format!("{name} driver"),
            kind: AdapterKind::Lan,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    const ID_1: &str = "1a2b3c4d-0000-4000-8000-000000000079";
    const ID_2: &str = "1a2b3c4d-0000-4000-8000-000000000080";

    fn list() -> Vec<NetworkAdapter> {
        vec![
            adapter(ID_1, "Ethernet", AdapterStatus::Connected),
            adapter(ID_2, "Ethernet 2", AdapterStatus::Disconnected),
        ]
    }

    #[test]
    fn options_list_none_first_connected_and_adapters() {
        let (options, selected) = adapter_options(&list(), &BTreeSet::new(), None);
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "No adapter",
                "First connected LAN or WLAN adapter",
                "Ethernet (Ethernet driver)",
                "Ethernet 2 (Ethernet 2 driver)",
            ]
        );
        assert_eq!(selected, 0);
        let (_, selected) = adapter_options(&list(), &BTreeSet::new(), Some(&first_connected()));
        assert_eq!(selected, 1);
    }

    #[test]
    fn hidden_adapters_are_left_out_unless_chosen() {
        let adapters = list();
        let hidden = BTreeSet::from([adapters[1].id]);
        let (options, _) = adapter_options(&adapters, &hidden, None);
        assert_eq!(options.len(), 3);
        let chosen = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapters[1]));
        let (options, selected) = adapter_options(&adapters, &hidden, Some(&chosen));
        assert_eq!(options.len(), 4);
        assert_eq!(selected, 3);
    }

    #[test]
    fn renamed_adapter_is_still_selected_and_a_missing_one_is_added() {
        let adapters = list();
        let mut fixed = FixedAdapter::from_adapter(&adapters[0]);
        fixed.name = "Old name".to_owned();
        let reference = AdapterReference::Fixed(fixed.clone());
        let (_, selected) = adapter_options(&adapters, &BTreeSet::new(), Some(&reference));
        assert_eq!(selected, 2);

        fixed.id = "1a2b3c4d-0000-4000-8000-000000000099".parse().unwrap();
        let missing = AdapterReference::Fixed(fixed);
        let (options, selected) = adapter_options(&adapters, &BTreeSet::new(), Some(&missing));
        assert_eq!(selected, options.len() - 1);
        assert_eq!(options[selected].label, "Old name (not present)");
        assert_eq!(options[selected].reference.as_ref(), Some(&missing));
    }

    #[test]
    fn other_first_connected_lists_get_their_own_entry() {
        let wlan_only = AdapterReference::FirstConnected(vec![ConnectionKind::Wlan]);
        let (options, selected) = adapter_options(&list(), &BTreeSet::new(), Some(&wlan_only));
        assert_eq!(options[selected].label, "First connected WLAN adapter");
    }

    #[test]
    fn match_tells_how_the_adapter_was_found() {
        let adapters = list();
        let reference = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapters[1]));
        let matched = adapter_match(Some(&reference), &adapters, true).unwrap();
        assert_eq!(matched.text, "matched by ID, disconnected");
        assert_eq!(matched.kind, MatchKind::Info);
        assert_eq!(matched.connected, Some(false));

        let matched = adapter_match(Some(&first_connected()), &adapters, true).unwrap();
        assert_eq!(matched.text, "now Ethernet");
        assert_eq!(matched.connected, Some(true));

        let matched = adapter_match(Some(&reference), &[], true).unwrap();
        assert_eq!(matched.text, "not found");
        assert_eq!(matched.kind, MatchKind::Warning);
        assert_eq!(adapter_match(Some(&reference), &adapters, false), None);
        assert_eq!(adapter_match(None, &adapters, true), None);
    }

    #[test]
    fn fixed_adapters_are_the_same_choice_by_id() {
        let adapters = list();
        let a = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapters[0]));
        let mut renamed = FixedAdapter::from_adapter(&adapters[0]);
        renamed.name = "Other".to_owned();
        assert!(same_choice(
            Some(&a),
            Some(&AdapterReference::Fixed(renamed))
        ));
        assert!(!same_choice(Some(&a), None));
        assert!(same_choice(None, None));
    }
}
