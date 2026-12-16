// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `adapter-state`: enable, disable or restart the adapter of a
//! subprofile.
//!
//! [`apply`] compares the wanted with the current state of the adapter and
//! switches it through an [`AdapterControl`], which `netmorph-platform`
//! implements. Enabling an enabled and disabling a disabled adapter is
//! skipped; a restart always runs. Design:
//! `docs/network.md#setting-adapter-state`.

use std::fmt;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::{StepOutcome, StepStatus};
use crate::adapter::{AdapterStatus, NetworkAdapter};

/// What the setting does with the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AdapterAction {
    /// Enable the adapter if it is disabled.
    #[default]
    Enable,
    /// Disable the adapter if it is enabled.
    Disable,
    /// Disable and enable the adapter again, also if nothing changed. A
    /// disabled adapter is enabled.
    Restart,
}

impl AdapterAction {
    /// All actions, in the order the editor offers them.
    pub const ALL: [Self; 3] = [Self::Enable, Self::Disable, Self::Restart];
}

impl fmt::Display for AdapterAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Enable => tr!("adapter-state.enable"),
            Self::Disable => tr!("adapter-state.disable"),
            Self::Restart => tr!("adapter-state.restart"),
        })
    }
}

/// Content of the setting `adapter-state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdapterStateSetting {
    /// What to do with the adapter.
    pub action: AdapterAction,
}

impl AdapterStateSetting {
    /// A setting with the given action.
    pub fn new(action: AdapterAction) -> Self {
        Self { action }
    }

    /// Title of the step, e.g. `Restart adapter`.
    pub fn describe(&self) -> String {
        match self.action {
            AdapterAction::Enable => tr!("adapter-state.enable-adapter"),
            AdapterAction::Disable => tr!("adapter-state.disable-adapter"),
            AdapterAction::Restart => tr!("adapter-state.restart-adapter"),
        }
        .to_owned()
    }
}

/// Switches one network adapter.
///
/// Each call returns once Windows has carried out the change. Errors are
/// texts for the user.
pub trait AdapterControl {
    /// Enables the adapter.
    fn enable(&self) -> Result<(), String>;

    /// Disables the adapter.
    fn disable(&self) -> Result<(), String>;

    /// Disables and enables the adapter again.
    fn restart(&self) -> Result<(), String>;
}

/// Applies the setting to `adapter`, as the current adapter list reports
/// it, through `control`.
///
/// | Action | Disabled adapter | Enabled adapter |
/// |---|---|---|
/// | enable | enabled | skipped |
/// | disable | skipped | disabled |
/// | restart | enabled | restarted |
pub fn apply(
    setting: &AdapterStateSetting,
    adapter: &NetworkAdapter,
    control: &impl AdapterControl,
) -> StepOutcome {
    let disabled = adapter.status == AdapterStatus::Disabled;
    let (result, done, action) = match (setting.action, disabled) {
        (AdapterAction::Enable, false) => return skipped(tr!("adapter-state.already-enabled")),
        (AdapterAction::Disable, true) => return skipped(tr!("adapter-state.already-disabled")),
        (AdapterAction::Enable, true) => (
            control.enable(),
            tr!("common.enabled-lower"),
            tr!("adapter-state.enabling"),
        ),
        (AdapterAction::Restart, true) => (
            control.enable(),
            tr!("adapter-state.enabled-the-adapter-was-disabled"),
            tr!("adapter-state.enabling"),
        ),
        (AdapterAction::Disable, false) => (
            control.disable(),
            tr!("common.disabled-lower"),
            tr!("adapter-state.disabling"),
        ),
        (AdapterAction::Restart, false) => (
            control.restart(),
            tr!("adapter-state.restarted"),
            tr!("adapter-state.restarting"),
        ),
    };
    match result {
        Ok(()) => StepOutcome {
            status: StepStatus::Succeeded,
            message: Some(done.to_owned()),
        },
        Err(error) => StepOutcome::failed(tr!("adapter-state.the-adapter-failed", action, error)),
    }
}

fn skipped(message: &str) -> StepOutcome {
    StepOutcome {
        status: StepStatus::Skipped,
        message: Some(message.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::adapter::AdapterKind;

    /// Records the calls; fails them with `error` if set.
    #[derive(Default)]
    struct Recorder {
        calls: RefCell<Vec<&'static str>>,
        error: Option<&'static str>,
    }

    impl Recorder {
        fn call(&self, name: &'static str) -> Result<(), String> {
            self.calls.borrow_mut().push(name);
            self.error.map_or(Ok(()), |error| Err(error.to_owned()))
        }
    }

    impl AdapterControl for Recorder {
        fn enable(&self) -> Result<(), String> {
            self.call("enable")
        }

        fn disable(&self) -> Result<(), String> {
            self.call("disable")
        }

        fn restart(&self) -> Result<(), String> {
            self.call("restart")
        }
    }

    fn adapter(status: AdapterStatus) -> NetworkAdapter {
        NetworkAdapter {
            id: "1a2b3c4d-0000-4000-8000-000000000079".parse().unwrap(),
            name: "Ethernet 5".to_owned(),
            description: String::new(),
            kind: AdapterKind::Lan,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn run(action: AdapterAction, status: AdapterStatus) -> (StepOutcome, Vec<&'static str>) {
        let recorder = Recorder::default();
        let outcome = apply(
            &AdapterStateSetting::new(action),
            &adapter(status),
            &recorder,
        );
        (outcome, recorder.calls.into_inner())
    }

    fn outcome(status: StepStatus, message: &str) -> StepOutcome {
        StepOutcome {
            status,
            message: Some(message.to_owned()),
        }
    }

    #[test]
    fn enable_and_disable_skip_the_state_the_adapter_has() {
        use AdapterStatus::{Connected, Disabled, Disconnected};
        use StepStatus::{Skipped, Succeeded};
        assert_eq!(
            run(AdapterAction::Enable, Disabled),
            (outcome(Succeeded, "enabled"), vec!["enable"])
        );
        for status in [Connected, Disconnected] {
            assert_eq!(
                run(AdapterAction::Enable, status),
                (outcome(Skipped, "already enabled"), vec![])
            );
            assert_eq!(
                run(AdapterAction::Disable, status),
                (outcome(Succeeded, "disabled"), vec!["disable"])
            );
        }
        assert_eq!(
            run(AdapterAction::Disable, Disabled),
            (outcome(Skipped, "already disabled"), vec![])
        );
    }

    #[test]
    fn restart_always_runs_and_enables_a_disabled_adapter() {
        use AdapterStatus::{Connected, Disabled, Disconnected, Unknown};
        for status in [Connected, Disconnected, Unknown] {
            assert_eq!(
                run(AdapterAction::Restart, status),
                (outcome(StepStatus::Succeeded, "restarted"), vec!["restart"])
            );
        }
        assert_eq!(
            run(AdapterAction::Restart, Disabled),
            (
                outcome(StepStatus::Succeeded, "enabled, the adapter was disabled"),
                vec!["enable"]
            )
        );
    }

    #[test]
    fn a_failed_call_fails_the_step() {
        let recorder = Recorder {
            error: Some("access denied"),
            ..Recorder::default()
        };
        let outcome = apply(
            &AdapterStateSetting::new(AdapterAction::Restart),
            &adapter(AdapterStatus::Connected),
            &recorder,
        );
        assert_eq!(
            outcome,
            StepOutcome::failed("restarting the adapter failed: access denied")
        );
    }

    #[test]
    fn setting_is_written_with_its_action() {
        let setting = AdapterStateSetting::new(AdapterAction::Restart);
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"action":"restart"}"#
        );
        assert_eq!(setting.describe(), "Restart adapter");
        assert!(serde_json::from_str::<AdapterStateSetting>("{}").is_err());
        assert!(serde_json::from_str::<AdapterStateSetting>(r#"{"action":"reset"}"#).is_err());
    }
}
