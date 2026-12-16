// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! `netmorph deploy`: takes over profiles and settings prepared for many
//! computers and writes the settings of this one for them. Setup and
//! software deployment run it. Details in `docs/deployment.md`.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Subcommand;
use netmorph_core::command_line::ExitStatus;
use netmorph_core::deployment::read_settings;
use netmorph_core::exchange;
use netmorph_core::format::Format;
use netmorph_core::profile::ProfileDocument;
use netmorph_i18n::tr;
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::connection::CallError;
use netmorph_protocol::message::{DeployedProfiles, Deployment};
use serde_json::{Map, Value};

use crate::{count_profiles, report_unavailable, with_connection};

/// How long a request waits. The service may have to encrypt the profiles
/// with all backups.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// What `netmorph deploy` does.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum DeployAction {
    /// Takes over the profiles and settings of files. Checks both files
    /// first; if one is invalid, nothing is changed. Can be repeated.
    Apply {
        /// File written by "netmorph export". The profiles keep their IDs.
        /// Left out if the computer has groups or profiles of its own.
        #[arg(long, value_name = "FILE", required_unless_present = "settings")]
        profiles: Option<PathBuf>,
        /// File written by "netmorph deploy export-settings". Settings
        /// missing in the file stay as they are.
        #[arg(long, value_name = "FILE")]
        settings: Option<PathBuf>,
    },
    /// Writes the settings the service keeps for this computer to a file
    /// for "netmorph deploy apply": the automatic activation before
    /// sign-in, the daily check for a new version, the encryption of the
    /// profile file and the administration mode with the hash of the
    /// administrator password.
    ExportSettings {
        /// File to write, `-` for stdout.
        file: PathBuf,
        /// Overwrite the file if it exists.
        #[arg(long)]
        force: bool,
    },
}

pub fn run(action: &DeployAction) -> ExitStatus {
    match action {
        DeployAction::Apply { profiles, settings } => {
            apply(profiles.as_deref(), settings.as_deref())
        }
        DeployAction::ExportSettings { file, force } => export_settings(file, *force),
    }
}

fn apply(profiles: Option<&Path>, settings: Option<&Path>) -> ExitStatus {
    // Read here, so that the service opens no file a caller names.
    let deployment = match read(profiles, settings) {
        Ok(deployment) => deployment,
        Err(error) => {
            eprintln!("netmorph: {error}");
            eprintln!("netmorph: {}", tr!("deploy.nothing-was-changed"));
            return ExitStatus::Failed;
        }
    };
    with_connection(|mut connection| async move {
        let with_settings = deployment.settings.is_some();
        let call = connection.apply_deployment(deployment);
        match tokio::time::timeout(REQUEST_TIMEOUT, call).await {
            Err(_) => report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => failed(&error),
            Ok(Ok(result)) => {
                if let Some(profiles) = result.profiles {
                    println!("{}", profiles_line(profiles));
                }
                if with_settings {
                    println!("{}", tr!("deploy.settings-applied"));
                }
                ExitStatus::Success
            }
        }
    })
}

/// Reads the files. The error names the file.
fn read(profiles: Option<&Path>, settings: Option<&Path>) -> Result<Deployment, String> {
    let of_file = |path: &Path, error: String| format!("'{}': {error}", path.display());
    let profiles = profiles
        .map(|path| {
            exchange::read_file(path)
                .and_then(|document| content(&document))
                .map_err(|error| of_file(path, error))
        })
        .transpose()?;
    let settings = settings
        .map(|path| {
            std::fs::read(path)
                .map_err(|error| tr!("common.the-file-cannot-be-read", error))
                .and_then(|bytes| read_settings(&bytes))
                .map_err(|error| of_file(path, error))
        })
        .transpose()?;
    Ok(Deployment { profiles, settings })
}

/// The document as the service expects it.
fn content(document: &ProfileDocument) -> Result<Map<String, Value>, String> {
    let text = Format::CURRENT
        .to_json(document)
        .map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

fn profiles_line(profiles: DeployedProfiles) -> String {
    match profiles {
        DeployedProfiles::Added(count) => {
            let count = usize::try_from(count).unwrap_or(usize::MAX);
            tr!("deploy.added", profiles = count_profiles(count))
        }
        DeployedProfiles::Kept => tr!("deploy.profiles-left-out-the-computer").to_owned(),
    }
}

fn export_settings(file: &Path, force: bool) -> ExitStatus {
    with_connection(|mut connection| async move {
        let call = connection.deployment_settings();
        let settings = match tokio::time::timeout(REQUEST_TIMEOUT, call).await {
            Err(_) => return report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => return failed(&error),
            Ok(Ok(settings)) => settings,
        };
        let with_password = settings.contains_key("administration");
        let mut text = match serde_json::to_string_pretty(&Value::Object(settings)) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("netmorph: {error}");
                return ExitStatus::Failed;
            }
        };
        text.push('\n');
        if file == Path::new("-") {
            print!("{text}");
        } else {
            if let Err(error) = exchange::write_file(file, &text, force) {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    eprintln!(
                        "netmorph: {}",
                        tr!(
                            "common.exists-already-force-overwrites-it",
                            file = file.display()
                        )
                    );
                } else {
                    eprintln!(
                        "netmorph: {}",
                        tr!("common.cannot-write", file = file.display(), error)
                    );
                }
                return ExitStatus::Failed;
            }
            println!(
                "{}",
                tr!("deploy.settings-exported-to", file = file.display())
            );
        }
        if with_password {
            eprintln!("netmorph: {}", tr!("deploy.the-file-holds-the-hash"));
        }
        ExitStatus::Success
    })
}

fn failed(error: &CallError) -> ExitStatus {
    eprintln!("netmorph: {error}");
    ExitStatus::Failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    use crate::{Cli, Command};

    fn parse(arguments: &[&str]) -> Result<DeployAction, clap::Error> {
        let arguments = ["netmorph", "deploy"].iter().chain(arguments);
        match Cli::try_parse_from(arguments)?.command {
            Command::Deploy { action } => Ok(action),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn apply_needs_at_least_one_file() {
        assert!(parse(&["apply"]).is_err());
        for (arguments, profiles, settings) in [
            (&["--profiles", "p"][..], Some("p"), None),
            (&["--settings", "s"], None, Some("s")),
            (
                &["--profiles", "p", "--settings", "s"],
                Some("p"),
                Some("s"),
            ),
        ] {
            let arguments = [&["apply"], arguments].concat();
            assert_eq!(
                parse(&arguments).unwrap(),
                DeployAction::Apply {
                    profiles: profiles.map(PathBuf::from),
                    settings: settings.map(PathBuf::from),
                }
            );
        }
    }

    #[test]
    fn an_unreadable_file_is_named() {
        let missing = Path::new("missing.json");
        for (profiles, settings) in [(Some(missing), None), (None, Some(missing))] {
            let error = read(profiles, settings).unwrap_err();
            assert!(error.starts_with("'missing.json': "), "{error}");
        }
    }

    #[test]
    fn the_result_tells_what_happened_to_the_profiles() {
        assert_eq!(profiles_line(DeployedProfiles::Added(1)), "1 profile added");
        assert!(profiles_line(DeployedProfiles::Kept).contains("left out"));
    }
}
