// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! `netmorph automation check`: reads once what the conditions of the
//! profiles ask for and shows which are met and which profile the
//! automatic activation of the app would choose.

use netmorph_core::automation::{self, Choice, Facts, SignedIn, Verdict};
use netmorph_core::command_line::ExitStatus;
use netmorph_core::condition::{LocalTime, Needs, Observed};
use netmorph_core::preferences::UserPreferences;
use netmorph_core::profile::ProfileDocument;
use netmorph_i18n::tr;
use netmorph_platform::conditions;

fn verdict_text(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Met => tr!("automation.met"),
        Verdict::NotMet => tr!("common.not-met"),
        Verdict::Unknown => tr!("automation.unknown"),
    }
}

/// What everything with conditions needs, also profiles whose conditions
/// are switched off: they are shown as well.
fn needs_of(document: &ProfileDocument) -> Needs {
    let mut needs = Needs::default();
    for profile in document.all_profiles() {
        for condition in profile.automation.iter().flat_map(|a| &a.conditions) {
            needs.add(condition);
        }
    }
    needs
}

/// The lines of the check: time and user, every profile with conditions in
/// the order of the profile file with the result of each condition, and
/// the profile the automation would choose.
pub fn check_lines(document: &ProfileDocument, facts: &Facts<'_>) -> Vec<String> {
    let time = facts.time.map_or_else(
        || tr!("automation.unknown").to_owned(),
        |LocalTime { weekday, time }| format!("{} {time}", weekday.label()),
    );
    let user = match facts.user {
        SignedIn::User(user) => user,
        SignedIn::Nobody => tr!("automation.nobody"),
        SignedIn::Unknown => tr!("automation.unknown"),
    };
    let mut lines = vec![tr!("automation.time-user", time, user)];
    lines.extend(
        facts
            .observed
            .problems
            .iter()
            .map(|problem| tr!("automation.warning", problem)),
    );
    let mut any = false;
    for profile in document.all_profiles() {
        let Some(automation) = &profile.automation else {
            continue;
        };
        any = true;
        let mode = match automation.match_mode {
            automation::MatchMode::All => tr!("automation.all"),
            automation::MatchMode::Any => tr!("automation.any"),
        };
        let result = if automation.apply {
            verdict_text(automation.evaluate(facts))
        } else {
            tr!("common.switched-off")
        };
        lines.push(String::new());
        lines.push(format!("{} ({mode}): {result}", profile.name));
        for condition in &automation.conditions {
            lines.push(format!(
                "  {:<8} {}",
                verdict_text(condition.evaluate(facts)),
                condition.describe()
            ));
        }
        if automation.conditions.is_empty() {
            lines.push(tr!("automation.no-conditions").to_owned());
        }
    }
    if !any {
        lines.push(tr!("automation.no-profile-has-conditions").to_owned());
        return lines;
    }
    lines.push(String::new());
    lines.push(match automation::choose(document, facts) {
        Choice::Profile(id) => tr!(
            "automation.the-automation-would-choose",
            id = document
                .find_profile(id)
                .map(|profile| profile.name.as_str())
                .unwrap_or_default()
        ),
        Choice::None => tr!("automation.the-automation-would-choose-no").to_owned(),
        Choice::Unknown => tr!("automation.the-automation-would-wait-conditions").to_owned(),
    });
    lines
}

/// Reads the computer and prints the check. Scans for access points and
/// pings if conditions ask for it, which takes a few seconds.
pub fn check(document: &ProfileDocument) -> ExitStatus {
    let adapters = netmorph_platform::adapters::list()
        .inspect_err(|error| eprintln!("netmorph: {error}"))
        .ok();
    let preferences = netmorph_platform::preferences_path()
        .map(|path| UserPreferences::load(&path))
        .unwrap_or_default();
    let needs = needs_of(document);
    let observed = Observed {
        pings: conditions::ping_all(&needs.pings),
        ..conditions::observe(&needs, true)
    };
    let user = conditions::user_name()
        .inspect_err(|error| eprintln!("netmorph: {error}"))
        .ok();
    let facts = Facts {
        adapters: adapters.as_deref(),
        hidden: &preferences.hidden_adapters,
        observed: &observed,
        time: conditions::local_time(),
        user: user.as_deref().into(),
    };
    for line in check_lines(document, &facts) {
        println!("{line}");
    }
    ExitStatus::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::automation::{Automation, Condition, MatchMode};
    use netmorph_core::condition::{
        PingCondition, Reachability, TimeCondition, TimeOfDay, UserCondition, Weekday,
    };
    use netmorph_core::profile::Profile;

    fn profile(name: &str, apply: bool, conditions: Vec<Condition>) -> Profile {
        let mut profile = Profile::new(name);
        profile.automation = Some(Automation {
            apply,
            match_mode: MatchMode::Any,
            conditions,
        });
        profile
    }

    fn ping(host: &str) -> Condition {
        Condition::Ping(PingCondition {
            host: host.to_owned(),
            state: Reachability::Reachable,
        })
    }

    #[test]
    fn the_check_lists_every_condition_and_the_choice() {
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                Profile::new("Manual"),
                profile("Off", false, vec![ping("10.0.0.9")]),
                profile(
                    "Plant",
                    true,
                    vec![
                        ping("10.0.0.1"),
                        ping("10.0.0.2"),
                        Condition::Time(TimeCondition {
                            days: [Weekday::Sat].into(),
                            from: TimeOfDay::default(),
                            to: TimeOfDay::default(),
                        }),
                        Condition::User(UserCondition {
                            name: "operator".to_owned(),
                        }),
                    ],
                ),
            ],
        };
        let needs = needs_of(&document);
        assert_eq!(needs.pings.len(), 3);
        let observed = Observed {
            pings: [("10.0.0.1".to_owned(), false)].into(),
            problems: vec!["The gateways cannot be read: no".to_owned()],
            ..Observed::default()
        };
        let facts = Facts {
            observed: &observed,
            time: Some(LocalTime {
                weekday: Weekday::Mon,
                time: TimeOfDay::new(9, 5).unwrap(),
            }),
            user: SignedIn::User(r"PLANT\operator"),
            ..Facts::UNKNOWN
        };
        assert_eq!(
            check_lines(&document, &facts),
            [
                r"Time: Mon 09:05   User: PLANT\operator",
                "Warning: The gateways cannot be read: no",
                "",
                "Off (any): switched off",
                "  unknown  10.0.0.9 answers a ping",
                "",
                "Plant (any): met",
                "  not met  10.0.0.1 answers a ping",
                "  unknown  10.0.0.2 answers a ping",
                "  not met  Sat",
                "  met      user operator signed in",
                "",
                "The automation would choose: Plant",
            ]
        );
        let lines = check_lines(&document, &Facts::UNKNOWN);
        assert_eq!(lines[0], "Time: unknown   User: unknown");
        assert!(
            lines
                .last()
                .unwrap()
                .starts_with("The automation would wait")
        );
        assert_eq!(
            check_lines(&ProfileDocument::default(), &Facts::UNKNOWN)[1],
            "No profile has conditions."
        );
    }
}
