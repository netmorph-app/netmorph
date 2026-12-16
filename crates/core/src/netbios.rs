// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `netbios`: NetBIOS over TCP/IP of the adapter of a subprofile.
//!
//! [`apply`] compares the wanted with the current mode through a
//! [`NetbiosInterface`], which `netmorph-platform` implements, and skips an
//! unchanged one. Design: `docs/network.md#setting-netbios`.

use std::fmt;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::setting::{Plan, Written, apply_changes};

/// Whether the adapter uses NetBIOS over TCP/IP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetbiosMode {
    /// As the DHCP server says; on if it says nothing or the address is
    /// static. The default of Windows.
    #[default]
    Default,
    /// Always on.
    Enabled,
    /// Always off.
    Disabled,
}

impl NetbiosMode {
    /// All modes, in the order the editor offers them.
    pub const ALL: [Self; 3] = [Self::Default, Self::Enabled, Self::Disabled];
}

impl fmt::Display for NetbiosMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Default => tr!("netbios.from-dhcp"),
            Self::Enabled => tr!("netbios.enabled"),
            Self::Disabled => tr!("common.disabled"),
        })
    }
}

/// The setting kind `netbios`. In the file:
///
/// ```json
/// { "kind": "netbios", "mode": "disabled", "apply": true }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetbiosSetting {
    /// NetBIOS over TCP/IP from DHCP, on or off.
    pub mode: NetbiosMode,
}

impl NetbiosSetting {
    /// A setting with the given mode.
    pub fn new(mode: NetbiosMode) -> Self {
        Self { mode }
    }

    /// Title of the step, e.g. `NetBIOS disabled`.
    pub fn describe(&self) -> String {
        tr!("netbios.netbios", mode = phrase(self.mode))
    }
}

fn phrase(mode: NetbiosMode) -> &'static str {
    match mode {
        NetbiosMode::Default => tr!("netbios.from-dhcp-lower"),
        NetbiosMode::Enabled => tr!("common.enabled-lower"),
        NetbiosMode::Disabled => tr!("common.disabled-lower"),
    }
}

/// Reads and changes NetBIOS over TCP/IP of one adapter.
pub trait NetbiosInterface {
    /// The current mode.
    fn read(&self) -> Result<NetbiosMode, String>;

    /// Sets the mode. Returns whether Windows needs a restart for it.
    fn write(&self, mode: NetbiosMode) -> Result<bool, String>;
}

/// Applies the setting to an adapter; an unchanged mode is skipped.
pub fn apply(setting: &NetbiosSetting, interface: &impl NetbiosInterface) -> StepOutcome {
    apply_changes(
        tr!("common.netbios-over-tcp-ip"),
        Vec::new(),
        || interface.read(),
        |&mode| Plan {
            changes: (mode != setting.mode).then_some(setting.mode),
            warnings: Vec::new(),
        },
        |&mode| {
            let restart = interface.write(mode)?;
            Ok(Written {
                summary: tr!("netbios.netbios", mode = phrase(mode)),
                warnings: if restart {
                    vec![tr!("netbios.windows-applies-it-after-a").to_owned()]
                } else {
                    Vec::new()
                },
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::activation::StepStatus;

    struct Fake {
        mode: Cell<NetbiosMode>,
        restart: bool,
    }

    impl NetbiosInterface for Fake {
        fn read(&self) -> Result<NetbiosMode, String> {
            Ok(self.mode.get())
        }

        fn write(&self, mode: NetbiosMode) -> Result<bool, String> {
            self.mode.set(mode);
            Ok(self.restart)
        }
    }

    #[test]
    fn mode_is_required_and_written_in_lowercase() {
        let setting = NetbiosSetting::new(NetbiosMode::Disabled);
        assert_eq!(
            serde_json::to_string(&setting).unwrap(),
            r#"{"mode":"disabled"}"#
        );
        assert!(serde_json::from_str::<NetbiosSetting>("{}").is_err());
        assert_eq!(
            serde_json::from_str::<NetbiosSetting>(r#"{"mode":"default"}"#).unwrap(),
            NetbiosSetting::default()
        );
        assert_eq!(setting.describe(), "NetBIOS disabled");
    }

    #[test]
    fn unchanged_mode_is_skipped() {
        let fake = Fake {
            mode: Cell::new(NetbiosMode::Default),
            restart: false,
        };
        let setting = NetbiosSetting::new(NetbiosMode::Disabled);
        let outcome = apply(&setting, &fake);
        assert_eq!(outcome.status, StepStatus::Succeeded);
        assert_eq!(outcome.message.as_deref(), Some("NetBIOS disabled"));
        assert_eq!(apply(&setting, &fake).status, StepStatus::Skipped);
    }

    #[test]
    fn a_needed_restart_is_a_warning() {
        let fake = Fake {
            mode: Cell::new(NetbiosMode::Disabled),
            restart: true,
        };
        let outcome = apply(&NetbiosSetting::new(NetbiosMode::Enabled), &fake);
        assert_eq!(
            outcome,
            StepOutcome::warning("NetBIOS enabled; Windows applies it after a restart")
        );
    }
}
