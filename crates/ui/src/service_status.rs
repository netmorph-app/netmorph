// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! What the user interface knows about the service, and the hint it shows.

use netmorph_i18n::tr;
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::message::StoreState;

/// State of the service as the user interface sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ServiceStatus {
    /// The first check has not finished yet.
    #[default]
    Checking,
    /// The service answered.
    Available {
        /// State of the profile store in the service.
        store: StoreState,
    },
    /// No connection to the service.
    Unavailable(ServiceUnavailable),
    /// The user started the service; the UAC prompt or the start is running.
    Starting,
    /// Starting the service failed or the UAC prompt was declined.
    StartFailed(String),
}

/// How prominent a hint is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintKind {
    /// Something is in progress.
    Info,
    /// netmorph cannot work fully.
    Warning,
    /// An action of the user failed.
    Error,
}

/// What the button of a hint does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    /// Start the service after a UAC prompt.
    Start,
    /// Check the service again.
    Retry,
}

impl ServiceAction {
    /// Text of the button.
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => tr!("service-status.start-service"),
            Self::Retry => tr!("common.retry"),
        }
    }
}

/// Hint above the main window content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceHint {
    /// How prominent the hint is.
    pub kind: HintKind,
    /// Text shown to the user.
    pub text: String,
    /// Button next to the text, if any.
    pub action: Option<ServiceAction>,
}

impl ServiceStatus {
    /// The hint to show, `None` if everything works.
    pub fn hint(&self) -> Option<ServiceHint> {
        let hint = |kind, text: String, action| Some(ServiceHint { kind, text, action });
        match self {
            Self::Checking => None,
            Self::Available { store } => match store {
                StoreState::Loaded { .. } => None,
                StoreState::Unreadable { reason } => hint(
                    HintKind::Warning,
                    tr!("service-status.the-profile-file-cannot-be", reason),
                    None,
                ),
                StoreState::Unavailable { reason } => hint(
                    HintKind::Warning,
                    tr!("service-status.the-service-cannot-use-its", reason),
                    None,
                ),
            },
            Self::Unavailable(unavailable) => hint(
                HintKind::Warning,
                unavailable.to_string(),
                Some(if unavailable.can_start() {
                    ServiceAction::Start
                } else {
                    ServiceAction::Retry
                }),
            ),
            Self::Starting => hint(
                HintKind::Info,
                tr!("service-status.starting-the-netmorph-service").to_owned(),
                None,
            ),
            Self::StartFailed(reason) => hint(
                HintKind::Error,
                tr!("service-status.the-netmorph-service-was-not", reason),
                Some(ServiceAction::Start),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_service_shows_no_hint() {
        assert_eq!(ServiceStatus::Checking.hint(), None);
        let status = ServiceStatus::Available {
            store: StoreState::Loaded { profiles: 1 },
        };
        assert_eq!(status.hint(), None);
    }

    #[test]
    fn stopped_service_offers_start() {
        let hint = ServiceStatus::Unavailable(ServiceUnavailable::Stopped)
            .hint()
            .unwrap();
        assert_eq!(hint.kind, HintKind::Warning);
        assert_eq!(hint.action, Some(ServiceAction::Start));
    }

    #[test]
    fn other_problems_offer_retry() {
        for unavailable in [
            ServiceUnavailable::NotInstalled,
            ServiceUnavailable::NotResponding,
            ServiceUnavailable::Untrusted,
        ] {
            let hint = ServiceStatus::Unavailable(unavailable).hint().unwrap();
            assert_eq!(hint.action, Some(ServiceAction::Retry));
        }
    }

    #[test]
    fn unreadable_profiles_are_a_warning_without_action() {
        let status = ServiceStatus::Available {
            store: StoreState::Unreadable {
                reason: "line 1".to_owned(),
            },
        };
        let hint = status.hint().unwrap();
        assert_eq!(hint.kind, HintKind::Warning);
        assert!(hint.text.contains("line 1"));
        assert_eq!(hint.action, None);
    }

    #[test]
    fn failed_start_can_be_tried_again() {
        let hint = ServiceStatus::StartFailed("cancelled".to_owned())
            .hint()
            .unwrap();
        assert_eq!(hint.kind, HintKind::Error);
        assert!(hint.text.contains("cancelled"));
        assert_eq!(hint.action, Some(ServiceAction::Start));
    }
}
