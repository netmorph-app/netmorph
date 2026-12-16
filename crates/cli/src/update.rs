// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! `netmorph update`: shows and looks for new versions of netmorph, installs
//! them through the service and sets whether the service looks for them once
//! a day.

use std::time::Duration;

use clap::Subcommand;
use netmorph_core::command_line::ExitStatus;
use netmorph_i18n::tr;
use netmorph_platform::client::ServiceConnection;
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::connection::CallError;
use netmorph_protocol::message::{InstallUpdate, UpdateSettings, UpdateSource, Updates};

use crate::{REQUEST_TIMEOUT, Switch, local_time, report_unavailable, with_connection};

/// How long a check waits; the service asks the server in the meantime.
const CHECK_TIMEOUT: Duration = Duration::from_secs(3 * 60);

/// How long an installation waits; the service loads the version first.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// What `netmorph update` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
pub enum UpdateAction {
    /// Shows the installed version, where updates come from and what the
    /// last check of the service found.
    Status,
    /// Looks for a new version now. Nothing is loaded or installed.
    Check,
    /// Looks for a new version and installs it through the service, without
    /// administrator rights. The service restarts; the app ends and starts
    /// again.
    Install,
    /// Shows or sets whether the service looks for a new version once a
    /// day. The setting is one for the computer.
    DailyCheck {
        /// Switch it on or off. Without, the setting is shown.
        #[arg(value_enum)]
        state: Option<Switch>,
    },
}

pub fn run(action: UpdateAction) -> ExitStatus {
    with_connection(|mut connection| async move {
        let limit = match action {
            UpdateAction::Status | UpdateAction::DailyCheck { .. } => REQUEST_TIMEOUT,
            UpdateAction::Check | UpdateAction::Install => CHECK_TIMEOUT,
        };
        let call = request(&mut connection, action);
        let updates = match answer(limit, call).await {
            Ok(updates) => updates,
            Err(status) => return status,
        };
        match action {
            UpdateAction::DailyCheck { .. } => {
                println!("{}", daily_check_line(&updates));
                return ExitStatus::Success;
            }
            UpdateAction::Status => {
                for line in lines(&updates) {
                    println!("{line}");
                }
                println!("{}", daily_check_line(&updates));
            }
            UpdateAction::Check | UpdateAction::Install => {
                for line in lines(&updates) {
                    println!("{line}");
                }
            }
        }
        if let Some(problem) = &updates.problem {
            eprintln!("netmorph: {problem}");
            // The problem of an earlier check is part of the status.
            if action != UpdateAction::Status {
                return ExitStatus::Failed;
            }
        }
        match updates.available {
            Some(version) if action == UpdateAction::Install => {
                install(&mut connection, version).await
            }
            _ => ExitStatus::Success,
        }
    })
}

/// The program ends right after the answer, because Setup replaces it.
async fn install(connection: &mut ServiceConnection, version: String) -> ExitStatus {
    println!("{}", tr!("update.loading-the-update"));
    let args = InstallUpdate {
        version,
        show_window: false,
    };
    match answer(INSTALL_TIMEOUT, connection.install_update(args)).await {
        Ok(_) => {
            println!("{}", tr!("update.setup-runs"));
            ExitStatus::Success
        }
        Err(status) => status,
    }
}

async fn request(
    connection: &mut ServiceConnection,
    action: UpdateAction,
) -> Result<Updates, CallError> {
    match action {
        UpdateAction::Status | UpdateAction::DailyCheck { state: None } => {
            connection.updates().await
        }
        UpdateAction::Check | UpdateAction::Install => connection.check_for_updates().await,
        UpdateAction::DailyCheck { state: Some(state) } => {
            connection
                .save_update_settings(UpdateSettings {
                    automatic_check: state == Switch::On,
                })
                .await
        }
    }
}

/// Waits for an answer and reports a failure.
async fn answer(
    limit: Duration,
    call: impl Future<Output = Result<Updates, CallError>>,
) -> Result<Updates, ExitStatus> {
    match tokio::time::timeout(limit, call).await {
        Err(_) => Err(report_unavailable(&ServiceUnavailable::NotResponding)),
        Ok(Err(error)) => {
            eprintln!("netmorph: {error}");
            Err(ExitStatus::Failed)
        }
        Ok(Ok(updates)) => Ok(updates),
    }
}

/// The line about the daily check, which a policy switches off as well.
pub fn daily_check_line(updates: &Updates) -> String {
    let on = updates.automatic_check && updates.source != UpdateSource::Off;
    tr!(
        "update.daily-check",
        state = if on {
            tr!("common.on-lower")
        } else {
            tr!("common.off-lower")
        }
    )
}

/// The source and what the last check found.
pub fn lines(updates: &Updates) -> Vec<String> {
    let installed = &updates.installed;
    let mut lines = vec![match &updates.source {
        UpdateSource::Releases => tr!("update.installed-from-releases", installed),
        UpdateSource::Folder { path } => tr!("update.installed-from-folder", installed, path),
        UpdateSource::Off => tr!("update.installed-and-off", installed),
    }];
    if let Some(version) = &updates.available {
        lines.push(tr!("update.version-is-available", version));
    } else if updates.source != UpdateSource::Off
        && let Some(time) = &updates.last_check
    {
        lines.push(tr!("update.up-to-date-checked", time = local_time(time)));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn updates(source: UpdateSource, available: Option<&str>) -> Updates {
        Updates {
            installed: "0.1.0".to_owned(),
            source,
            automatic_check: true,
            last_check: None,
            available: available.map(str::to_owned),
            problem: None,
            installing: false,
        }
    }

    #[test]
    fn the_lines_name_source_and_version() {
        let found = updates(UpdateSource::Releases, Some("0.2.0"));
        assert_eq!(
            lines(&found),
            [
                "netmorph 0.1.0, updates come from the releases on GitHub.",
                "netmorph 0.2.0 is available",
            ]
        );
        assert_eq!(
            daily_check_line(&found),
            "Daily check for a new version: on"
        );
        // Nobody looked yet.
        assert_eq!(lines(&updates(UpdateSource::Releases, None)).len(), 1);

        let off = updates(UpdateSource::Off, None);
        assert_eq!(
            lines(&off),
            ["netmorph 0.1.0. Updates are switched off by a policy."]
        );
        assert_eq!(daily_check_line(&off), "Daily check for a new version: off");
    }
}
