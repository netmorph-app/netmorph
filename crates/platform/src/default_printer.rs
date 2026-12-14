// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Printers and default printer of the user session.
//!
//! The default printer belongs to the user, so the app and the command line
//! apply the setting `default-printer` themselves, through [`apply`].
//! Details in `docs/workplace.md#setting-default-printer`.

use std::io;
use std::sync::{Mutex, PoisonError};

use netmorph_core::activation::StepOutcome;
use netmorph_core::default_printer::{self, DefaultPrinterSetting, PrinterSession, PrinterState};

use crate::imp;

/// The printers installed for the user, the default printer and whether
/// Windows manages it.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read() -> io::Result<PrinterState> {
    imp::default_printer::read()
}

/// Makes an installed printer the default of the user.
pub fn set_default(printer: &str) -> io::Result<()> {
    imp::default_printer::set_default(printer)
}

/// Lets Windows manage the default printer of the user or stops it.
pub fn set_managed_by_windows(managed: bool) -> io::Result<()> {
    imp::default_printer::set_managed_by_windows(managed)
}

/// The printers of this session for
/// [`netmorph_core::default_printer::apply`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionPrinters;

impl PrinterSession for SessionPrinters {
    fn read(&self) -> Result<PrinterState, String> {
        read().map_err(|error| error.to_string())
    }

    fn set_default(&self, printer: &str) -> Result<(), String> {
        set_default(printer).map_err(|error| error.to_string())
    }

    fn set_managed_by_windows(&self, managed: bool) -> Result<(), String> {
        set_managed_by_windows(managed).map_err(|error| error.to_string())
    }
}

/// Held while the default printer is compared and changed, so that two
/// activations in one process do not disturb each other.
static PRINTERS: Mutex<()> = Mutex::new(());

/// Applies the setting to the session of the calling user. Blocks while the
/// print spooler answers; call it on a thread for blocking work.
pub fn apply(setting: &DefaultPrinterSetting) -> StepOutcome {
    let _lock = PRINTERS.lock().unwrap_or_else(PoisonError::into_inner);
    default_printer::apply(setting, &SessionPrinters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            set_default("Office").unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            set_managed_by_windows(true).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Reading needs no rights and changes nothing. Without the print
    /// spooler there is nothing to read.
    #[test]
    #[cfg(windows)]
    fn the_printers_of_the_session_are_read() {
        let state = match read() {
            Ok(state) => state,
            Err(error) => {
                eprintln!(
                    "default_printer::the_printers_of_the_session_are_read: skipped, {error}"
                );
                return;
            }
        };
        let mut names: Vec<String> = state
            .printers
            .iter()
            .map(|name| name.to_lowercase())
            .collect();
        names.dedup();
        assert_eq!(names.len(), state.printers.len(), "{state:?}");
        if let Some(default) = &state.default {
            assert!(
                state
                    .printers
                    .iter()
                    .any(|name| default_printer::same_printer(name, default)),
                "{state:?}"
            );
        }
    }

    /// Puts back who manages the default printer and both default
    /// printers Windows keeps, the one it manages and the one of the user,
    /// when the test ends, also if it fails.
    #[cfg(windows)]
    struct Restore {
        managed_by_windows: bool,
        managed: Option<String>,
        own: Option<String>,
    }

    #[cfg(windows)]
    impl Restore {
        fn capture() -> io::Result<Self> {
            let state = read()?;
            set_managed_by_windows(!state.managed_by_windows)?;
            let other = read().map(|other| other.default);
            set_managed_by_windows(state.managed_by_windows)?;
            let other = other?;
            let (managed, own) = if state.managed_by_windows {
                (state.default, other)
            } else {
                (other, state.default)
            };
            Ok(Self {
                managed_by_windows: state.managed_by_windows,
                managed,
                own,
            })
        }
    }

    #[cfg(windows)]
    impl Drop for Restore {
        fn drop(&mut self) {
            for (managed, default) in [(true, &self.managed), (false, &self.own)] {
                let _ = set_managed_by_windows(managed);
                if let Some(default) = default {
                    let _ = set_default(default);
                }
            }
            let _ = set_managed_by_windows(self.managed_by_windows);
        }
    }

    /// Changes the default printer of the user and who manages it, and
    /// puts both back: only with `NETMORPH_TEST_DEFAULT_PRINTER=1`.
    #[test]
    #[cfg(windows)]
    fn the_default_printer_is_set_and_handed_back_to_windows() {
        use netmorph_core::activation::StepStatus;

        const TEST: &str = "default_printer::the_default_printer_is_set_and_handed_back_to_windows";
        if std::env::var_os("NETMORPH_TEST_DEFAULT_PRINTER").is_none_or(|value| value != "1") {
            eprintln!("{TEST}: skipped, set NETMORPH_TEST_DEFAULT_PRINTER=1 to run it");
            return;
        }
        let before = read().unwrap();
        // Local printers only: a printer of another computer may not answer.
        let local: Vec<&String> = before
            .printers
            .iter()
            .filter(|name| !name.starts_with(r"\\"))
            .collect();
        let Some(other) = local
            .iter()
            .find(|name| !before.is_default(name))
            .or(local.first())
        else {
            eprintln!("{TEST}: skipped, no local printer is installed");
            return;
        };
        let _restore = Restore::capture().unwrap();
        let applied = |setting: &DefaultPrinterSetting| {
            let outcome = apply(setting);
            (outcome.status, outcome.message.unwrap_or_default())
        };

        set_managed_by_windows(true).unwrap();
        assert!(read().unwrap().managed_by_windows);
        let setting = DefaultPrinterSetting::printer(other.to_uppercase());
        let (status, message) = applied(&setting);
        assert_eq!(status, StepStatus::Succeeded, "{message}");
        assert!(
            message.starts_with("Windows no longer manages the default printer"),
            "{message}"
        );
        let state = read().unwrap();
        assert!(!state.managed_by_windows);
        assert_eq!(state.default.as_ref(), Some(*other));
        assert_eq!(
            DefaultPrinterSetting::from_state(&state),
            Ok(DefaultPrinterSetting::printer(other.as_str()))
        );
        assert_eq!(applied(&setting).0, StepStatus::Skipped);

        let (status, message) =
            applied(&DefaultPrinterSetting::printer("netmorph-no-such-printer"));
        assert_eq!(status, StepStatus::Failed, "{message}");
        assert_eq!(read().unwrap(), state);

        let managed = DefaultPrinterSetting::managed_by_windows();
        let (status, message) = applied(&managed);
        assert_eq!(status, StepStatus::Succeeded, "{message}");
        assert_eq!(message, "Windows manages the default printer");
        assert!(read().unwrap().managed_by_windows);
        assert_eq!(applied(&managed).0, StepStatus::Skipped);
    }
}
