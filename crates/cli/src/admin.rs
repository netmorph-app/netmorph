// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! `netmorph admin`: shows, unlocks and locks the administration mode and
//! sets or removes the administrator password. What is protected is chosen
//! in the app.

use std::io::IsTerminal as _;
use std::time::Duration;

use clap::Subcommand;
use netmorph_core::administration::{Rules, password_problem};
use netmorph_core::command_line::ExitStatus;
use netmorph_core::profile::ProfileDocument;
use netmorph_i18n::tr;
use netmorph_platform::client::{ServiceConnection, read_rules};
use netmorph_platform::password_prompt;
use netmorph_protocol::ServiceUnavailable;
use netmorph_protocol::connection::CallError;
use netmorph_protocol::message::{Administration, AdministrationState, Password};

use crate::{read_profiles, report_unavailable, with_connection};

/// How long a request waits. Wrong passwords of all callers are answered
/// one after the other.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// What `netmorph admin` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
pub enum AdminAction {
    /// Shows whether the administration mode is on and locked, and what it
    /// protects.
    Status,
    /// Asks for the administrator password and unlocks the administration
    /// mode for this user in this session, in the app as well. It locks
    /// again after 10 minutes without use. Without a console the password
    /// is read from stdin.
    Unlock,
    /// Locks the administration mode again.
    Lock,
    /// Sets the administrator password, which switches the administration
    /// mode on, or changes it. Changing it needs the unlocked mode or
    /// administrator rights.
    SetPassword,
    /// Removes the administrator password with everything it protects.
    /// Needs the unlocked mode or, if the password is forgotten,
    /// administrator rights.
    RemovePassword,
}

pub fn run(action: AdminAction) -> ExitStatus {
    // Asked before connecting, so that no connection waits for the user.
    let password = match action {
        AdminAction::Unlock => password_prompt::read(tr!("common.administrator-password")),
        AdminAction::SetPassword => new_password(),
        _ => Ok(String::new()),
    };
    let password = match password {
        Ok(password) => Password::new(password),
        Err(error) => {
            eprintln!("netmorph: {error}");
            return ExitStatus::Failed;
        }
    };
    with_connection(|mut connection| async move {
        let call = request(&mut connection, action, password);
        let administration = match tokio::time::timeout(REQUEST_TIMEOUT, call).await {
            Err(_) => return report_unavailable(&ServiceUnavailable::NotResponding),
            Ok(Err(error)) => {
                eprintln!("netmorph: {error}");
                return ExitStatus::Failed;
            }
            Ok(Ok(administration)) => administration,
        };
        let rules = match read_rules(&administration) {
            Ok(rules) => rules,
            Err(error) => {
                eprintln!("netmorph: {}", tr!("admin.the-rules-cannot-be-read", error));
                return ExitStatus::Failed;
            }
        };
        println!("{}", state_line(&administration.state));
        if action == AdminAction::Status && administration.state != AdministrationState::Off {
            // The names of the locked profiles.
            let document = if rules.locked_profiles.is_empty() {
                ProfileDocument::default()
            } else {
                match read_profiles(&mut connection).await {
                    Ok(document) => document,
                    Err(status) => return status,
                }
            };
            for line in rule_lines(&rules, &document) {
                println!("{line}");
            }
        }
        ExitStatus::Success
    })
}

async fn request(
    connection: &mut ServiceConnection,
    action: AdminAction,
    password: Password,
) -> Result<Administration, CallError> {
    match action {
        AdminAction::Status => connection.administration().await,
        AdminAction::Unlock => connection.unlock_administration(password).await,
        AdminAction::Lock => connection.lock_administration().await,
        AdminAction::SetPassword => connection.set_administrator_password(password).await,
        AdminAction::RemovePassword => connection.remove_administrator_password().await,
    }
}

/// Asks for a new password, in the console twice.
fn new_password() -> std::io::Result<String> {
    let password = password_prompt::read(tr!("admin.new-administrator-password"))?;
    if let Some(problem) = password_problem(&password) {
        return Err(std::io::Error::other(problem));
    }
    if std::io::stdin().is_terminal()
        && password_prompt::read(tr!("common.repeat-the-password"))? != password
    {
        return Err(std::io::Error::other(tr!("common.the-passwords-differ")));
    }
    Ok(password)
}

fn state_line(state: &AdministrationState) -> String {
    match state {
        AdministrationState::Off => tr!("admin.administration-mode-off").to_owned(),
        AdministrationState::Locked => tr!("admin.administration-mode-locked").to_owned(),
        AdministrationState::Unlocked => tr!("admin.administration-mode-unlocked").to_owned(),
        AdministrationState::Damaged { reason } => {
            tr!("admin.administration-mode-everything-is-protected", reason)
        }
    }
}

/// What the rules protect, one line per kind.
fn rule_lines(rules: &Rules, document: &ProfileDocument) -> Vec<String> {
    let line = |label: &str, names: Vec<&str>| {
        let names = if names.is_empty() {
            tr!("common.none").to_owned()
        } else {
            names.join(", ")
        };
        format!("{label}: {names}")
    };
    vec![
        line(
            tr!("admin.protected"),
            rules.protected.iter().map(|p| p.label()).collect(),
        ),
        line(
            tr!("common.locked-profiles"),
            rules
                .locked_profiles
                .iter()
                .filter_map(|id| document.find_profile(*id))
                .map(|profile| profile.name.as_str())
                .collect(),
        ),
        line(
            tr!("admin.restricted-categories"),
            rules
                .restricted_categories
                .iter()
                .map(|category| category.label())
                .collect(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use netmorph_core::administration::{Category, Protection};
    use netmorph_core::profile::{ItemId, Profile};

    #[test]
    fn the_rules_are_listed_with_the_names_of_the_profiles() {
        let line = Profile::new("Line 1");
        let rules = Rules {
            protected: BTreeSet::from([Protection::Settings, Protection::Exit]),
            locked_profiles: BTreeSet::from([line.id, ItemId::random()]),
            restricted_categories: BTreeSet::from([Category::Hosts]),
        };
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![line],
        };
        assert_eq!(
            rule_lines(&rules, &document),
            [
                "Protected: Exit, Program settings",
                "Locked profiles: Line 1",
                "Restricted categories: Hosts file",
            ]
        );
        assert_eq!(
            rule_lines(&Rules::default(), &document)[0],
            "Protected: none"
        );
    }
}
