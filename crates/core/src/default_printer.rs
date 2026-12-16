// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Setting `default-printer`: the default printer of the user session.
//!
//! Windows can manage the default printer itself and then makes the printer
//! used last the default. A printer set while it does so would not stay, so
//! an applied setting with a printer switches that off first. A setting
//! without a printer hands the default printer back to Windows.
//!
//! - [`DefaultPrinterSetting`] names the printer,
//!   [`DefaultPrinterSetting::validate`] finds errors.
//! - [`apply`] compares and changes through a [`PrinterSession`], which
//!   `netmorph-platform` implements.
//!
//! Design: `docs/workplace.md#setting-default-printer`.

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::activation::StepOutcome;
use crate::setting::SettingIssue;

/// The setting kind `default-printer`: the default printer of the user
/// session. In the file with a printer, or without one to let Windows
/// manage the default printer:
///
/// ```json
/// { "kind": "default-printer", "printer": "Office printer", "apply": true }
/// { "kind": "default-printer", "apply": true }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DefaultPrinterSetting {
    /// Name of the printer as Windows lists it, e.g. `Office printer` or
    /// `\\server\printer`. Empty to let Windows manage the default
    /// printer: it makes the printer used last the default.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub printer: String,
}

impl DefaultPrinterSetting {
    /// A setting that makes the printer the default.
    pub fn printer(name: impl Into<String>) -> Self {
        Self {
            printer: name.into(),
        }
    }

    /// A setting that lets Windows manage the default printer.
    pub fn managed_by_windows() -> Self {
        Self::default()
    }

    /// Whether the setting lets Windows manage the default printer.
    pub fn is_managed_by_windows(&self) -> bool {
        self.printer.trim().is_empty()
    }

    /// Title of the step, e.g. `Default printer Office printer`.
    pub fn describe(&self) -> String {
        if self.is_managed_by_windows() {
            tr!("default-printer.default-printer-managed-by-windows").to_owned()
        } else {
            tr!(
                "default-printer.default-printer",
                printer = self.printer.trim()
            )
        }
    }

    /// Errors of the setting: a name with control characters.
    pub fn validate(&self) -> Vec<SettingIssue> {
        if self.printer.chars().any(char::is_control) {
            vec![SettingIssue::error(tr!(
                "default-printer.the-name-of-the-printer"
            ))]
        } else {
            Vec::new()
        }
    }

    /// The setting for the state of the session: without a printer if
    /// Windows manages the default printer, otherwise with the default
    /// printer. Fails without a default printer.
    pub fn from_state(state: &PrinterState) -> Result<Self, String> {
        if state.managed_by_windows {
            return Ok(Self::managed_by_windows());
        }
        state
            .default
            .as_deref()
            .map(Self::printer)
            .ok_or_else(|| tr!("default-printer.there-is-no-default-printer").to_owned())
    }
}

/// Whether two names mean the same printer: Windows ignores case.
pub fn same_printer(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

/// The printers of the user session as Windows reports them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrinterState {
    /// Names of the printers installed for the user: local ones and
    /// connections to printers of other computers.
    pub printers: Vec<String>,
    /// The default printer, if there is one.
    pub default: Option<String>,
    /// Whether Windows manages the default printer.
    pub managed_by_windows: bool,
}

impl PrinterState {
    /// Whether the printer is the default.
    pub fn is_default(&self, printer: &str) -> bool {
        self.default
            .as_deref()
            .is_some_and(|default| same_printer(default, printer))
    }
}

/// Reads and changes the default printer of the user session.
pub trait PrinterSession {
    /// The printers, the default printer and who manages it.
    fn read(&self) -> Result<PrinterState, String>;

    /// Makes an installed printer the default.
    fn set_default(&self, printer: &str) -> Result<(), String>;

    /// Lets Windows manage the default printer or stops it.
    fn set_managed_by_windows(&self, managed: bool) -> Result<(), String>;
}

/// Applies the setting to the user session.
///
/// - Without a printer Windows manages the default printer again and
///   chooses it itself.
/// - With a printer Windows stops managing the default printer, if it
///   does, and the printer becomes the default. After Windows managed it
///   the printer is always set: the default printer Windows reported was
///   its own choice, which ends with its management. A printer that is
///   not installed for the user fails the step and changes nothing.
///
/// Nothing to do is [`StepStatus::Skipped`](crate::activation::StepStatus::Skipped).
pub fn apply(setting: &DefaultPrinterSetting, session: &impl PrinterSession) -> StepOutcome {
    if let Some(error) = setting.validate().into_iter().find(SettingIssue::is_error) {
        return StepOutcome::failed(error.message);
    }
    let state = match session.read() {
        Ok(state) => state,
        Err(error) => {
            return StepOutcome::failed(tr!("default-printer.cannot-read-the-printers", error));
        }
    };
    if setting.is_managed_by_windows() {
        if state.managed_by_windows {
            return StepOutcome::skipped();
        }
        return match session.set_managed_by_windows(true) {
            Ok(()) => {
                succeeded(tr!("default-printer.windows-manages-the-default-printer").to_owned())
            }
            Err(error) => StepOutcome::failed(tr!(
                "default-printer.letting-windows-manage-the-default",
                error
            )),
        };
    }
    let Some(printer) = state
        .printers
        .iter()
        .find(|installed| same_printer(installed, &setting.printer))
    else {
        return StepOutcome::failed(tr!(
            "default-printer.the-printer-is-not-installed",
            printer = setting.printer.trim()
        ));
    };
    let mut done: Vec<String> = Vec::new();
    let was_managed = state.managed_by_windows;
    if was_managed {
        if let Err(error) = session.set_managed_by_windows(false) {
            return StepOutcome::failed(tr!(
                "default-printer.stopping-windows-from-managing-the",
                error
            ));
        }
        done.push(tr!("default-printer.windows-no-longer-manages-the").to_owned());
    }
    if was_managed || !state.is_default(printer) {
        if let Err(error) = session.set_default(printer) {
            done.push(tr!(
                "default-printer.making-the-default-printer-failed",
                printer,
                error
            ));
            return StepOutcome::failed(done.join("; "));
        }
        done.push(tr!("default-printer.default-printer-lower", printer));
    }
    if done.is_empty() {
        StepOutcome::skipped()
    } else {
        succeeded(done.join("; "))
    }
}

fn succeeded(message: String) -> StepOutcome {
    StepOutcome {
        message: Some(message),
        ..StepOutcome::succeeded()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::activation::StepStatus;

    fn errors(setting: &DefaultPrinterSetting) -> Vec<String> {
        setting
            .validate()
            .into_iter()
            .filter(SettingIssue::is_error)
            .map(|issue| issue.message)
            .collect()
    }

    /// A session in memory. The printer `Broken` cannot become the default.
    #[derive(Debug, Default)]
    struct FakeSession {
        state: RefCell<PrinterState>,
        unreadable: bool,
        locked: bool,
    }

    impl FakeSession {
        fn new(default: Option<&str>, managed_by_windows: bool) -> Self {
            Self {
                state: RefCell::new(PrinterState {
                    printers: ["Office", r"\\server\Label", "Broken"]
                        .map(str::to_owned)
                        .to_vec(),
                    default: default.map(str::to_owned),
                    managed_by_windows,
                }),
                ..Self::default()
            }
        }

        fn now(&self) -> (Option<String>, bool) {
            let state = self.state.borrow();
            (state.default.clone(), state.managed_by_windows)
        }
    }

    impl PrinterSession for FakeSession {
        fn read(&self) -> Result<PrinterState, String> {
            if self.unreadable {
                return Err("spooler stopped".to_owned());
            }
            Ok(self.state.borrow().clone())
        }

        fn set_default(&self, printer: &str) -> Result<(), String> {
            if printer == "Broken" {
                return Err("access denied".to_owned());
            }
            self.state.borrow_mut().default = Some(printer.to_owned());
            Ok(())
        }

        fn set_managed_by_windows(&self, managed: bool) -> Result<(), String> {
            if self.locked {
                return Err("access denied".to_owned());
            }
            self.state.borrow_mut().managed_by_windows = managed;
            Ok(())
        }
    }

    fn applied(setting: &DefaultPrinterSetting, session: &FakeSession) -> (StepStatus, String) {
        let outcome = apply(setting, session);
        (outcome.status, outcome.message.unwrap_or_default())
    }

    #[test]
    fn setting_is_written_in_documented_layout() {
        let setting = DefaultPrinterSetting::printer(r"\\server\Label");
        let text = serde_json::to_string(&setting).unwrap();
        assert_eq!(text, r#"{"printer":"\\\\server\\Label"}"#);
        assert_eq!(
            serde_json::from_str::<DefaultPrinterSetting>(&text).unwrap(),
            setting
        );
        let managed = DefaultPrinterSetting::managed_by_windows();
        let text = serde_json::to_string(&managed).unwrap();
        assert_eq!(text, "{}");
        assert_eq!(
            serde_json::from_str::<DefaultPrinterSetting>(&text).unwrap(),
            managed
        );
        assert_eq!(managed, DefaultPrinterSetting::default());
        assert!(serde_json::from_str::<DefaultPrinterSetting>(r#"{"name":"x"}"#).is_err());
    }

    #[test]
    fn settings_are_described_and_checked() {
        let office = DefaultPrinterSetting::printer("Office");
        assert_eq!(office.describe(), "Default printer Office");
        assert_eq!(errors(&office), [""; 0]);
        let managed = DefaultPrinterSetting::managed_by_windows();
        assert_eq!(managed.describe(), "Default printer managed by Windows");
        assert_eq!(errors(&managed), [""; 0]);
        assert!(managed.is_managed_by_windows());
        assert!(DefaultPrinterSetting::printer("  ").is_managed_by_windows());
        assert!(!office.is_managed_by_windows());
        assert_eq!(
            errors(&DefaultPrinterSetting::printer("Off\tice")),
            ["the name of the printer contains a control character"]
        );
    }

    #[test]
    fn a_printer_becomes_the_default_and_is_then_skipped() {
        let session = FakeSession::new(Some("Office"), false);
        let setting = DefaultPrinterSetting::printer(r" \\SERVER\label ");
        assert_eq!(
            applied(&setting, &session),
            (
                StepStatus::Succeeded,
                r"default printer \\server\Label".to_owned()
            )
        );
        assert_eq!(session.now(), (Some(r"\\server\Label".to_owned()), false));
        assert_eq!(
            applied(&setting, &session),
            (StepStatus::Skipped, String::new())
        );
    }

    #[test]
    fn windows_stops_managing_before_a_printer_is_set() {
        let session = FakeSession::new(Some("Office"), true);
        assert_eq!(
            applied(&DefaultPrinterSetting::printer("office"), &session),
            (
                StepStatus::Succeeded,
                "Windows no longer manages the default printer; default printer Office".to_owned()
            )
        );
        assert_eq!(session.now(), (Some("Office".to_owned()), false));

        let session = FakeSession::new(None, true);
        assert_eq!(
            applied(&DefaultPrinterSetting::printer("Office"), &session),
            (
                StepStatus::Succeeded,
                "Windows no longer manages the default printer; default printer Office".to_owned()
            )
        );
        assert_eq!(session.now(), (Some("Office".to_owned()), false));
    }

    #[test]
    fn windows_manages_the_default_printer_again() {
        let session = FakeSession::new(Some("Office"), false);
        let setting = DefaultPrinterSetting::managed_by_windows();
        assert_eq!(
            applied(&setting, &session),
            (
                StepStatus::Succeeded,
                "Windows manages the default printer".to_owned()
            )
        );
        assert_eq!(session.now(), (Some("Office".to_owned()), true));
        assert_eq!(
            applied(&setting, &session),
            (StepStatus::Skipped, String::new())
        );
    }

    #[test]
    fn failures_name_what_happened() {
        let session = FakeSession::new(Some("Office"), true);
        assert_eq!(
            applied(&DefaultPrinterSetting::printer("Plotter"), &session),
            (
                StepStatus::Failed,
                "the printer 'Plotter' is not installed for this user".to_owned()
            )
        );
        assert_eq!(session.now(), (Some("Office".to_owned()), true));
        assert_eq!(
            applied(&DefaultPrinterSetting::printer("Broken"), &session),
            (
                StepStatus::Failed,
                "Windows no longer manages the default printer; making Broken the default \
                 printer failed: access denied"
                    .to_owned()
            )
        );
        assert_eq!(
            applied(&DefaultPrinterSetting::printer("Off\tice"), &session),
            (
                StepStatus::Failed,
                "the name of the printer contains a control character".to_owned()
            )
        );

        let locked = FakeSession {
            locked: true,
            ..FakeSession::new(Some("Office"), true)
        };
        assert_eq!(
            applied(&DefaultPrinterSetting::printer(r"\\server\Label"), &locked),
            (
                StepStatus::Failed,
                "stopping Windows from managing the default printer failed: access denied"
                    .to_owned()
            )
        );
        assert_eq!(locked.now(), (Some("Office".to_owned()), true));
        let locked = FakeSession {
            locked: true,
            ..FakeSession::new(Some("Office"), false)
        };
        assert_eq!(
            applied(&DefaultPrinterSetting::managed_by_windows(), &locked),
            (
                StepStatus::Failed,
                "letting Windows manage the default printer failed: access denied".to_owned()
            )
        );

        let unreadable = FakeSession {
            unreadable: true,
            ..FakeSession::default()
        };
        assert_eq!(
            applied(&DefaultPrinterSetting::printer("Office"), &unreadable),
            (
                StepStatus::Failed,
                "cannot read the printers: spooler stopped".to_owned()
            )
        );
    }

    #[test]
    fn the_session_is_captured() {
        let state = |default: Option<&str>, managed_by_windows| PrinterState {
            printers: vec!["Office".to_owned()],
            default: default.map(str::to_owned),
            managed_by_windows,
        };
        assert_eq!(
            DefaultPrinterSetting::from_state(&state(Some("Office"), false)),
            Ok(DefaultPrinterSetting::printer("Office"))
        );
        assert_eq!(
            DefaultPrinterSetting::from_state(&state(Some("Office"), true)),
            Ok(DefaultPrinterSetting::managed_by_windows())
        );
        assert_eq!(
            DefaultPrinterSetting::from_state(&state(None, false)),
            Err("there is no default printer".to_owned())
        );
    }
}
