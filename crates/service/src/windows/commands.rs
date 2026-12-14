// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Commands `install`, `uninstall`, `start` and `stop`.

use std::io;
use std::process::ExitCode;
use std::time::Duration;

use netmorph_platform::{scm, security};
use netmorph_protocol::SERVICE_NAME;

use crate::{Command, exit};

/// How long the commands wait for the service to start or stop.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Name shown in the services console.
const DISPLAY_NAME: &str = "netmorph Service";

/// Description shown in the services console.
const DESCRIPTION: &str = "Applies the network profiles of netmorph with administrator rights.";

/// Runs a command. Prints nothing on success and the error on stderr.
pub fn run(command: Command) -> ExitCode {
    match security::is_elevated_admin() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!(
                "netmorph-service: this command needs administrator rights; run it from an \
                 elevated prompt."
            );
            return ExitCode::from(exit::NOT_ADMIN);
        }
        Err(error) => {
            eprintln!("netmorph-service: cannot check administrator rights: {error}");
            return ExitCode::from(exit::FAILURE);
        }
    }
    let result = match command {
        Command::Install {
            allow_unprotected_location,
        } => install(allow_unprotected_location),
        Command::Uninstall => scm::uninstall(SERVICE_NAME, TIMEOUT),
        Command::Start => scm::start(SERVICE_NAME, TIMEOUT),
        Command::Stop => scm::stop(SERVICE_NAME, TIMEOUT),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("netmorph-service: {error}");
            ExitCode::from(exit::FAILURE)
        }
    }
}

fn install(allow_unprotected_location: bool) -> io::Result<()> {
    let executable = std::env::current_exe()?;
    if !allow_unprotected_location && !security::is_protected_location(&executable)? {
        return Err(io::Error::other(format!(
            "{} is not below %ProgramFiles%. Whoever can replace the program of the service \
             runs code as SYSTEM. On a development machine use --allow-unprotected-location.",
            executable.display()
        )));
    }
    scm::install(
        &scm::InstallConfig {
            name: SERVICE_NAME.to_owned(),
            display_name: DISPLAY_NAME.to_owned(),
            description: DESCRIPTION.to_owned(),
            executable,
        },
        TIMEOUT,
    )
}
