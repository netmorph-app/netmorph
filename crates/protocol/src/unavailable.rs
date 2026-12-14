// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Why a client cannot talk to the service.

use std::fmt;

/// Why a client has no connection to the service.
///
/// Clients do not treat a missing service as a crash: the user interface shows
/// the text as a hint, the command line prints it and ends with an exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceUnavailable {
    /// The operating system has no implementation of netmorph.
    NotSupported,
    /// The service is not installed.
    NotInstalled,
    /// The service is installed but stopped. It can be started.
    Stopped,
    /// The service is starting or stopping and was not ready in time.
    Pending,
    /// The service runs but did not accept the connection or did not answer
    /// in time.
    NotResponding,
    /// Service and client speak different protocol versions, for example
    /// after an incomplete update.
    ProtocolMismatch {
        /// Protocol version of the service.
        service_version: u32,
    },
    /// The pipe refused access, or the service could not identify the caller.
    AccessDenied,
    /// The pipe does not belong to the installed service.
    Untrusted,
    /// Any other error while connecting.
    Failed(String),
}

impl ServiceUnavailable {
    /// Whether starting the service may help.
    pub fn can_start(&self) -> bool {
        matches!(self, Self::Stopped)
    }
}

impl fmt::Display for ServiceUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSupported => {
                f.write_str("netmorph cannot change network settings on this operating system.")
            }
            Self::NotInstalled => f.write_str("The netmorph service is not installed."),
            Self::Stopped => f.write_str("The netmorph service is stopped."),
            Self::Pending => f.write_str("The netmorph service is starting or stopping."),
            Self::NotResponding => f.write_str("The netmorph service does not respond."),
            Self::ProtocolMismatch { service_version } => write!(
                f,
                "The netmorph service uses protocol version {service_version}, this program \
                 version {}. Install netmorph again.",
                crate::PROTOCOL_VERSION
            ),
            Self::AccessDenied => f.write_str(
                "The netmorph service denied access. Only interactively logged-on users and \
                 administrators may use it.",
            ),
            Self::Untrusted => f.write_str(
                "The pipe of the netmorph service belongs to another process. The connection \
                 was not used.",
            ),
            Self::Failed(reason) => write!(f, "Cannot connect to the netmorph service: {reason}"),
        }
    }
}

impl std::error::Error for ServiceUnavailable {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_stopped_service_can_be_started() {
        assert!(ServiceUnavailable::Stopped.can_start());
        assert!(!ServiceUnavailable::NotInstalled.can_start());
        assert!(!ServiceUnavailable::Untrusted.can_start());
    }

    #[test]
    fn protocol_mismatch_names_both_versions() {
        let text = ServiceUnavailable::ProtocolMismatch {
            service_version: 99,
        }
        .to_string();
        assert!(text.contains("99"));
        assert!(text.contains(&crate::PROTOCOL_VERSION.to_string()));
    }
}
