// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Automatic activation before sign-in: what the service does with the
//! engine of `netmorph_core::automation` while nobody is signed in.
//!
//! [`PreLogon`] is asked every second with what the service knows. It
//! answers with [`Action`]s: lines for the log and the profile to activate.
//! It acts only while the setting of the computer is on and no session has
//! a user; with a user signed in the automatic activation belongs to the
//! app of that user. Times are milliseconds of any monotonic clock. Details
//! in `docs/automation.md#activation-before-sign-in`.

use std::collections::BTreeSet;

use netmorph_core::adapter::{AdapterId, NetworkAdapter};
use netmorph_core::automation::{self, Choice, Decision, Engine, Facts, SignedIn};
use netmorph_core::condition::{LocalTime, Observed};
use netmorph_core::log::Level;
use netmorph_core::profile::{ItemId, ProfileDocument};
use netmorph_protocol::message::{ActivationReport, StepStatus};

/// Category of the log entries of the automatic activation before sign-in.
pub const CATEGORY: &str = "automation";

/// Time conditions have to stay unknown before the log names them. Right
/// after the start of the computer parts are still being read.
pub const UNKNOWN_LOG_MS: u64 = 30_000;

/// What the service knows when the runner is asked.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    /// The setting of the computer.
    pub enabled: bool,
    /// The users signed in, or why they cannot be read; `None` until they
    /// have been read.
    pub signed_in: Option<Result<&'a [String], &'a str>>,
    /// The profiles, `None` if they are not loaded.
    pub document: Option<&'a ProfileDocument>,
    /// The network adapters, `None` until they have been read.
    pub adapters: Option<&'a [NetworkAdapter]>,
    /// What was read for the conditions on Wi-Fi, networks, gateways, VPN
    /// and pings.
    pub observed: &'a Observed,
    /// Day and time of the computer, `None` if unknown.
    pub time: Option<LocalTime>,
    /// Whether an activation runs, whoever started it.
    pub busy: bool,
}

/// What the service does for the runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Write a line to the log.
    Log(Level, String),
    /// Activate the profile and answer with [`PreLogon::started`] and
    /// [`PreLogon::finished`], or with [`PreLogon::refused`].
    Activate(ItemId),
}

fn info(text: String) -> Action {
    Action::Log(Level::Info, text)
}

/// The profile the runner asked to activate.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    id: ItemId,
    name: String,
    conditions: String,
}

/// The automatic activation of the service.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreLogon {
    /// Whether the runner acts: the setting is on and nobody is signed in.
    active: bool,
    engine: Engine,
    asked: Option<Asked>,
    /// Whether the refusal of the activation asked for is in the log.
    refusal_logged: bool,
    /// Whether the log says that the sessions cannot be read.
    sessions_logged: bool,
    /// Since when conditions cannot be told.
    unknown_since: Option<u64>,
    /// The line about conditions that cannot be told that is in the log.
    unknown_logged: Option<String>,
    /// What could not be read and is in the log.
    problems_logged: Vec<String>,
}

impl PreLogon {
    /// A runner with this engine. A sign-out starts with the default
    /// engine again.
    pub fn new(engine: Engine) -> Self {
        Self {
            engine,
            ..Self::default()
        }
    }

    /// Whether the runner acts right now.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Starts or ends acting. Started, the engine begins anew: the first
    /// profile whose conditions are met is activated, also if it was
    /// activated before.
    fn set_active(&mut self, inputs: &Inputs<'_>, actions: &mut Vec<Action>) {
        let active = inputs.enabled && matches!(inputs.signed_in, Some(Ok([])));
        match inputs.signed_in {
            Some(Err(error)) if inputs.enabled => {
                if !self.sessions_logged {
                    self.sessions_logged = true;
                    actions.push(Action::Log(
                        Level::Warning,
                        format!(
                            "Nothing is activated before sign-in: who is signed in cannot be \
                             read: {error}"
                        ),
                    ));
                }
            }
            _ => self.sessions_logged = false,
        }
        if active == self.active {
            return;
        }
        *self = Self {
            active,
            sessions_logged: self.sessions_logged,
            ..Self::default()
        };
        if active {
            actions.push(info(
                "Nobody is signed in: profiles are activated automatically".to_owned(),
            ));
        } else if let (true, Some(Ok(users))) = (inputs.enabled, inputs.signed_in) {
            actions.push(info(format!(
                "{} signed in: the automatic activation before sign-in rests",
                users.join(", ")
            )));
        }
    }

    /// Checks the conditions with what the service knows now.
    pub fn tick(&mut self, now: u64, inputs: &Inputs<'_>) -> Vec<Action> {
        let mut actions = Vec::new();
        self.set_active(inputs, &mut actions);
        if !self.active {
            return actions;
        }
        let Some(document) = inputs.document else {
            return actions;
        };
        // What cannot be read goes to the log once, and again after it
        // could be read in between.
        for problem in &inputs.observed.problems {
            if !self.problems_logged.contains(problem) {
                actions.push(Action::Log(Level::Warning, problem.clone()));
            }
        }
        self.problems_logged.clone_from(&inputs.observed.problems);
        // Hidden adapters are a preference of a user; before sign-in every
        // adapter counts.
        let hidden = BTreeSet::<AdapterId>::new();
        let facts = Facts {
            adapters: inputs.adapters,
            hidden: &hidden,
            observed: inputs.observed,
            time: inputs.time,
            user: SignedIn::Nobody,
        };
        let choice = automation::choose(document, &facts);
        if choice == Choice::Unknown {
            let since = *self.unknown_since.get_or_insert(now);
            if now.saturating_sub(since) >= UNKNOWN_LOG_MS
                && let Some((id, conditions)) = automation::waiting_for(document, &facts)
            {
                let line = format!(
                    "Nothing is activated while the conditions of {} cannot be checked: {}",
                    name(document, id),
                    conditions.join(", ")
                );
                if self.unknown_logged.as_ref() != Some(&line) {
                    actions.push(Action::Log(Level::Warning, line.clone()));
                    self.unknown_logged = Some(line);
                }
            }
        } else {
            self.unknown_since = None;
            self.unknown_logged = None;
        }
        match self.engine.step(now, choice, inputs.busy) {
            None => {}
            Some(Decision::Activate(id)) => {
                let Some(profile) = document.find_profile(id) else {
                    return actions;
                };
                let asked = Asked {
                    id,
                    name: profile.name.clone(),
                    conditions: profile
                        .automation
                        .as_ref()
                        .map(automation::Automation::describe)
                        .unwrap_or_default(),
                };
                if self.asked.as_ref() != Some(&asked) {
                    self.refusal_logged = false;
                }
                self.asked = Some(asked);
                actions.push(Action::Activate(id));
            }
            Some(Decision::Released(id)) => actions.push(info(format!(
                "The conditions of {} are not met any more; no other profile takes its place",
                name(document, id)
            ))),
            Some(Decision::Held { profile, wait_ms }) => actions.push(info(format!(
                "The conditions of {} are met again; waiting {} s because it was activated \
                 automatically a moment ago",
                name(document, profile),
                wait_ms.div_ceil(1000)
            ))),
        }
        actions
    }

    /// The activation asked for with [`Action::Activate`] starts. Returns
    /// the line for the log.
    pub fn started(&mut self, now: u64) -> Option<Action> {
        let asked = self.asked.as_ref()?;
        self.engine.started(now, asked.id);
        self.refusal_logged = false;
        Some(info(format!(
            "Activating \"{}\" before sign-in: {}",
            asked.name, asked.conditions
        )))
    }

    /// The activation asked for could not start. The runner asks again; the
    /// reason goes to the log once.
    pub fn refused(&mut self, now: u64, reason: &str) -> Option<Action> {
        self.engine.deferred(now);
        let asked = self.asked.as_ref()?;
        if self.refusal_logged {
            return None;
        }
        self.refusal_logged = true;
        Some(Action::Log(
            Level::Warning,
            format!(
                "\"{}\" cannot be activated now: {reason}; trying again",
                asked.name
            ),
        ))
    }

    /// The activation that started has ended. Returns the line for the
    /// log.
    pub fn finished(&mut self, report: &ActivationReport) -> Option<Action> {
        let asked = self.asked.take()?;
        let level = match report.status {
            StepStatus::Succeeded | StepStatus::Skipped => Level::Info,
            StepStatus::Warning | StepStatus::Canceled => Level::Warning,
            StepStatus::Failed => Level::Error,
        };
        let count = |status: StepStatus| {
            report
                .steps
                .iter()
                .filter(|step| step.status == status)
                .count()
        };
        let text = match report.status {
            StepStatus::Succeeded | StepStatus::Skipped => {
                format!("\"{}\" activated before sign-in", asked.name)
            }
            StepStatus::Warning => format!(
                "\"{}\" activated before sign-in with warnings in {} of {} steps",
                asked.name,
                count(StepStatus::Warning),
                report.steps.len()
            ),
            StepStatus::Failed => format!(
                "Activation of \"{}\" before sign-in failed in {} of {} steps",
                asked.name,
                count(StepStatus::Failed),
                report.steps.len()
            ),
            StepStatus::Canceled => {
                format!(
                    "Activation of \"{}\" before sign-in was canceled",
                    asked.name
                )
            }
        };
        Some(Action::Log(level, text))
    }
}

/// The name of a profile in quotes, for the log.
fn name(document: &ProfileDocument, id: ItemId) -> String {
    document.find_profile(id).map_or_else(
        || "a deleted profile".to_owned(),
        |profile| format!("\"{}\"", profile.name),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::{AdapterKind, AdapterStatus, ConnectionKind};
    use netmorph_core::automation::{
        AdapterCondition, Automation, Condition, LinkState, MatchMode, REPEAT_MS, SETTLE_MS,
        any_adapter,
    };
    use netmorph_core::condition::{PingCondition, Reachability, UserCondition};
    use netmorph_core::profile::Profile;
    use netmorph_protocol::message::StepReport;

    fn lan(status: AdapterStatus) -> Vec<NetworkAdapter> {
        vec![NetworkAdapter {
            id: AdapterId::from_u128(1),
            name: "Ethernet".to_owned(),
            description: String::new(),
            kind: AdapterKind::Lan,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }]
    }

    fn profile(name: &str, conditions: Vec<Condition>) -> Profile {
        let mut profile = Profile::new(name);
        profile.automation = Some(Automation {
            apply: true,
            match_mode: MatchMode::All,
            conditions,
        });
        profile
    }

    fn cable(state: LinkState) -> Condition {
        Condition::Adapter(AdapterCondition {
            adapter: any_adapter(ConnectionKind::Lan),
            state,
        })
    }

    /// "Plant" with a LAN connection, "Office" without one.
    fn document() -> ProfileDocument {
        ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                profile("Plant", vec![cable(LinkState::Connected)]),
                profile("Office", vec![cable(LinkState::Disconnected)]),
            ],
        }
    }

    const NOTHING: &Observed = &Observed::new();
    const NOBODY: Option<Result<&[String], &str>> = Some(Ok(&[]));

    fn inputs<'a>(document: &'a ProfileDocument, adapters: &'a [NetworkAdapter]) -> Inputs<'a> {
        Inputs {
            enabled: true,
            signed_in: NOBODY,
            document: Some(document),
            adapters: Some(adapters),
            observed: NOTHING,
            time: None,
            busy: false,
        }
    }

    fn report(status: StepStatus, steps: &[StepStatus]) -> ActivationReport {
        ActivationReport {
            activation_id: "a".to_owned(),
            profile_id: "p".to_owned(),
            profile_name: "Plant".to_owned(),
            status,
            steps: steps
                .iter()
                .enumerate()
                .map(|(index, &status)| StepReport {
                    index: u32::try_from(index).unwrap(),
                    status,
                    message: None,
                    duration_ms: 1,
                })
                .collect(),
        }
    }

    const STARTED: &str = "Nobody is signed in: profiles are activated automatically";

    #[test]
    fn the_first_profile_whose_conditions_are_met_is_activated() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let inputs = inputs(&document, &adapters);
        let mut runner = PreLogon::default();
        assert_eq!(runner.tick(0, &inputs), [info(STARTED.to_owned())]);
        assert!(runner.is_active());
        assert_eq!(runner.tick(SETTLE_MS - 1, &inputs), []);
        assert_eq!(runner.tick(SETTLE_MS, &inputs), [Action::Activate(plant)]);
        assert_eq!(
            runner.started(SETTLE_MS),
            Some(info(
                "Activating \"Plant\" before sign-in: any LAN adapter connected".to_owned()
            ))
        );
        assert_eq!(
            runner.finished(&report(StepStatus::Succeeded, &[StepStatus::Succeeded])),
            Some(info("\"Plant\" activated before sign-in".to_owned()))
        );
        // The profile stays until the choice changes.
        assert_eq!(runner.tick(SETTLE_MS + REPEAT_MS, &inputs), []);
    }

    #[test]
    fn nothing_happens_while_switched_off_or_a_user_is_signed_in() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = PreLogon::default();
        let off = Inputs {
            enabled: false,
            ..inputs(&document, &adapters)
        };
        assert_eq!(runner.tick(0, &off), []);
        assert_eq!(runner.tick(SETTLE_MS, &off), []);
        let users = [r"PLANT\operator".to_owned()];
        let signed_in = Inputs {
            signed_in: Some(Ok(&users)),
            ..inputs(&document, &adapters)
        };
        assert_eq!(runner.tick(2 * SETTLE_MS, &signed_in), []);
        // Not read yet is not "nobody".
        let unread = Inputs {
            signed_in: None,
            ..inputs(&document, &adapters)
        };
        assert_eq!(runner.tick(3 * SETTLE_MS, &unread), []);
        assert!(!runner.is_active());
    }

    #[test]
    fn a_sign_in_ends_it_and_a_sign_out_starts_anew() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let nobody = inputs(&document, &adapters);
        let mut runner = PreLogon::default();
        runner.tick(0, &nobody);
        assert_eq!(runner.tick(SETTLE_MS, &nobody), [Action::Activate(plant)]);
        runner.started(SETTLE_MS);
        runner.finished(&report(StepStatus::Succeeded, &[]));

        let users = [r"PLANT\operator".to_owned(), r"PLANT\admin".to_owned()];
        let signed_in = Inputs {
            signed_in: Some(Ok(&users)),
            ..nobody
        };
        assert_eq!(
            runner.tick(10_000, &signed_in),
            [info(
                "PLANT\\operator, PLANT\\admin signed in: the automatic activation before \
                 sign-in rests"
                    .to_owned()
            )]
        );
        assert_eq!(runner.tick(20_000, &signed_in), []);
        // After the sign-out the profile is activated again, at once: the
        // repeat time belongs to the run before.
        assert_eq!(runner.tick(30_000, &nobody), [info(STARTED.to_owned())]);
        assert_eq!(
            runner.tick(30_000 + SETTLE_MS, &nobody),
            [Action::Activate(plant)]
        );
    }

    #[test]
    fn switching_off_ends_it_without_a_line() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let nobody = inputs(&document, &adapters);
        let mut runner = PreLogon::default();
        runner.tick(0, &nobody);
        let off = Inputs {
            enabled: false,
            ..nobody
        };
        assert_eq!(runner.tick(1_000, &off), []);
        assert!(!runner.is_active());
        assert_eq!(runner.tick(1_000 + SETTLE_MS, &off), []);
    }

    #[test]
    fn sessions_that_cannot_be_read_are_logged_once() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let failed = Inputs {
            signed_in: Some(Err("access denied")),
            ..inputs(&document, &adapters)
        };
        let mut runner = PreLogon::default();
        assert_eq!(
            runner.tick(0, &failed),
            [Action::Log(
                Level::Warning,
                "Nothing is activated before sign-in: who is signed in cannot be read: \
                 access denied"
                    .to_owned()
            )]
        );
        assert_eq!(runner.tick(SETTLE_MS, &failed), []);
        assert!(!runner.is_active());
        // Read again, the warning can come once more later.
        runner.tick(SETTLE_MS + 1, &inputs(&document, &adapters));
        assert_eq!(runner.tick(SETTLE_MS + 2, &failed).len(), 1);
    }

    #[test]
    fn the_choice_follows_the_cable_with_settle_and_repeat_time() {
        let document = document();
        let (plant, office) = (document.profiles[0].id, document.profiles[1].id);
        let connected = lan(AdapterStatus::Connected);
        let unplugged = lan(AdapterStatus::Disconnected);
        let mut runner = PreLogon::default();
        runner.tick(0, &inputs(&document, &connected));
        assert_eq!(
            runner.tick(SETTLE_MS, &inputs(&document, &connected)),
            [Action::Activate(plant)]
        );
        runner.started(SETTLE_MS);
        runner.finished(&report(StepStatus::Succeeded, &[]));

        let t = 10_000;
        assert_eq!(runner.tick(t, &inputs(&document, &unplugged)), []);
        assert_eq!(
            runner.tick(t + SETTLE_MS, &inputs(&document, &unplugged)),
            [Action::Activate(office)]
        );
        runner.started(t + SETTLE_MS);
        runner.finished(&report(StepStatus::Succeeded, &[]));

        // Back within the repeat time of "Plant": held, then activated.
        let t = 20_000;
        assert_eq!(runner.tick(t, &inputs(&document, &connected)), []);
        assert_eq!(
            runner.tick(t + SETTLE_MS, &inputs(&document, &connected)),
            [info(
                "The conditions of \"Plant\" are met again; waiting 40 s because it was \
                 activated automatically a moment ago"
                    .to_owned()
            )]
        );
        assert_eq!(
            runner.tick(SETTLE_MS + REPEAT_MS, &inputs(&document, &connected)),
            [Action::Activate(plant)]
        );
    }

    #[test]
    fn nothing_is_decided_while_an_activation_runs_or_data_is_missing() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = PreLogon::default();
        let busy = Inputs {
            busy: true,
            ..inputs(&document, &adapters)
        };
        runner.tick(0, &busy);
        assert_eq!(runner.tick(SETTLE_MS, &busy), []);
        let unread = Inputs {
            adapters: None,
            ..inputs(&document, &adapters)
        };
        assert_eq!(runner.tick(SETTLE_MS + 1, &unread), []);
        let unloaded = Inputs {
            document: None,
            ..inputs(&document, &adapters)
        };
        assert_eq!(runner.tick(SETTLE_MS + 2, &unloaded), []);
        // The settle time starts when everything is known.
        let t = SETTLE_MS + 3;
        assert_eq!(runner.tick(t, &inputs(&document, &adapters)), []);
        assert_eq!(
            runner.tick(t + SETTLE_MS, &inputs(&document, &adapters)),
            [Action::Activate(plant)]
        );
    }

    #[test]
    fn a_refused_activation_is_asked_again_and_logged_once() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let inputs = inputs(&document, &adapters);
        let mut runner = PreLogon::default();
        runner.tick(0, &inputs);
        assert_eq!(runner.tick(SETTLE_MS, &inputs), [Action::Activate(plant)]);
        assert_eq!(
            runner.refused(SETTLE_MS, "another activation is running"),
            Some(Action::Log(
                Level::Warning,
                "\"Plant\" cannot be activated now: another activation is running; trying \
                 again"
                    .to_owned()
            ))
        );
        assert_eq!(runner.tick(SETTLE_MS + 1_000, &inputs), []);
        assert_eq!(
            runner.tick(2 * SETTLE_MS, &inputs),
            [Action::Activate(plant)]
        );
        assert_eq!(runner.refused(2 * SETTLE_MS, "another"), None);
    }

    #[test]
    fn a_user_condition_is_not_met_and_unknown_conditions_are_named() {
        let adapters = lan(AdapterStatus::Connected);
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                profile(
                    "Operator",
                    vec![Condition::User(UserCondition {
                        name: "operator".to_owned(),
                    })],
                ),
                profile(
                    "Plant",
                    vec![Condition::Ping(PingCondition {
                        host: "10.0.0.1".to_owned(),
                        state: Reachability::Reachable,
                    })],
                ),
                profile("Office", vec![cable(LinkState::Connected)]),
            ],
        };
        let plant = document.profiles[1].id;
        let problem = "The gateways cannot be read: no".to_owned();
        let unread = Observed {
            problems: vec![problem.clone()],
            ..Observed::default()
        };
        let waiting = Inputs {
            observed: &unread,
            ..inputs(&document, &adapters)
        };
        let mut runner = PreLogon::default();
        // "Operator" is not met, the ping of "Plant" has no answer yet:
        // nothing is chosen, also not "Office" further down.
        assert_eq!(
            runner.tick(0, &waiting),
            [
                info(STARTED.to_owned()),
                Action::Log(Level::Warning, problem)
            ]
        );
        assert_eq!(runner.tick(SETTLE_MS, &waiting), []);
        assert_eq!(
            runner.tick(UNKNOWN_LOG_MS, &waiting),
            [Action::Log(
                Level::Warning,
                "Nothing is activated while the conditions of \"Plant\" cannot be checked: \
                 10.0.0.1 answers a ping"
                    .to_owned()
            )]
        );
        assert_eq!(runner.tick(UNKNOWN_LOG_MS + 1_000, &waiting), []);
        let answered = Observed {
            pings: [("10.0.0.1".to_owned(), true)].into(),
            ..Observed::default()
        };
        let known = Inputs {
            observed: &answered,
            ..inputs(&document, &adapters)
        };
        let t = UNKNOWN_LOG_MS + 2_000;
        assert_eq!(runner.tick(t, &known), []);
        assert_eq!(
            runner.tick(t + SETTLE_MS, &known),
            [Action::Activate(plant)]
        );
    }

    #[test]
    fn the_result_goes_to_the_log_with_its_level() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let inputs = inputs(&document, &adapters);
        let ask = |runner: &mut PreLogon| {
            *runner = PreLogon::default();
            runner.tick(0, &inputs);
            runner.tick(SETTLE_MS, &inputs);
            runner.started(SETTLE_MS);
        };
        let mut runner = PreLogon::default();
        assert_eq!(runner.finished(&report(StepStatus::Succeeded, &[])), None);
        ask(&mut runner);
        assert_eq!(
            runner.finished(&report(
                StepStatus::Warning,
                &[StepStatus::Warning, StepStatus::Succeeded]
            )),
            Some(Action::Log(
                Level::Warning,
                "\"Plant\" activated before sign-in with warnings in 1 of 2 steps".to_owned()
            ))
        );
        ask(&mut runner);
        assert_eq!(
            runner.finished(&report(
                StepStatus::Failed,
                &[StepStatus::Failed, StepStatus::Succeeded]
            )),
            Some(Action::Log(
                Level::Error,
                "Activation of \"Plant\" before sign-in failed in 1 of 2 steps".to_owned()
            ))
        );
        ask(&mut runner);
        assert_eq!(
            runner.finished(&report(StepStatus::Canceled, &[StepStatus::Canceled])),
            Some(Action::Log(
                Level::Warning,
                "Activation of \"Plant\" before sign-in was canceled".to_owned()
            ))
        );
    }
}
