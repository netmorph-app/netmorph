// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The connection monitor in the area "Tools": the connections read last,
//! with a filter, and whether they are read again by themselves.
//!
//! The application reads the connections and hands them to
//! [`Connections::loaded`]. Details in `docs/tools.md#connections`.

use netmorph_core::connections::{Connection, Protocol, connections_text};
use netmorph_i18n::tr;

/// Which protocols the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProtocolFilter {
    /// TCP and UDP.
    #[default]
    All,
    /// Only TCP.
    Tcp,
    /// Only UDP.
    Udp,
}

impl ProtocolFilter {
    /// Every choice, in the order of the toolbar.
    pub const ALL: [Self; 3] = [Self::All, Self::Tcp, Self::Udp];

    /// Text of the choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("connections.all"),
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }

    fn shows(self, protocol: Protocol) -> bool {
        match self {
            Self::All => true,
            Self::Tcp => protocol == Protocol::Tcp,
            Self::Udp => protocol == Protocol::Udp,
        }
    }
}

/// State behind the connection monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connections {
    protocol: ProtocolFilter,
    filter: String,
    auto_refresh: bool,
    /// The connections read last; `None` before the first reading.
    connections: Option<Vec<Connection>>,
    error: Option<String>,
}

impl Default for Connections {
    fn default() -> Self {
        Self {
            protocol: ProtocolFilter::All,
            filter: String::new(),
            auto_refresh: true,
            connections: None,
            error: None,
        }
    }
}

impl Connections {
    /// Which protocols the list shows.
    pub fn protocol(&self) -> ProtocolFilter {
        self.protocol
    }

    /// Chooses which protocols the list shows.
    pub fn set_protocol(&mut self, protocol: ProtocolFilter) {
        self.protocol = protocol;
    }

    /// Takes the text of the filter.
    pub fn set_filter(&mut self, text: &str) {
        text.clone_into(&mut self.filter);
    }

    /// Whether the connections are read again by themselves.
    pub fn auto_refresh(&self) -> bool {
        self.auto_refresh
    }

    /// Switches reading by itself on or off; off keeps the list as it is.
    pub fn set_auto_refresh(&mut self, on: bool) {
        self.auto_refresh = on;
    }

    /// Whether entering the tab reads the connections: not if the user
    /// keeps a list.
    pub fn wants_reading(&self) -> bool {
        self.auto_refresh || self.connections.is_none()
    }

    /// Takes the connections that were read. After an error the previous
    /// ones stay.
    pub fn loaded(&mut self, result: Result<Vec<Connection>, String>) {
        match result {
            Ok(connections) => {
                self.connections = Some(connections);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// The connections the filter lets through, in the order read.
    pub fn rows(&self) -> Vec<&Connection> {
        self.connections
            .iter()
            .flatten()
            .filter(|connection| {
                self.protocol.shows(connection.protocol) && connection.matches(&self.filter)
            })
            .collect()
    }

    /// Whether the last reading failed.
    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    /// A sentence about the list: how many entries it shows, or the error.
    pub fn status(&self) -> String {
        if let Some(error) = &self.error {
            return tr!("connections.the-connections-cannot-be-read", error);
        }
        let Some(connections) = &self.connections else {
            return tr!("connections.reading-the-connections").to_owned();
        };
        let (shown, total) = (self.rows().len(), connections.len());
        if shown == total {
            if total == 1 {
                tr!("common.1-entry").to_owned()
            } else {
                tr!("common.count-entries", count = total)
            }
        } else {
            tr!("connections.of-entries", shown, total)
        }
    }

    /// The rows shown as text for the clipboard, `None` without a row.
    pub fn copy_text(&self) -> Option<String> {
        let rows = self.rows();
        (!rows.is_empty()).then(|| connections_text(rows))
    }
}

#[cfg(test)]
mod tests {
    use netmorph_core::connections::TcpState;

    use super::*;

    fn tcp(process: &str, state: TcpState) -> Connection {
        Connection {
            protocol: Protocol::Tcp,
            local: "192.168.0.20:50123".parse().unwrap(),
            remote: Some("203.0.113.7:443".parse().unwrap()),
            state: Some(state),
            process_id: 12,
            process: Some(process.to_owned()),
        }
    }

    fn udp(process: &str) -> Connection {
        Connection {
            protocol: Protocol::Udp,
            remote: None,
            state: None,
            ..tcp(process, TcpState::Closed)
        }
    }

    fn filled() -> Connections {
        let mut connections = Connections::default();
        connections.loaded(Ok(vec![
            tcp("browser.exe", TcpState::Established),
            tcp("server.exe", TcpState::Listening),
            udp("browser.exe"),
        ]));
        connections
    }

    #[test]
    fn protocol_and_filter_work_together() {
        let mut connections = filled();
        assert_eq!(connections.rows().len(), 3);
        assert_eq!(connections.status(), "3 entries");
        connections.set_filter("browser");
        assert_eq!(connections.rows().len(), 2);
        connections.set_protocol(ProtocolFilter::Udp);
        assert_eq!(connections.rows(), [&udp("browser.exe")]);
        assert_eq!(connections.status(), "1 of 3 entries");
        connections.set_protocol(ProtocolFilter::Tcp);
        connections.set_filter("listening");
        assert_eq!(
            connections.rows(),
            [&tcp("server.exe", TcpState::Listening)]
        );
    }

    #[test]
    fn filter_stays_after_a_new_reading() {
        let mut connections = filled();
        connections.set_filter("browser");
        connections.loaded(Ok(vec![udp("other.exe"), udp("browser.exe")]));
        assert_eq!(connections.rows(), [&udp("browser.exe")]);
    }

    #[test]
    fn previous_list_stays_after_an_error() {
        let mut connections = Connections::default();
        assert_eq!(connections.status(), "Reading the connections…");
        connections.loaded(Ok(vec![udp("a.exe")]));
        assert_eq!(connections.status(), "1 entry");
        connections.loaded(Err("no memory".to_owned()));
        assert!(connections.has_error());
        assert_eq!(
            connections.status(),
            "The connections cannot be read: no memory"
        );
        assert_eq!(connections.rows().len(), 1);
        connections.loaded(Ok(Vec::new()));
        assert!(!connections.has_error());
        assert_eq!(connections.status(), "0 entries");
    }

    #[test]
    fn a_kept_list_is_not_read_again() {
        let mut connections = Connections::default();
        connections.set_auto_refresh(false);
        assert!(connections.wants_reading());
        connections.loaded(Ok(Vec::new()));
        assert!(!connections.wants_reading());
        connections.set_auto_refresh(true);
        assert!(connections.wants_reading());
    }

    #[test]
    fn only_the_rows_shown_are_copied() {
        let mut connections = filled();
        connections.set_filter("server");
        let text = connections.copy_text().unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("server.exe"));
        connections.set_filter("nothing like this");
        assert_eq!(connections.copy_text(), None);
    }
}
