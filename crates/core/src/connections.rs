// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The connection monitor in the area "Tools": TCP connections and UDP
//! endpoints of the computer with the process that owns them.
//!
//! The platform fills [`Connection`]; order ([`sort`]), filter
//! ([`Connection::matches`]) and text ([`connections_text`]) are the same
//! everywhere. Details in `docs/tools.md#connections`.

use std::fmt;
use std::net::SocketAddr;

use netmorph_i18n::tr;

/// Transport protocol of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Protocol {
    /// TCP over IPv4 or IPv6.
    Tcp,
    /// UDP over IPv4 or IPv6.
    Udp,
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        })
    }
}

/// State of a TCP connection after RFC 9293.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TcpState {
    /// No connection.
    Closed,
    /// Waits for connections.
    Listening,
    /// Asked for a connection.
    SynSent,
    /// Got a request and answered it.
    SynReceived,
    /// Open in both directions.
    Established,
    /// Closed by this side, not confirmed yet.
    FinWait1,
    /// Closed by this side, the other side is still open.
    FinWait2,
    /// Closed by the other side, this side is still open.
    CloseWait,
    /// Closed by both sides at once, not confirmed yet.
    Closing,
    /// Closed by the other side first, the last confirmation is missing.
    LastAck,
    /// Closed, waits for late packets.
    TimeWait,
    /// Being removed by the system.
    Deleting,
}

impl fmt::Display for TcpState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Closed => tr!("connections.closed"),
            Self::Listening => tr!("connections.listening"),
            Self::SynSent => "SYN sent",
            Self::SynReceived => "SYN received",
            Self::Established => tr!("connections.established"),
            Self::FinWait1 => "FIN wait 1",
            Self::FinWait2 => "FIN wait 2",
            Self::CloseWait => tr!("connections.close-wait"),
            Self::Closing => tr!("connections.closing"),
            Self::LastAck => "Last ACK",
            Self::TimeWait => tr!("connections.time-wait"),
            Self::Deleting => tr!("connections.deleting"),
        })
    }
}

/// A TCP connection, a listening TCP port or a UDP endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Its protocol.
    pub protocol: Protocol,
    /// Address and port of this computer.
    pub local: SocketAddr,
    /// Address and port of the other side; `None` for a listening port and
    /// for UDP, which has no connection.
    pub remote: Option<SocketAddr>,
    /// State, only for TCP.
    pub state: Option<TcpState>,
    /// ID of the owning process; 0 for a connection whose process has
    /// closed it, such as one in [`TcpState::TimeWait`].
    pub process_id: u32,
    /// File name of the owning process; `None` without one or if it ended
    /// in the meantime.
    pub process: Option<String>,
}

/// Header line of [`connections_text`], in the order of
/// [`Connection::cells`].
pub fn connection_columns() -> [&'static str; 6] {
    [
        tr!("connections.process"),
        "PID",
        tr!("common.protocol"),
        tr!("connections.local-address"),
        tr!("connections.remote-address"),
        tr!("connections.state"),
    ]
}

impl Connection {
    /// The values as text in the order of [`connection_columns`]; empty
    /// where there is none.
    pub fn cells(&self) -> [String; 6] {
        let text = |value: Option<String>| value.unwrap_or_default();
        [
            text(self.process.clone()),
            text((self.process_id != 0).then(|| self.process_id.to_string())),
            self.protocol.to_string(),
            self.local.to_string(),
            text(self.remote.map(|address| address.to_string())),
            text(self.state.map(|state| state.to_string())),
        ]
    }

    /// Whether every word of the filter appears in one of the values,
    /// without case. An empty filter lets everything through.
    pub fn matches(&self, filter: &str) -> bool {
        let cells = self.cells().map(|cell| cell.to_lowercase());
        filter
            .to_lowercase()
            .split_whitespace()
            .all(|word| cells.iter().any(|cell| cell.contains(word)))
    }
}

/// Sorts by name of the process without case, process ID, protocol, local
/// and remote address, those without a process last. The order does not
/// depend on the system, so a list read again stays in place.
pub fn sort(connections: &mut [Connection]) {
    connections.sort_by_cached_key(|connection| {
        let name = connection.process.as_ref().map(|name| name.to_lowercase());
        (
            name.is_none(),
            name,
            connection.process_id,
            connection.protocol,
            connection.local,
            connection.remote,
        )
    });
}

/// The connections as a table with a header line, values separated by tabs
/// and lines ending in CRLF, for pasting into a spreadsheet.
pub fn connections_text<'a>(connections: impl IntoIterator<Item = &'a Connection>) -> String {
    let mut text = connection_columns().join("\t");
    text.push_str("\r\n");
    for connection in connections {
        text.push_str(&connection.cells().join("\t"));
        text.push_str("\r\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> Connection {
        Connection {
            protocol: Protocol::Tcp,
            local: "192.168.0.20:50123".parse().unwrap(),
            remote: Some("203.0.113.7:443".parse().unwrap()),
            state: Some(TcpState::Established),
            process_id: 4711,
            process: Some("Browser.exe".to_owned()),
        }
    }

    fn name_service() -> Connection {
        Connection {
            protocol: Protocol::Udp,
            local: "[fe80::1%12]:5353".parse().unwrap(),
            remote: None,
            state: None,
            process_id: 900,
            process: Some("agent.exe".to_owned()),
        }
    }

    fn closed() -> Connection {
        Connection {
            state: Some(TcpState::TimeWait),
            process_id: 0,
            process: None,
            ..web()
        }
    }

    #[test]
    fn values_without_content_are_empty() {
        assert_eq!(
            web().cells(),
            [
                "Browser.exe",
                "4711",
                "TCP",
                "192.168.0.20:50123",
                "203.0.113.7:443",
                "Established"
            ]
        );
        assert_eq!(
            name_service().cells(),
            ["agent.exe", "900", "UDP", "[fe80::1%12]:5353", "", ""]
        );
        assert_eq!(closed().cells()[..2], ["", ""]);
    }

    #[test]
    fn filter_looks_into_every_value() {
        for filter in [
            "",
            "  ",
            "browser",
            "4711",
            "tcp",
            ":50123",
            "203.0.113",
            ":443",
            "ESTAB",
        ] {
            assert!(web().matches(filter), "{filter:?}");
        }
        assert!(!web().matches("udp"));
        assert!(!web().matches("listening"));
        assert!(name_service().matches("fe80::1%12"));
    }

    #[test]
    fn every_word_of_the_filter_has_to_match() {
        assert!(web().matches("established browser"));
        assert!(!web().matches("browser listening"));
        assert!(closed().matches("time wait"));
    }

    #[test]
    fn sorted_by_process_with_those_without_one_last() {
        let second = Connection {
            local: "192.168.0.20:9".parse().unwrap(),
            ..web()
        };
        let mut connections = vec![closed(), web(), second.clone(), name_service()];
        sort(&mut connections);
        assert_eq!(connections, [name_service(), second, web(), closed()]);
    }

    #[test]
    fn text_is_a_table_with_tabs() {
        assert_eq!(
            connections_text([&web(), &name_service()]),
            "Process\tPID\tProtocol\tLocal address\tRemote address\tState\r\n\
             Browser.exe\t4711\tTCP\t192.168.0.20:50123\t203.0.113.7:443\tEstablished\r\n\
             agent.exe\t900\tUDP\t[fe80::1%12]:5353\t\t\r\n"
        );
    }
}
