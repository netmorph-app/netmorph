// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Windows part of the service: commands, service runtime and pipe server.

mod commands;
mod runtime;
mod server;

use std::process::ExitCode;

use crate::Command;

/// Runs the command, or the service without one.
pub fn run(command: Option<Command>) -> ExitCode {
    match command {
        None => runtime::run(),
        Some(command) => commands::run(command),
    }
}
