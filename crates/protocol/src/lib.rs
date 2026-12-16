// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Messages between the service and its clients (app and command line).
//!
//! The set of messages is closed: the service accepts only the operations
//! defined here. A connection starts with a fixed binary handshake
//! ([`handshake`]), after which both sides exchange JSON messages
//! ([`message`]) in length-prefixed frames ([`frame`]). [`connection`] runs
//! both ends over any byte stream; the transport itself (named pipe on
//! Windows) lives in `netmorph-platform`. Design: docs/architecture.md#connection-to-the-service.

#![forbid(unsafe_code)]

pub mod connection;
pub mod frame;
pub mod handshake;
pub mod message;
mod unavailable;

pub use unavailable::ServiceUnavailable;

/// Version of the protocol between service and clients.
///
/// Raise it with every change to a message.
pub const PROTOCOL_VERSION: u32 = 13;

/// Name of the service as the system knows it.
pub const SERVICE_NAME: &str = "netmorph";

/// Whether a peer speaking `version` can talk to this build.
///
/// Service and clients are installed together, so only the same version is
/// accepted.
pub fn is_compatible(version: u32) -> bool {
    version == PROTOCOL_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_version_is_compatible() {
        assert!(is_compatible(PROTOCOL_VERSION));
    }

    #[test]
    fn other_versions_are_not_compatible() {
        assert!(!is_compatible(PROTOCOL_VERSION + 1));
        assert!(!is_compatible(PROTOCOL_VERSION - 1));
    }
}
