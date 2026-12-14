// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The log area below the editor: the steps of the last activations from
//! the log of the service, and the last activation for the status line and
//! the mark in the profile column.

use netmorph_core::profile::ItemId;
use netmorph_protocol::message::{LogEntry, LogLevel, LogQuery};
use serde_json::Value;

/// Category of the log entries of activations in the service.
const ACTIVATION: &str = "activation";

/// Most entries asked from the service. Only those of activations are
/// shown, so the area holds somewhat fewer.
const QUERY_LIMIT: u32 = 500;

/// The query for the log area: entries from level info on.
pub fn log_query() -> LogQuery {
    LogQuery {
        min_level: Some(LogLevel::Info),
        limit: Some(QUERY_LIMIT),
        ..LogQuery::default()
    }
}

/// One line of the log area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRow {
    /// Local time, `yyyy-MM-dd HH:mm:ss`.
    pub time: String,
    /// Importance.
    pub level: LogLevel,
    /// Text, with the reason of a step if it has one.
    pub text: String,
}

/// The last activation the log knows of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastActivation {
    /// ID of the profile, if the log names it.
    pub profile_id: Option<ItemId>,
    /// Name of the profile.
    pub profile: String,
    /// Local time of the start, `yyyy-MM-dd HH:mm:ss`.
    pub time: String,
    /// Overall status, e.g. `succeeded`; `None` while it runs or if its end
    /// is not in the log.
    pub status: Option<String>,
}

impl LastActivation {
    /// Whether the activation ended without failure, so that its profile
    /// counts as active.
    pub fn is_active(&self) -> bool {
        matches!(self.status.as_deref(), Some("succeeded" | "warning"))
    }
}

/// Entries of the log area and whether it is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogView {
    entries: Vec<LogEntry>,
    error: Option<String>,
    open: bool,
    utc_offset_minutes: i32,
}

impl LogView {
    /// An empty, closed log area showing times shifted from UTC by
    /// `utc_offset_minutes`.
    pub fn new(utc_offset_minutes: i32) -> Self {
        Self {
            utc_offset_minutes,
            ..Self::default()
        }
    }

    /// Takes the answer of the service. After an error the previous entries
    /// stay.
    pub fn set_entries(&mut self, result: Result<Vec<LogEntry>, String>) {
        match result {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Shift of the shown times from UTC in minutes.
    pub fn utc_offset_minutes(&self) -> i32 {
        self.utc_offset_minutes
    }

    /// Why the log could not be read.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the area is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens or closes the area.
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    fn time(&self, text: &str) -> String {
        netmorph_core::log::display_time(text, self.utc_offset_minutes)
            .unwrap_or_else(|| text.to_owned())
    }

    /// Lines of the activations, oldest first.
    pub fn rows(&self) -> Vec<LogRow> {
        self.entries
            .iter()
            .filter(|entry| entry.category == ACTIVATION)
            .map(|entry| {
                let text = match entry.fields.get("reason").and_then(Value::as_str) {
                    Some(reason) => format!("{}: {reason}", entry.message),
                    None => entry.message.clone(),
                };
                LogRow {
                    time: self.time(&entry.time),
                    level: entry.level,
                    text,
                }
            })
            .collect()
    }

    /// The newest activation in the log.
    pub fn last_activation(&self) -> Option<LastActivation> {
        let start = self.entries.iter().rev().find(|entry| {
            entry.category == ACTIVATION
                && entry.activation_id.is_some()
                && entry.fields.contains_key("profile")
        })?;
        let field = |entry: &LogEntry, key: &str| {
            entry
                .fields
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        // The end has the overall status and no subprofile, unlike a step.
        let status = self
            .entries
            .iter()
            .rev()
            .find(|entry| {
                entry.activation_id == start.activation_id
                    && entry.fields.contains_key("status")
                    && !entry.fields.contains_key("subprofile")
            })
            .and_then(|entry| field(entry, "status"));
        Some(LastActivation {
            profile_id: field(start, "profileId").and_then(|id| id.parse().ok()),
            profile: field(start, "profile").unwrap_or_default(),
            time: self.time(&start.time),
            status,
        })
    }

    /// The profile of the last activation, if it ended without failure.
    pub fn active_profile(&self) -> Option<ItemId> {
        self.last_activation()
            .filter(LastActivation::is_active)
            .and_then(|last| last.profile_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    fn entry(time: &str, message: &str, activation: &str, fields: &[(&str, &str)]) -> LogEntry {
        let mut map = Map::new();
        for (key, value) in fields {
            map.insert((*key).to_owned(), (*value).into());
        }
        LogEntry {
            time: time.to_owned(),
            level: LogLevel::Info,
            category: ACTIVATION.to_owned(),
            message: message.to_owned(),
            activation_id: Some(activation.to_owned()),
            fields: map,
        }
    }

    const PROFILE: &str = "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e02";

    fn activation(id: &str, status: Option<&str>) -> Vec<LogEntry> {
        let mut entries = vec![
            entry(
                "2026-12-05T11:37:00.000Z",
                "Activation of profile 'Office' started",
                id,
                &[("profile", "Office"), ("profileId", PROFILE)],
            ),
            entry(
                "2026-12-05T11:37:01.000Z",
                "Step 1 failed: IPv4",
                id,
                &[
                    ("subprofile", "LAN"),
                    ("status", "failed"),
                    ("reason", "access denied"),
                ],
            ),
        ];
        if let Some(status) = status {
            entries.push(entry(
                "2026-12-05T11:37:02.000Z",
                &format!("Activation of profile 'Office' {status}"),
                id,
                &[("status", status)],
            ));
        }
        entries
    }

    #[test]
    fn rows_show_activation_entries_in_local_time_with_reason() {
        let mut view = LogView::new(60);
        let mut entries = activation("a1", Some("failed"));
        entries.push(LogEntry {
            category: "store".to_owned(),
            ..entry("2026-12-05T11:38:00.000Z", "Profile saved", "x", &[])
        });
        view.set_entries(Ok(entries));
        let rows = view.rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].time, "2026-12-05 12:37:00");
        assert_eq!(rows[1].text, "Step 1 failed: IPv4: access denied");
    }

    #[test]
    fn last_activation_has_profile_time_and_status() {
        let mut view = LogView::new(0);
        assert_eq!(view.last_activation(), None);
        view.set_entries(Ok(activation("a1", Some("warning"))));
        let last = view.last_activation().unwrap();
        assert_eq!(last.profile, "Office");
        assert_eq!(last.time, "2026-12-05 11:37:00");
        assert_eq!(last.status.as_deref(), Some("warning"));
        assert_eq!(view.active_profile(), Some(PROFILE.parse().unwrap()));
    }

    #[test]
    fn failed_or_running_activation_has_no_active_profile() {
        let mut view = LogView::new(0);
        view.set_entries(Ok(activation("a1", Some("failed"))));
        assert_eq!(view.active_profile(), None);
        view.set_entries(Ok(activation("a2", None)));
        assert_eq!(view.last_activation().unwrap().status, None);
        assert_eq!(view.active_profile(), None);
    }

    #[test]
    fn errors_keep_the_entries_and_toggle_opens() {
        let mut view = LogView::new(0);
        view.set_entries(Ok(activation("a1", None)));
        view.set_entries(Err("no service".to_owned()));
        assert_eq!(view.error(), Some("no service"));
        assert_eq!(view.rows().len(), 2);
        assert!(!view.is_open());
        view.toggle();
        assert!(view.is_open());
    }

    #[test]
    fn query_asks_for_info_and_above() {
        let query = log_query();
        assert_eq!(query.min_level, Some(LogLevel::Info));
        assert!(query.limit.is_some());
    }
}
