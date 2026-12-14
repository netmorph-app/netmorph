// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! User interface `netmorph-app`: main window and tray icon.
//!
//! Runs without administrator rights. State and logic of the interface live in
//! `netmorph-ui`; this program only binds GPUI views and the Windows tray to it.

// No console window for the user interface in release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;
use netmorph_core::command_line::ExitStatus;

#[cfg(windows)]
mod gui;

/// Text at the end of the help.
const AFTER_HELP: &str = "\
Profiles are named by name (case is ignored) or ID; a name that starts \
with '-' only by its ID. If one is not found, none is activated.

Windows shells do not wait for programs with windows. To get the exit \
code, wait explicitly, e.g. start /wait \"\" netmorph-app.exe --activate \
Office --silent

Exit codes of --activate:
  0  success: every step succeeded or was unchanged
  1  warning
  2  a step failed or a profile could not be activated
  3  canceled
  4  service not available or profiles not readable, nothing activated
  5  profile not found or name ambiguous, nothing activated
  6  wrong arguments";

/// User interface of netmorph.
#[derive(Debug, Parser)]
#[command(
    name = "netmorph-app",
    version = netmorph_core::VERSION,
    long_version = netmorph_core::long_version(),
    after_help = AFTER_HELP
)]
struct Args {
    /// Start minimized with the tray icon only, without the main window, as
    /// at the start with Windows.
    #[arg(long, conflicts_with = "activate")]
    tray: bool,
    /// Activate the profiles one after the other in a process of its own,
    /// then end with the result as exit code. A running instance with tray
    /// icon stays as it is. Without --notify or --silent the activation
    /// dialog shows each profile at the bottom right of the screen.
    #[arg(long, num_args = 1.., value_name = "PROFILE")]
    activate: Vec<String>,
    /// With --activate: no window, a Windows notification with the result
    /// at the end.
    #[arg(long, requires = "activate", conflicts_with = "silent")]
    notify: bool,
    /// With --activate: nothing is shown, the result is only in the exit
    /// code and in the log of the service.
    #[arg(long, requires = "activate")]
    silent: bool,
}

fn main() -> ExitCode {
    #[cfg(windows)]
    gui::attach_parent_console();
    let args = match Args::try_parse_from(with_help_aliases(std::env::args_os())) {
        Ok(args) => args,
        Err(error) => {
            // Help and version are no error.
            let status = if error.use_stderr() {
                ExitStatus::Usage
            } else {
                ExitStatus::Success
            };
            show_parse_result(&error);
            return ExitCode::from(status.code());
        }
    };
    run(&args)
}

/// The arguments with `-?` and `/?` as `--help`, as usual under Windows.
fn with_help_aliases(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    args.into_iter()
        .map(|arg| {
            if arg == "-?" || arg == "/?" {
                OsString::from("--help")
            } else {
                arg
            }
        })
        .collect()
}

/// Help, version or an error of the arguments: on the console if there is
/// one, otherwise in a message window, e.g. when started from a shortcut.
fn show_parse_result(error: &clap::Error) {
    #[cfg(windows)]
    if !gui::has_console() {
        let kind = if error.use_stderr() {
            gui::MessageKind::Error
        } else {
            gui::MessageKind::Information
        };
        gui::show_message(error.render().to_string().trim_end(), kind);
        return;
    }
    let _ = error.print();
}

#[cfg(windows)]
fn run(args: &Args) -> ExitCode {
    if args.activate.is_empty() {
        return gui::run(args.tray);
    }
    let display = if args.notify {
        gui::command_line::Display::Notify
    } else if args.silent {
        gui::command_line::Display::Silent
    } else {
        gui::command_line::Display::Dialog
    };
    ExitCode::from(gui::command_line::run(&args.activate, display).code())
}

#[cfg(not(windows))]
fn run(_args: &Args) -> ExitCode {
    eprintln!(
        "netmorph-app {}: the user interface is only available on Windows.",
        netmorph_core::VERSION
    );
    ExitCode::from(ExitStatus::Failed.code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from(with_help_aliases(
            std::iter::once("netmorph-app")
                .chain(args.iter().copied())
                .map(OsString::from),
        ))
    }

    #[test]
    fn command_line_definition_is_valid() {
        Args::command().debug_assert();
    }

    #[test]
    fn activate_takes_several_profiles_and_a_display() {
        let args = parse(&["--activate", "Office", "Line 1", "--notify"]).unwrap();
        assert_eq!(args.activate, ["Office", "Line 1"]);
        assert!(args.notify && !args.silent && !args.tray);
        let args = parse(&["--silent", "--activate", "Office"]).unwrap();
        assert!(args.silent);
        let args = parse(&["--tray"]).unwrap();
        assert!(args.tray && args.activate.is_empty());
    }

    #[test]
    fn wrong_combinations_are_usage_errors() {
        for args in [
            &["--activate"][..],
            &["--notify"],
            &["--activate", "Office", "--notify", "--silent"],
            &["--tray", "--activate", "Office"],
            &["--color"],
        ] {
            let error = parse(args).expect_err("error");
            assert!(error.use_stderr(), "{args:?}");
        }
    }

    #[test]
    fn help_has_windows_aliases() {
        for alias in ["-?", "/?", "-h", "--help"] {
            let error = parse(&[alias]).expect_err("help");
            assert!(!error.use_stderr(), "{alias}");
            assert!(error.to_string().contains("Exit codes of --activate"));
        }
    }
}
