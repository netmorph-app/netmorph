// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! State of the list of network adapters: current adapters, hidden adapters
//! and whether hidden ones are shown, the selected adapter and the details
//! of all of them.

use netmorph_core::adapter::{AdapterId, NetworkAdapter};
use netmorph_core::adapter_details::{self, AdapterDetails, DetailSection};
use netmorph_core::preferences::UserPreferences;
use netmorph_i18n::tr;

/// A line of the adapter list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterRow<'a> {
    /// The adapter.
    pub adapter: &'a NetworkAdapter,
    /// Whether the user hid it; shown dimmed.
    pub hidden: bool,
    /// Whether its details are shown.
    pub selected: bool,
}

impl AdapterRow<'_> {
    /// MAC address as shown, `-` without one.
    pub fn mac_address(&self) -> String {
        self.adapter
            .mac_address
            .map_or_else(|| "-".to_owned(), |address| address.to_string())
    }

    /// Text of the button that hides or shows the adapter.
    pub fn toggle_label(&self) -> &'static str {
        if self.hidden {
            tr!("common.show")
        } else {
            tr!("adapter-list.hide")
        }
    }
}

/// The details of the selected adapter, beside the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailsPanel {
    /// Name of the adapter.
    pub name: String,
    /// Its details; empty until they are read.
    pub sections: Vec<DetailSection>,
    /// A sentence instead of or above the sections: reading or an error.
    pub message: Option<String>,
    /// Whether the message is an error.
    pub failed: bool,
}

/// State behind the adapter list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdapterList {
    adapters: Vec<NetworkAdapter>,
    loaded: bool,
    error: Option<String>,
    preferences: UserPreferences,
    show_hidden: bool,
    selected: Option<AdapterId>,
    details: Vec<AdapterDetails>,
    details_loaded: bool,
    details_error: Option<String>,
    utc_offset_minutes: i32,
}

impl AdapterList {
    /// An empty list, waiting for the first reading, with the saved
    /// preferences of the user.
    pub fn new(preferences: UserPreferences) -> Self {
        Self {
            preferences,
            ..Self::default()
        }
    }

    /// Shows times shifted from UTC by `minutes`, as local time.
    #[must_use]
    pub fn with_utc_offset(mut self, minutes: i32) -> Self {
        self.utc_offset_minutes = minutes;
        self
    }

    /// Takes the result of reading the adapters. After an error the
    /// previous list stays.
    pub fn set_adapters(&mut self, result: Result<Vec<NetworkAdapter>, String>) {
        match result {
            Ok(adapters) => {
                self.adapters = adapters;
                self.loaded = true;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// All adapters of the last reading, hidden ones included.
    pub fn adapters(&self) -> &[NetworkAdapter] {
        &self.adapters
    }

    /// Whether the adapters have been read once.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The adapters the user has hidden.
    pub fn hidden(&self) -> &std::collections::BTreeSet<AdapterId> {
        &self.preferences.hidden_adapters
    }

    /// The lines to show, in the order of the list.
    pub fn rows(&self) -> Vec<AdapterRow<'_>> {
        self.adapters
            .iter()
            .map(|adapter| AdapterRow {
                adapter,
                hidden: self.preferences.hidden_adapters.contains(&adapter.id),
                selected: self.selected == Some(adapter.id),
            })
            .filter(|row| self.show_hidden || !row.hidden)
            .collect()
    }

    /// Selects an adapter to show its details; selecting it again closes
    /// them.
    pub fn select(&mut self, id: AdapterId) {
        self.selected = (self.selected != Some(id)).then_some(id);
    }

    /// Closes the details.
    pub fn close_details(&mut self) {
        self.selected = None;
    }

    /// The selected adapter, if the list shows it.
    pub fn selected(&self) -> Option<&NetworkAdapter> {
        self.rows()
            .into_iter()
            .find(|row| row.selected)
            .map(|row| row.adapter)
    }

    /// Takes the result of reading the details of all adapters. After an
    /// error the previous details stay.
    pub fn set_details(&mut self, result: Result<Vec<AdapterDetails>, String>) {
        match result {
            Ok(details) => {
                self.details = details;
                self.details_loaded = true;
                self.details_error = None;
            }
            Err(error) => self.details_error = Some(error),
        }
    }

    /// What to show beside the list: the details of the selected adapter.
    /// `None` without a selected adapter in the list.
    pub fn details_panel(&self) -> Option<DetailsPanel> {
        let adapter = self.selected()?;
        let details = self
            .details
            .iter()
            .find(|details| details.adapter.id == adapter.id);
        let (message, failed) = match (&self.details_error, details) {
            (Some(error), _) => (
                Some(tr!("adapter-list.the-details-cannot-be-read", error)),
                true,
            ),
            (None, None) if self.details_loaded => (
                Some(tr!("adapter-list.the-system-reports-no-details").to_owned()),
                false,
            ),
            (None, None) => (
                Some(tr!("adapter-list.reading-the-details").to_owned()),
                false,
            ),
            (None, Some(_)) => (None, false),
        };
        Some(DetailsPanel {
            name: adapter.name.clone(),
            sections: details
                .map(|details| details.sections(self.utc_offset_minutes))
                .unwrap_or_default(),
            message,
            failed,
        })
    }

    /// The details as text for the clipboard: those of the selected
    /// adapter, without one those of all adapters the list shows. `None`
    /// until the details are read.
    pub fn copy_text(&self) -> Option<String> {
        let details = self.copied();
        (!details.is_empty()).then(|| adapter_details::text(details, self.utc_offset_minutes))
    }

    /// Whether there is something to copy.
    pub fn can_copy(&self) -> bool {
        !self.copied().is_empty()
    }

    /// The details [`Self::copy_text`] writes.
    fn copied(&self) -> Vec<&AdapterDetails> {
        let rows = self.rows();
        let chosen = rows.iter().any(|row| row.selected);
        rows.iter()
            .filter(|row| row.selected || !chosen)
            .filter_map(|row| {
                self.details
                    .iter()
                    .find(|details| details.adapter.id == row.adapter.id)
            })
            .collect()
    }

    /// What "Copy" would copy, for its tooltip.
    pub fn copy_tooltip(&self) -> &'static str {
        if self.selected().is_some() {
            tr!("adapter-list.copy-the-details-of-the")
        } else {
            tr!("adapter-list.copy-the-details-of-the-adapters")
        }
    }

    /// Whether hidden adapters are shown.
    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    /// Shows or leaves out hidden adapters.
    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
    }

    /// Text of the switch for hidden adapters, with their number.
    pub fn show_hidden_label(&self) -> String {
        let hidden = self
            .adapters
            .iter()
            .filter(|adapter| self.preferences.hidden_adapters.contains(&adapter.id))
            .count();
        tr!("adapter-list.show-hidden-adapters", hidden)
    }

    /// Hides or shows an adapter. Returns the preferences to save, or `None`
    /// if nothing changed.
    pub fn set_hidden(&mut self, id: AdapterId, hidden: bool) -> Option<&UserPreferences> {
        self.preferences
            .set_adapter_hidden(id, hidden)
            .then_some(&self.preferences)
    }

    /// Reports that saving the preferences failed.
    pub fn set_save_error(&mut self, error: String) {
        self.error = Some(tr!("adapter-list.the-hidden-adapters-were-not", error));
    }

    /// Message instead of or below the list: reading, error or empty list.
    pub fn message(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(error.clone());
        }
        if !self.loaded {
            return Some(tr!("adapter-list.reading-the-network-adapters").to_owned());
        }
        if self.adapters.is_empty() {
            return Some(tr!("adapter-list.no-network-adapters-found").to_owned());
        }
        if self.rows().is_empty() {
            return Some(tr!("adapter-list.all-network-adapters-are-hidden").to_owned());
        }
        None
    }

    /// Whether the message is an error.
    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::{AdapterKind, AdapterStatus, MacAddress};

    fn adapter(id: &str, name: &str) -> NetworkAdapter {
        NetworkAdapter {
            id: id.parse().unwrap(),
            name: name.to_owned(),
            description: String::new(),
            kind: AdapterKind::Lan,
            status: AdapterStatus::Connected,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn sample() -> Vec<NetworkAdapter> {
        vec![
            adapter("2b3c4d5e-0000-4000-8000-000000000001", "Ethernet"),
            adapter("3c4d5e6f-0000-4000-8000-000000000001", "VMnet1"),
        ]
    }

    fn names(list: &AdapterList) -> Vec<String> {
        list.rows()
            .iter()
            .map(|row| {
                let mut name = row.adapter.name.clone();
                if row.hidden {
                    name.push('*');
                }
                name
            })
            .collect()
    }

    #[test]
    fn list_waits_for_the_first_reading() {
        let mut list = AdapterList::default();
        assert!(list.message().unwrap().starts_with("Reading"));
        list.set_adapters(Ok(Vec::new()));
        assert_eq!(
            list.message().as_deref(),
            Some("No network adapters found.")
        );
        list.set_adapters(Ok(sample()));
        assert_eq!(list.message(), None);
        assert_eq!(names(&list), ["Ethernet", "VMnet1"]);
    }

    #[test]
    fn hidden_adapters_appear_only_when_shown() {
        let mut list = AdapterList::new(UserPreferences::default());
        list.set_adapters(Ok(sample()));
        let id = sample()[1].id;
        let saved = list.set_hidden(id, true).cloned().unwrap();
        assert!(saved.hidden_adapters.contains(&id));
        assert_eq!(list.set_hidden(id, true), None);
        assert_eq!(names(&list), ["Ethernet"]);
        assert_eq!(list.show_hidden_label(), "Show hidden adapters (1)");

        list.set_show_hidden(true);
        assert_eq!(names(&list), ["Ethernet", "VMnet1*"]);
        assert_eq!(list.rows()[1].toggle_label(), "Show");
        assert!(list.set_hidden(id, false).is_some());
        assert_eq!(names(&list), ["Ethernet", "VMnet1"]);
    }

    #[test]
    fn saved_preferences_hide_adapters_from_the_start() {
        let mut preferences = UserPreferences::default();
        for adapter in sample() {
            preferences.set_adapter_hidden(adapter.id, true);
        }
        let mut list = AdapterList::new(preferences);
        list.set_adapters(Ok(sample()));
        assert!(list.rows().is_empty());
        assert_eq!(
            list.message().as_deref(),
            Some("All network adapters are hidden.")
        );
    }

    #[test]
    fn failed_reading_keeps_the_previous_list() {
        let mut list = AdapterList::default();
        list.set_adapters(Ok(sample()));
        list.set_adapters(Err("WMI failed".to_owned()));
        assert_eq!(names(&list), ["Ethernet", "VMnet1"]);
        assert!(list.has_error());
        assert_eq!(list.message().as_deref(), Some("WMI failed"));
        list.set_adapters(Ok(sample()));
        assert!(!list.has_error());
        list.set_save_error("access denied".to_owned());
        assert!(list.message().unwrap().contains("access denied"));
    }

    fn details(adapters: &[NetworkAdapter]) -> Vec<AdapterDetails> {
        adapters.iter().cloned().map(AdapterDetails::new).collect()
    }

    #[test]
    fn selecting_an_adapter_shows_its_details() {
        let mut list = AdapterList::default();
        list.set_adapters(Ok(sample()));
        assert_eq!(list.details_panel(), None);
        let id = sample()[1].id;
        list.select(id);
        assert_eq!(names(&list), ["Ethernet", "VMnet1"]);
        assert!(list.rows()[1].selected);

        let panel = list.details_panel().unwrap();
        assert_eq!(panel.name, "VMnet1");
        assert!(panel.sections.is_empty());
        assert_eq!(panel.message.as_deref(), Some("Reading the details…"));
        assert!(!panel.failed);

        list.set_details(Ok(details(&sample())));
        let panel = list.details_panel().unwrap();
        assert_eq!(panel.message, None);
        assert_eq!(panel.sections[0].title, "Adapter");

        // After a failed reading the previous details stay below the error.
        list.set_details(Err("WMI failed".to_owned()));
        let panel = list.details_panel().unwrap();
        assert!(panel.failed);
        assert!(panel.message.unwrap().contains("WMI failed"));
        assert!(!panel.sections.is_empty());

        list.select(id);
        assert_eq!(list.details_panel(), None);
        list.select(id);
        list.close_details();
        assert_eq!(list.selected(), None);
    }

    #[test]
    fn an_adapter_without_details_says_so() {
        let mut list = AdapterList::default();
        list.set_adapters(Ok(sample()));
        list.select(sample()[0].id);
        list.set_details(Ok(details(&sample()[1..])));
        let panel = list.details_panel().unwrap();
        assert_eq!(
            panel.message.as_deref(),
            Some("The system reports no details for this adapter.")
        );
        assert!(!panel.failed);
    }

    #[test]
    fn a_selected_adapter_that_is_not_shown_has_no_details() {
        let mut list = AdapterList::new(UserPreferences::default());
        list.set_adapters(Ok(sample()));
        list.set_details(Ok(details(&sample())));
        let id = sample()[1].id;
        list.select(id);
        list.set_hidden(id, true);
        assert_eq!(list.details_panel(), None);
        assert_eq!(list.selected(), None);
        list.set_show_hidden(true);
        assert_eq!(list.details_panel().unwrap().name, "VMnet1");
        // The adapter was removed.
        list.set_adapters(Ok(sample()[..1].to_vec()));
        assert_eq!(list.details_panel(), None);
    }

    #[test]
    fn copy_takes_the_selected_adapter_or_all_shown() {
        let mut list = AdapterList::new(UserPreferences::default());
        list.set_adapters(Ok(sample()));
        assert_eq!(list.copy_text(), None);
        assert!(!list.can_copy());
        list.set_details(Ok(details(&sample())));
        assert!(list.can_copy());

        let all = list.copy_text().unwrap();
        assert!(all.starts_with("Ethernet\n  Adapter\n"), "{all}");
        assert!(all.contains("\n\nVMnet1\n"), "{all}");
        assert!(list.copy_tooltip().contains("adapters shown"));

        // Hidden adapters are copied only while they are shown.
        let hidden = sample()[0].id;
        list.set_hidden(hidden, true);
        let shown = list.copy_text().unwrap();
        assert!(shown.starts_with("VMnet1\n"), "{shown}");
        assert!(!shown.contains("Ethernet"), "{shown}");

        list.set_show_hidden(true);
        list.select(hidden);
        let selected = list.copy_text().unwrap();
        assert!(selected.starts_with("Ethernet\n"), "{selected}");
        assert!(!selected.contains("VMnet1"), "{selected}");
        assert!(list.copy_tooltip().contains("selected adapter"));
    }

    #[test]
    fn row_shows_mac_address_or_dash() {
        let mut with_mac = adapter("2b3c4d5e-0000-4000-8000-000000000001", "Ethernet");
        with_mac.mac_address = Some(MacAddress::new([0, 0x11, 0x22, 0x33, 0x44, 0x55]));
        let row = AdapterRow {
            adapter: &with_mac,
            hidden: false,
            selected: false,
        };
        assert_eq!(row.mac_address(), "00-11-22-33-44-55");
        assert_eq!(row.toggle_label(), "Hide");
        with_mac.mac_address = None;
        let row = AdapterRow {
            adapter: &with_mac,
            hidden: true,
            selected: false,
        };
        assert_eq!(row.mac_address(), "-");
    }
}
