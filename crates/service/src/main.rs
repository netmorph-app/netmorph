// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Service `netmorph-service`.
//!
//! Runs as LocalSystem and applies the system settings of a profile. Without
//! arguments the program is the service itself, as the service control
//! manager starts it; outside the service control manager it runs in the
//! console for debugging. With a command it installs, removes, starts or
//! stops the service. Design: docs/architecture.md#connection-to-the-service.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

// Used by the Windows service only; tested on every system.
#[cfg_attr(not(windows), allow(dead_code))]
mod administration;
#[cfg_attr(not(windows), allow(dead_code))]
mod automation;
#[cfg_attr(not(windows), allow(dead_code))]
mod central;
#[cfg_attr(not(windows), allow(dead_code))]
mod handler;
#[cfg_attr(not(windows), allow(dead_code))]
mod prelogon;
#[cfg_attr(not(windows), allow(dead_code))]
mod system;
#[cfg(windows)]
mod windows;

/// Exit codes of the program.
#[cfg_attr(not(windows), allow(dead_code))]
mod exit {
    /// An error, printed to stderr.
    pub const FAILURE: u8 = 1;
    /// The command needs administrator rights.
    pub const NOT_ADMIN: u8 = 5;
}

/// Privileged service of netmorph.
///
/// Without a command the program runs the service. The commands need
/// administrator rights and print nothing on success.
#[derive(Debug, Parser)]
#[command(
    name = "netmorph-service",
    version = netmorph_core::VERSION,
    long_version = netmorph_core::long_version()
)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
enum Command {
    /// Installs the service, or updates an installed one, and starts it.
    Install {
        /// Allows a program folder outside %ProgramFiles%. Only for
        /// development machines: whoever can replace the program runs code as
        /// SYSTEM.
        #[arg(long)]
        allow_unprotected_location: bool,
    },
    /// Stops and removes the service. Succeeds if it is not installed.
    Uninstall,
    /// Starts the service and waits until it runs.
    Start,
    /// Stops the service and waits until it has stopped.
    Stop,
}

fn main() -> ExitCode {
    let args = Args::parse();
    run(args.command)
}

#[cfg(windows)]
fn run(command: Option<Command>) -> ExitCode {
    windows::run(command)
}

#[cfg(not(windows))]
fn run(_command: Option<Command>) -> ExitCode {
    eprintln!(
        "netmorph-service {}: the service is only available on Windows.",
        netmorph_core::VERSION
    );
    ExitCode::from(exit::FAILURE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn command_line_definition_is_valid() {
        Args::command().debug_assert();
    }

    #[test]
    fn no_command_runs_the_service() {
        let args = Args::try_parse_from(["netmorph-service"]).unwrap();
        assert_eq!(args.command, None);
    }

    #[test]
    fn install_takes_the_location_flag() {
        let args = Args::try_parse_from([
            "netmorph-service",
            "install",
            "--allow-unprotected-location",
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Some(Command::Install {
                allow_unprotected_location: true
            })
        );
    }

    #[test]
    fn unknown_command_is_a_usage_error() {
        let error = Args::try_parse_from(["netmorph-service", "run-program"]).unwrap_err();
        assert_eq!(error.exit_code(), 2);
    }
}
