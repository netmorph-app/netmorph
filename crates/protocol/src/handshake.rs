// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Fixed binary handshake at the start of every connection.
//!
//! 1. Client: magic and protocol version (32 bit, little endian), 8 bytes,
//!    then one byte with the number of its language.
//! 2. Service: magic, its protocol version and a [`HandshakeStatus`], 9 bytes.
//!
//! The service answers another protocol version before it reads the language,
//! so that a client of any version learns why it is refused.
//!
//! The service has to read from the pipe before it may identify the client,
//! and it can check and refuse these few bytes without a JSON parser.

use std::fmt;
use std::time::Duration;

/// Bytes every handshake message starts with.
pub const MAGIC: [u8; 4] = *b"NMPH";

/// How long either side waits for the handshake of the other.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// First message of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientHello {
    /// Protocol version of the client.
    pub version: u32,
}

impl ClientHello {
    /// Length of the encoded message.
    pub const LEN: usize = 8;

    /// The message of this build.
    pub fn current() -> Self {
        Self {
            version: crate::PROTOCOL_VERSION,
        }
    }

    /// Encodes the message.
    pub fn encode(self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..4].copy_from_slice(&MAGIC);
        bytes[4..].copy_from_slice(&self.version.to_le_bytes());
        bytes
    }

    /// Decodes the message, `None` if it does not start with [`MAGIC`].
    pub fn decode(bytes: [u8; Self::LEN]) -> Option<Self> {
        if bytes[..4] != MAGIC {
            return None;
        }
        Some(Self {
            version: u32::from_le_bytes(bytes[4..].try_into().ok()?),
        })
    }
}

/// Answer of the service to the [`ClientHello`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum HandshakeStatus {
    /// The connection is open for messages.
    Accepted = 0,
    /// The protocol versions differ; the service closes the connection.
    ProtocolMismatch = 1,
    /// The service could not identify the client; it closes the connection.
    Rejected = 2,
}

impl HandshakeStatus {
    fn from_byte(byte: u8) -> Option<Self> {
        [Self::Accepted, Self::ProtocolMismatch, Self::Rejected]
            .into_iter()
            .find(|status| *status as u8 == byte)
    }
}

impl fmt::Display for HandshakeStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Accepted => "accepted",
            Self::ProtocolMismatch => "protocol mismatch",
            Self::Rejected => "rejected",
        })
    }
}

/// Answer of the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceHello {
    /// Protocol version of the service.
    pub version: u32,
    /// Whether the service accepts the connection.
    pub status: HandshakeStatus,
}

impl ServiceHello {
    /// Length of the encoded message.
    pub const LEN: usize = 9;

    /// Answer of this build with the given status.
    pub fn current(status: HandshakeStatus) -> Self {
        Self {
            version: crate::PROTOCOL_VERSION,
            status,
        }
    }

    /// Encodes the message.
    pub fn encode(self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..4].copy_from_slice(&MAGIC);
        bytes[4..8].copy_from_slice(&self.version.to_le_bytes());
        bytes[8] = self.status as u8;
        bytes
    }

    /// Decodes the message, `None` if the magic or the status is unknown.
    pub fn decode(bytes: [u8; Self::LEN]) -> Option<Self> {
        if bytes[..4] != MAGIC {
            return None;
        }
        Some(Self {
            version: u32::from_le_bytes(bytes[4..8].try_into().ok()?),
            status: HandshakeStatus::from_byte(bytes[8])?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_hello_round_trips_and_is_little_endian() {
        let hello = ClientHello {
            version: 0x0102_0304,
        };
        let bytes = hello.encode();
        assert_eq!(bytes, *b"NMPH\x04\x03\x02\x01");
        assert_eq!(ClientHello::decode(bytes), Some(hello));
    }

    #[test]
    fn client_hello_with_other_magic_is_refused() {
        assert_eq!(ClientHello::decode(*b"GET / HT"), None);
    }

    #[test]
    fn service_hello_round_trips_every_status() {
        for status in [
            HandshakeStatus::Accepted,
            HandshakeStatus::ProtocolMismatch,
            HandshakeStatus::Rejected,
        ] {
            let hello = ServiceHello::current(status);
            assert_eq!(ServiceHello::decode(hello.encode()), Some(hello));
        }
    }

    #[test]
    fn service_hello_with_unknown_status_or_magic_is_refused() {
        let mut bytes = ServiceHello::current(HandshakeStatus::Accepted).encode();
        bytes[8] = 3;
        assert_eq!(ServiceHello::decode(bytes), None);
        let mut bytes = ServiceHello::current(HandshakeStatus::Accepted).encode();
        bytes[0] = b'X';
        assert_eq!(ServiceHello::decode(bytes), None);
    }
}
