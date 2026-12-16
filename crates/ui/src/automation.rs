// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Automatic activation in the app: what the application does with the
//! engine of `netmorph_core::automation`, and the choices of the side panel
//! "Automation" of the editor.
//!
//! [`AutomationRunner`] is asked every second with what the app knows. It
//! answers with [`AutomationStep`]s: lines for the log, the profile to
//! activate and the request to read the adapters again. Times are
//! milliseconds of any monotonic clock.
//!
//! What the user is told is a choice ([`AutomationNotice`]): with the
//! countdown the runner waits [`COUNTDOWN_MS`] before it asks for the
//! activation, and the user can call it off in that time.

use std::collections::BTreeSet;

use netmorph_core::adapter::{
    AdapterId, AdapterReference, ConnectionKind, FixedAdapter, NetworkAdapter,
};
use netmorph_core::automation::{self, Choice, Decision, Engine, Facts, any_adapter};
use netmorph_core::condition::{LocalTime, Observed};
use netmorph_core::log::Level;
use netmorph_core::preferences::AutomationNotice;
use netmorph_core::profile::{ItemId, ProfileDocument};
use netmorph_i18n::tr;
use netmorph_protocol::message::{ActivationReport, StepStatus};

use crate::activation::report_text;
use crate::adapter_choice::same_choice;
use crate::command::AppCommand;
use crate::main_window::Notice;
use crate::tray::TrayItem;

/// Time between two readings of the adapters without a change the system
/// reports.
pub const AUTOMATION_INTERVAL_MS: u64 = 30_000;

/// Time conditions have to stay unknown before the log names them. Right
/// after the start parts are still being read.
pub const UNKNOWN_LOG_MS: u64 = 30_000;

/// Time the countdown before an automatic activation runs.
pub const COUNTDOWN_MS: u64 = 10_000;

/// Tag of the notifications of the automation.
pub const AUTOMATION_TAG: &str = "automation";

/// Text of the entry of the tray menu and the switch in "Settings".
pub fn automation_label() -> &'static str {
    tr!("automation.activate-automatically")
}

/// What the app knows when the runner is asked.
#[derive(Debug, Clone, Copy)]
pub struct AutomationInputs<'a> {
    /// The profiles, `None` until the service has sent them.
    pub document: Option<&'a ProfileDocument>,
    /// The network adapters, `None` until they have been read.
    pub adapters: Option<&'a [NetworkAdapter]>,
    /// Adapters the user has hidden.
    pub hidden: &'a BTreeSet<AdapterId>,
    /// What was read for the conditions on Wi-Fi, networks, gateways, VPN
    /// and pings.
    pub observed: &'a Observed,
    /// Day and time of the computer, `None` if unknown.
    pub time: Option<LocalTime>,
    /// The user who is signed in, `None` if unknown.
    pub user: Option<&'a str>,
    /// Whether an activation runs, whoever started it.
    pub busy: bool,
}

/// What the application does for the automation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomationStep {
    /// Write a line to the log of the automation.
    Log(Level, String),
    /// Activate the profile and answer with
    /// [`AutomationRunner::activation_started`] or
    /// [`AutomationRunner::activation_refused`].
    Activate(ItemId),
    /// Read the network adapters again.
    ReadAdapters,
}

fn info(text: String) -> AutomationStep {
    AutomationStep::Log(Level::Info, text)
}

/// The profile the runner asked to activate.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    id: ItemId,
    name: String,
    conditions: String,
}

/// The countdown before an activation, as the window at the tray shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Countdown {
    /// The profile that is activated when the time has passed.
    pub profile: ItemId,
    /// Its name.
    pub name: String,
    /// Its conditions in one line.
    pub conditions: String,
    /// Seconds left, at least 1.
    pub seconds: u64,
}

/// A countdown: the profile and when its time has passed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    asked: Asked,
    until: u64,
}

/// What the runner does about a profile, for the overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Nothing.
    Idle,
    /// Its activation runs.
    Running(ItemId),
    /// It is activated after this many seconds: the rest of the countdown
    /// or of the times of the engine.
    Due(ItemId, u64),
    /// Its activation cannot start, with the reason.
    Refused(ItemId, String),
    /// It was activated, or its activation was called off, with the line
    /// of the log, if it is the one of this profile.
    Done(ItemId, Option<String>),
}

/// The automation of the app: main switch, engine and what it waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRunner {
    on: bool,
    /// What the user is told about an activation.
    notice: AutomationNotice,
    engine: Engine,
    /// The countdown that runs or has run for the activation asked for.
    countdown: Option<Waiting>,
    /// Why the activation asked for could not start.
    refused: Option<String>,
    /// The profile whose activation ended or was called off last, with the
    /// line of the log.
    last: Option<(ItemId, String)>,
    /// When the adapters were asked for the last time.
    last_read: Option<u64>,
    asked: Option<Asked>,
    /// The profile whose activation the runner started and that still runs.
    running: Option<Asked>,
    /// Whether the refusal of the activation asked for is in the log.
    refusal_logged: bool,
    /// Since when conditions cannot be told.
    unknown_since: Option<u64>,
    /// The line about conditions that cannot be told that is in the log.
    unknown_logged: Option<String>,
    /// What could not be read and is in the log.
    problems_logged: Vec<String>,
}

impl Default for AutomationRunner {
    fn default() -> Self {
        Self::new(Engine::default())
    }
}

impl AutomationRunner {
    /// A runner that is switched off.
    pub fn new(engine: Engine) -> Self {
        Self {
            on: false,
            notice: AutomationNotice::default(),
            engine,
            countdown: None,
            refused: None,
            last: None,
            last_read: None,
            asked: None,
            running: None,
            refusal_logged: false,
            unknown_since: None,
            unknown_logged: None,
            problems_logged: Vec::new(),
        }
    }

    /// Whether the main switch is on.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Switches the automation on or off. Switched on, the engine starts
    /// anew: the first profile whose conditions are met is activated, also
    /// if it was activated before.
    pub fn set_on(&mut self, on: bool) -> Vec<AutomationStep> {
        if on == self.on {
            return Vec::new();
        }
        let running = self.running.take();
        *self = Self {
            on,
            running,
            notice: self.notice,
            ..Self::new(Engine::default())
        };
        vec![info(
            if on {
                tr!("automation.automatic-activation-switched-on")
            } else {
                tr!("automation.automatic-activation-switched-off")
            }
            .to_owned(),
        )]
    }

    /// The profile whose automatic activation runs.
    pub fn running(&self) -> Option<ItemId> {
        self.running.as_ref().map(|asked| asked.id)
    }

    /// What the user is told about an activation.
    pub fn notice(&self) -> AutomationNotice {
        self.notice
    }

    /// Changes what the user is told. A countdown that runs ends; its
    /// profile is activated with the next check.
    pub fn set_notice(&mut self, notice: AutomationNotice) {
        self.notice = notice;
        if notice != AutomationNotice::Countdown {
            self.countdown = None;
        }
    }

    /// The countdown that runs, for the window at the tray.
    pub fn countdown(&self, now: u64) -> Option<Countdown> {
        let waiting = self.countdown.as_ref().filter(|w| now < w.until)?;
        Some(Countdown {
            profile: waiting.asked.id,
            name: waiting.asked.name.clone(),
            conditions: waiting.asked.conditions.clone(),
            seconds: (waiting.until - now).div_ceil(1000),
        })
    }

    /// The user called the activation off while the countdown ran. The
    /// profile is not activated until the choice changes.
    pub fn cancel_countdown(&mut self, now: u64) -> Vec<AutomationStep> {
        if self.countdown(now).is_none() {
            return Vec::new();
        }
        let Some(waiting) = self.countdown.take() else {
            return Vec::new();
        };
        self.engine.dismissed(waiting.asked.id);
        self.asked = None;
        let line = tr!(
            "automation.activation-of-called-off-by",
            name = waiting.asked.name
        );
        self.last = Some((waiting.asked.id, line.clone()));
        vec![info(line)]
    }

    /// The user does not want to wait for the countdown: the next check
    /// asks for the activation.
    pub fn skip_countdown(&mut self) {
        if let Some(waiting) = &mut self.countdown {
            waiting.until = 0;
        }
    }

    /// What the runner does about the profile it deals with, for the
    /// overview.
    pub(crate) fn phase(&self, now: u64) -> Phase {
        if let Some(asked) = &self.running {
            return Phase::Running(asked.id);
        }
        if let Some(countdown) = self.countdown(now) {
            return Phase::Due(countdown.profile, countdown.seconds);
        }
        if let (Some(asked), Some(reason)) = (&self.asked, &self.refused) {
            return Phase::Refused(asked.id, reason.clone());
        }
        if let Some((id, wait_ms)) = self.engine.due_in(now) {
            return Phase::Due(id, wait_ms.div_ceil(1000));
        }
        match self.engine.current() {
            Some(id) => Phase::Done(
                id,
                self.last
                    .as_ref()
                    .filter(|(last, _)| *last == id)
                    .map(|(_, line)| line.clone()),
            ),
            None => Phase::Idle,
        }
    }

    /// Checks the conditions with what the app knows now.
    pub fn tick(&mut self, now: u64, inputs: &AutomationInputs<'_>) -> Vec<AutomationStep> {
        let mut steps = Vec::new();
        if !self.on {
            return steps;
        }
        if self
            .last_read
            .is_none_or(|last| now.saturating_sub(last) >= AUTOMATION_INTERVAL_MS)
        {
            // The first tick takes the list the app reads at its start.
            if self.last_read.is_some() {
                steps.push(AutomationStep::ReadAdapters);
            }
            self.last_read = Some(now);
        }
        let Some(document) = inputs.document else {
            return steps;
        };
        // What cannot be read goes to the log once, and again after it
        // could be read in between.
        for problem in &inputs.observed.problems {
            if !self.problems_logged.contains(problem) {
                steps.push(AutomationStep::Log(Level::Warning, problem.clone()));
            }
        }
        self.problems_logged.clone_from(&inputs.observed.problems);
        let facts = Facts {
            adapters: inputs.adapters,
            hidden: inputs.hidden,
            observed: inputs.observed,
            time: inputs.time,
            user: inputs.user.into(),
        };
        let choice = automation::choose(document, &facts);
        if choice == Choice::Unknown {
            let since = *self.unknown_since.get_or_insert(now);
            if now.saturating_sub(since) >= UNKNOWN_LOG_MS
                && let Some((id, conditions)) = automation::waiting_for(document, &facts)
            {
                let name = document
                    .find_profile(id)
                    .map(|profile| profile.name.as_str())
                    .unwrap_or_default();
                let line = tr!(
                    "automation.nothing-is-activated-while-the",
                    name,
                    conditions = conditions.join(", ")
                );
                if self.unknown_logged.as_ref() != Some(&line) {
                    steps.push(AutomationStep::Log(Level::Warning, line.clone()));
                    self.unknown_logged = Some(line);
                }
            }
        } else {
            self.unknown_since = None;
            self.unknown_logged = None;
        }
        let name = |id: ItemId| {
            document.find_profile(id).map_or_else(
                || tr!("common.a-deleted-profile").to_owned(),
                |p| format!("\"{}\"", p.name),
            )
        };
        let busy = inputs.busy || self.running.is_some();
        let decision = self.engine.step(now, choice, busy);
        // A countdown lasts only while its profile stays the choice.
        if let Some(waiting) = &self.countdown
            && (busy || choice != Choice::Profile(waiting.asked.id))
        {
            steps.push(info(tr!(
                "automation.is-not-activated",
                name = waiting.asked.name,
                busy = if busy {
                    tr!("automation.another-activation-runs")
                } else {
                    tr!("automation.its-conditions-changed")
                }
            )));
            self.countdown = None;
        }
        match decision {
            None => {}
            Some(Decision::Activate(id)) => {
                let Some(profile) = document.find_profile(id) else {
                    return steps;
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
                    self.refused = None;
                }
                if self.notice == AutomationNotice::Countdown {
                    match &self.countdown {
                        Some(waiting) if waiting.asked.id == id => {
                            if now < waiting.until {
                                return steps;
                            }
                        }
                        _ => {
                            steps.push(info(tr!(
                                "automation.is-activated-in-s-unless",
                                name = asked.name,
                                seconds = COUNTDOWN_MS / 1000,
                                conditions = asked.conditions
                            )));
                            self.countdown = Some(Waiting {
                                asked,
                                until: now + COUNTDOWN_MS,
                            });
                            return steps;
                        }
                    }
                }
                self.asked = Some(asked);
                steps.push(AutomationStep::Activate(id));
            }
            Some(Decision::Released(id)) => steps.push(info(tr!(
                "common.the-conditions-of-are-not",
                profile = name(id)
            ))),
            Some(Decision::Held { profile, wait_ms }) => steps.push(info(tr!(
                "common.the-conditions-of-are-met",
                profile = name(profile),
                seconds = wait_ms.div_ceil(1000)
            ))),
        }
        steps
    }

    /// The activation asked for with [`AutomationStep::Activate`] started.
    pub fn activation_started(&mut self, now: u64) -> Vec<AutomationStep> {
        let Some(asked) = self.asked.take() else {
            return Vec::new();
        };
        self.engine.started(now, asked.id);
        self.refusal_logged = false;
        self.refused = None;
        self.countdown = None;
        let line = info(tr!(
            "automation.activating",
            name = asked.name,
            conditions = asked.conditions
        ));
        self.running = Some(asked);
        vec![line]
    }

    /// The activation asked for could not start. The runner asks again; the
    /// reason goes to the log once.
    pub fn activation_refused(&mut self, now: u64, reason: &str) -> Vec<AutomationStep> {
        self.engine.deferred(now);
        let Some(asked) = &self.asked else {
            return Vec::new();
        };
        self.refused = Some(reason.to_owned());
        if self.refusal_logged {
            return Vec::new();
        }
        self.refusal_logged = true;
        vec![AutomationStep::Log(
            Level::Warning,
            tr!(
                "common.cannot-be-activated-now-trying",
                name = asked.name,
                reason
            ),
        )]
    }

    /// The activation the runner started has ended with a report of the
    /// service or with an error of the call. Returns the line for the log
    /// and the notification for the user, unless the user wants none.
    pub fn activation_finished(
        &mut self,
        result: Result<&ActivationReport, &str>,
    ) -> Option<(AutomationStep, Option<Notice>)> {
        let asked = self.running.take()?;
        let (level, text, ok) = match result {
            Ok(report) => {
                let level = match report.status {
                    StepStatus::Succeeded | StepStatus::Skipped => Level::Info,
                    StepStatus::Warning | StepStatus::Canceled => Level::Warning,
                    StepStatus::Failed => Level::Error,
                };
                (level, report_text(report), level != Level::Error)
            }
            Err(error) => (
                Level::Error,
                tr!("automation.activation-of-failed", name = asked.name, error),
                false,
            ),
        };
        self.last = Some((asked.id, text.clone()));
        let notice = (self.notice != AutomationNotice::Silent).then(|| Notice {
            tag: AUTOMATION_TAG.to_owned(),
            title: if ok {
                tr!("automation.activated-automatically")
            } else {
                tr!("automation.automatic-activation-failed")
            }
            .to_owned(),
            body: text.clone(),
        });
        Some((AutomationStep::Log(level, text), notice))
    }
}

/// Puts the switch of the automation into the tray menu, before the
/// commands of the program.
pub fn with_automation(mut items: Vec<TrayItem>, on: bool) -> Vec<TrayItem> {
    let place = items
        .iter()
        .position(|item| {
            matches!(
                item,
                TrayItem::Command {
                    command: AppCommand::ShowWindow,
                    ..
                }
            )
        })
        .unwrap_or(items.len());
    items.splice(
        place..place,
        [
            TrayItem::Check {
                command: AppCommand::ToggleAutomation,
                label: automation_label(),
                checked: on,
            },
            TrayItem::Separator,
        ],
    );
    items
}

/// One entry of the adapter choice of a condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionAdapter {
    /// Text of the entry.
    pub label: String,
    /// What the condition stores when the entry is chosen.
    pub reference: AdapterReference,
}

/// The entries of the adapter choice of a condition and the one that stands
/// for `current`: any LAN adapter, any WLAN adapter, then every adapter the
/// user has not hidden. A chosen adapter none of them stands for gets an
/// entry of its own at the end.
pub fn condition_adapters(
    adapters: &[NetworkAdapter],
    hidden: &BTreeSet<AdapterId>,
    current: &AdapterReference,
) -> (Vec<ConditionAdapter>, usize) {
    let mut options: Vec<ConditionAdapter> = [ConnectionKind::Lan, ConnectionKind::Wlan]
        .into_iter()
        .map(|kind| {
            let reference = any_adapter(kind);
            ConditionAdapter {
                label: capitalize(&automation::any_adapter_label(&reference)),
                reference,
            }
        })
        .collect();
    options.extend(
        adapters
            .iter()
            .filter(|adapter| {
                !hidden.contains(&adapter.id)
                    || matches!(current, AdapterReference::Fixed(fixed) if fixed.id == adapter.id)
            })
            .map(|adapter| ConditionAdapter {
                label: adapter.name.clone(),
                reference: AdapterReference::Fixed(FixedAdapter::from_adapter(adapter)),
            }),
    );
    let selected = options
        .iter()
        .position(|option| same_choice(Some(&option.reference), Some(current)));
    let selected = selected.unwrap_or_else(|| {
        let label = match current {
            AdapterReference::Fixed(fixed) => tr!("common.not-present", name = fixed.name),
            other => capitalize(&automation::any_adapter_label(other)),
        };
        options.push(ConditionAdapter {
            label,
            reference: current.clone(),
        });
        options.len() - 1
    });
    (options, selected)
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::adapter::{AdapterKind, AdapterStatus};
    use netmorph_core::automation::{
        AdapterCondition, Automation, Condition, LinkState, MatchMode, REPEAT_MS, SETTLE_MS,
    };
    use netmorph_core::profile::Profile;

    fn adapter(
        number: u128,
        name: &str,
        kind: AdapterKind,
        status: AdapterStatus,
    ) -> NetworkAdapter {
        NetworkAdapter {
            id: AdapterId::from_u128(number),
            name: name.to_owned(),
            description: String::new(),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        }
    }

    fn lan(status: AdapterStatus) -> Vec<NetworkAdapter> {
        vec![
            adapter(1, "Ethernet", AdapterKind::Lan, status),
            adapter(2, "Wi-Fi", AdapterKind::Wlan, AdapterStatus::Connected),
        ]
    }

    fn profile(name: &str, kind: ConnectionKind, state: LinkState) -> Profile {
        let mut profile = Profile::new(name);
        profile.automation = Some(Automation {
            apply: true,
            match_mode: MatchMode::All,
            conditions: vec![Condition::Adapter(AdapterCondition {
                adapter: any_adapter(kind),
                state,
            })],
        });
        profile
    }

    /// "Plant" with a LAN connection, "Office" without one.
    fn document() -> ProfileDocument {
        ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                profile("Plant", ConnectionKind::Lan, LinkState::Connected),
                profile("Office", ConnectionKind::Lan, LinkState::Disconnected),
            ],
        }
    }

    const NONE: &BTreeSet<AdapterId> = &BTreeSet::new();
    const NOTHING: &Observed = &Observed::new();

    fn inputs<'a>(
        document: &'a ProfileDocument,
        adapters: &'a [NetworkAdapter],
    ) -> AutomationInputs<'a> {
        AutomationInputs {
            document: Some(document),
            adapters: Some(adapters),
            hidden: NONE,
            observed: NOTHING,
            time: None,
            user: None,
            busy: false,
        }
    }

    fn on() -> AutomationRunner {
        let mut runner = AutomationRunner::default();
        assert_eq!(
            runner.set_on(true),
            [info("Automatic activation switched on".to_owned())]
        );
        runner
    }

    /// A tick without the requests to read the adapters.
    fn decisions(
        runner: &mut AutomationRunner,
        now: u64,
        inputs: &AutomationInputs<'_>,
    ) -> Vec<AutomationStep> {
        let mut steps = runner.tick(now, inputs);
        steps.retain(|step| *step != AutomationStep::ReadAdapters);
        steps
    }

    fn report(name: &str, status: StepStatus) -> ActivationReport {
        ActivationReport {
            activation_id: "a".to_owned(),
            profile_id: "p".to_owned(),
            profile_name: name.to_owned(),
            status,
            steps: Vec::new(),
        }
    }

    #[test]
    fn nothing_happens_while_switched_off() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = AutomationRunner::default();
        assert!(!runner.is_on());
        for now in [0, SETTLE_MS, 10 * SETTLE_MS] {
            assert_eq!(runner.tick(now, &inputs(&document, &adapters)), []);
        }
        assert_eq!(runner.set_on(false), []);
    }

    #[test]
    fn the_profile_whose_conditions_last_is_activated_and_reported() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = on();
        assert_eq!(runner.tick(0, &inputs(&document, &adapters)), []);
        assert_eq!(
            runner.tick(SETTLE_MS, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
        assert_eq!(
            runner.activation_started(SETTLE_MS),
            [info(
                "Activating \"Plant\": any LAN adapter connected".to_owned()
            )]
        );
        assert_eq!(runner.running(), Some(plant));
        // Nothing is decided until the activation has ended.
        let other = lan(AdapterStatus::Disconnected);
        assert_eq!(
            runner.tick(SETTLE_MS + 20_000, &inputs(&document, &other)),
            []
        );
        let (line, notice) = runner
            .activation_finished(Ok(&report("Plant", StepStatus::Succeeded)))
            .unwrap();
        assert_eq!(line, info("\"Plant\" activated".to_owned()));
        assert_eq!(
            notice,
            Some(Notice {
                tag: "automation".to_owned(),
                title: "Activated automatically".to_owned(),
                body: "\"Plant\" activated".to_owned(),
            })
        );
        assert_eq!(runner.running(), None);
        assert_eq!(runner.activation_finished(Err("gone")), None);
    }

    #[test]
    fn a_change_of_the_adapters_switches_the_profile() {
        let document = document();
        let [plant, office] = [document.profiles[0].id, document.profiles[1].id];
        let mut runner = on();
        let connected = lan(AdapterStatus::Connected);
        decisions(&mut runner, 0, &inputs(&document, &connected));
        decisions(&mut runner, SETTLE_MS, &inputs(&document, &connected));
        runner.activation_started(SETTLE_MS);
        runner.activation_finished(Ok(&report("Plant", StepStatus::Succeeded)));

        let unplugged = lan(AdapterStatus::Disconnected);
        let start = 100_000;
        assert_eq!(
            decisions(&mut runner, start, &inputs(&document, &unplugged)),
            []
        );
        // A short return of the cable starts the time anew.
        assert_eq!(
            decisions(&mut runner, start + 2_000, &inputs(&document, &connected)),
            []
        );
        assert_eq!(
            decisions(&mut runner, start + 4_000, &inputs(&document, &unplugged)),
            []
        );
        assert_eq!(
            decisions(&mut runner, start + 8_999, &inputs(&document, &unplugged)),
            []
        );
        assert_eq!(
            decisions(&mut runner, start + 9_000, &inputs(&document, &unplugged)),
            [AutomationStep::Activate(office)]
        );
        assert_ne!(plant, office);
    }

    #[test]
    fn a_refused_activation_is_asked_for_again_and_logged_once() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = on();
        runner.tick(0, &inputs(&document, &adapters));
        assert_eq!(
            runner.tick(SETTLE_MS, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
        assert_eq!(
            runner.activation_refused(SETTLE_MS, "the service is not available"),
            [AutomationStep::Log(
                Level::Warning,
                "\"Plant\" cannot be activated now: the service is not available; trying again"
                    .to_owned()
            )]
        );
        assert_eq!(
            runner.tick(2 * SETTLE_MS - 1, &inputs(&document, &adapters)),
            []
        );
        assert_eq!(
            runner.tick(2 * SETTLE_MS, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
        assert_eq!(runner.activation_refused(2 * SETTLE_MS, "still"), []);
        assert_eq!(
            runner.tick(3 * SETTLE_MS, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
        assert_eq!(runner.activation_started(3 * SETTLE_MS).len(), 1);
    }

    #[test]
    fn released_and_held_profiles_are_explained_in_the_log() {
        let mut document = document();
        document.profiles.truncate(1);
        let plant = document.profiles[0].id;
        let connected = lan(AdapterStatus::Connected);
        let unplugged = lan(AdapterStatus::Disconnected);
        let mut runner = on();
        decisions(&mut runner, 0, &inputs(&document, &connected));
        decisions(&mut runner, SETTLE_MS, &inputs(&document, &connected));
        runner.activation_started(SETTLE_MS);
        runner.activation_finished(Err("the service does not answer"));

        decisions(&mut runner, 10_000, &inputs(&document, &unplugged));
        assert_eq!(
            decisions(&mut runner, 15_000, &inputs(&document, &unplugged)),
            [info(
                "The conditions of \"Plant\" are not met any more; no other profile takes its \
                 place"
                    .to_owned()
            )]
        );
        decisions(&mut runner, 20_000, &inputs(&document, &connected));
        assert_eq!(
            decisions(&mut runner, 25_000, &inputs(&document, &connected)),
            [info(
                "The conditions of \"Plant\" are met again; waiting 40 s because it was \
                 activated automatically a moment ago"
                    .to_owned()
            )]
        );
        assert_eq!(
            decisions(&mut runner, 40_000, &inputs(&document, &connected)),
            []
        );
        assert_eq!(
            decisions(
                &mut runner,
                SETTLE_MS + REPEAT_MS,
                &inputs(&document, &connected)
            ),
            [AutomationStep::Activate(plant)]
        );
    }

    #[test]
    fn failures_and_warnings_reach_log_and_notification() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let finish = |result: Result<&ActivationReport, &str>| {
            let mut runner = on();
            runner.tick(0, &inputs(&document, &adapters));
            runner.tick(SETTLE_MS, &inputs(&document, &adapters));
            runner.activation_started(SETTLE_MS);
            let (line, notice) = runner.activation_finished(result).unwrap();
            (line, notice.unwrap())
        };
        let (line, notice) = finish(Ok(&report("Plant", StepStatus::Warning)));
        assert_eq!(
            line,
            AutomationStep::Log(
                Level::Warning,
                "\"Plant\" activated with warnings, see the log".to_owned()
            )
        );
        assert_eq!(notice.title, "Activated automatically");
        let (line, notice) = finish(Ok(&report("Plant", StepStatus::Failed)));
        assert_eq!(
            line,
            AutomationStep::Log(Level::Error, "Activation of \"Plant\" failed".to_owned())
        );
        assert_eq!(notice.title, "Automatic activation failed");
        let (line, notice) = finish(Err("the service does not answer"));
        assert_eq!(
            line,
            AutomationStep::Log(
                Level::Error,
                "Activation of \"Plant\" failed: the service does not answer".to_owned()
            )
        );
        assert_eq!(
            notice.body,
            "Activation of \"Plant\" failed: the service does not answer"
        );
    }

    #[test]
    fn the_adapters_are_read_again_every_interval() {
        let document = document();
        let adapters = lan(AdapterStatus::Disconnected);
        let mut document_without = document.clone();
        document_without.profiles.clear();
        let mut runner = on();
        let reads = |runner: &mut AutomationRunner, now| {
            runner
                .tick(now, &inputs(&document_without, &adapters))
                .contains(&AutomationStep::ReadAdapters)
        };
        assert!(!reads(&mut runner, 0));
        assert!(!reads(&mut runner, AUTOMATION_INTERVAL_MS - 1));
        assert!(reads(&mut runner, AUTOMATION_INTERVAL_MS));
        assert!(!reads(&mut runner, AUTOMATION_INTERVAL_MS + 1_000));
        assert!(reads(&mut runner, 2 * AUTOMATION_INTERVAL_MS));
        // Without profiles or adapters nothing is decided.
        let waiting = AutomationInputs {
            document: None,
            adapters: None,
            hidden: NONE,
            observed: NOTHING,
            time: None,
            user: None,
            busy: false,
        };
        assert_eq!(runner.tick(2 * AUTOMATION_INTERVAL_MS + 1, &waiting), []);
    }

    #[test]
    fn conditions_on_what_was_read_decide_and_missing_parts_are_logged() {
        use netmorph_core::condition::{
            PingCondition, Reachability, TimeCondition, TimeOfDay, UserCondition, Weekday,
        };

        let mut plant = Profile::new("Plant");
        plant.automation = Some(Automation {
            apply: true,
            match_mode: MatchMode::All,
            conditions: vec![
                Condition::Ping(PingCondition {
                    host: "10.0.0.1".to_owned(),
                    state: Reachability::Reachable,
                }),
                Condition::Time(TimeCondition {
                    days: [Weekday::Mon].into(),
                    from: TimeOfDay::new(8, 0).unwrap(),
                    to: TimeOfDay::new(17, 0).unwrap(),
                }),
                Condition::User(UserCondition {
                    name: "operator".to_owned(),
                }),
            ],
        });
        let id = plant.id;
        let document = ProfileDocument {
            groups: Vec::new(),
            profiles: vec![
                plant,
                profile("Office", ConnectionKind::Lan, LinkState::Connected),
            ],
        };
        let adapters = lan(AdapterStatus::Connected);
        let monday = LocalTime {
            weekday: Weekday::Mon,
            time: TimeOfDay::new(9, 0).unwrap(),
        };
        let unread = Observed {
            problems: vec!["The gateways cannot be read: no".to_owned()],
            ..Observed::default()
        };
        let observed = Observed {
            pings: [("10.0.0.1".to_owned(), true)].into(),
            ..Observed::default()
        };
        let mut runner = on();
        // The ping has no answer yet: nothing is chosen, also not "Office"
        // further down; the log names what is missing after a while.
        let waiting = AutomationInputs {
            observed: &unread,
            time: Some(monday),
            user: Some(r"PLANT\Operator"),
            ..inputs(&document, &adapters)
        };
        assert_eq!(
            decisions(&mut runner, 0, &waiting),
            [AutomationStep::Log(
                Level::Warning,
                "The gateways cannot be read: no".to_owned()
            )]
        );
        assert_eq!(decisions(&mut runner, UNKNOWN_LOG_MS - 1, &waiting), []);
        assert_eq!(
            decisions(&mut runner, UNKNOWN_LOG_MS, &waiting),
            [AutomationStep::Log(
                Level::Warning,
                "Nothing is activated while the conditions of \"Plant\" cannot be checked: \
                 10.0.0.1 answers a ping"
                    .to_owned()
            )]
        );
        assert_eq!(decisions(&mut runner, UNKNOWN_LOG_MS + 1_000, &waiting), []);

        let known = AutomationInputs {
            observed: &observed,
            ..waiting
        };
        let start = 100_000;
        assert_eq!(decisions(&mut runner, start, &known), []);
        assert_eq!(
            decisions(&mut runner, start + SETTLE_MS, &known),
            [AutomationStep::Activate(id)]
        );
        // Another user or another time: the profile further down wins.
        let other = AutomationInputs {
            user: Some(r"PLANT\admin"),
            ..known
        };
        runner.activation_refused(start + SETTLE_MS, "test");
        decisions(&mut runner, start + 20_000, &other);
        assert_eq!(
            decisions(&mut runner, start + 20_000 + SETTLE_MS, &other),
            [AutomationStep::Activate(document.profiles[1].id)]
        );
    }

    /// A runner that counts down for "Plant" since the settle time.
    fn counting(document: &ProfileDocument, adapters: &[NetworkAdapter]) -> AutomationRunner {
        let mut runner = on();
        runner.set_notice(AutomationNotice::Countdown);
        assert_eq!(runner.tick(0, &inputs(document, adapters)), []);
        assert_eq!(
            runner.tick(SETTLE_MS, &inputs(document, adapters)),
            [info(
                "\"Plant\" is activated in 10 s unless called off: any LAN adapter connected"
                    .to_owned()
            )]
        );
        runner
    }

    #[test]
    fn the_countdown_runs_before_the_activation() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = counting(&document, &adapters);
        assert_eq!(
            runner.countdown(SETTLE_MS),
            Some(Countdown {
                profile: plant,
                name: "Plant".to_owned(),
                conditions: "any LAN adapter connected".to_owned(),
                seconds: 10,
            })
        );
        assert_eq!(runner.countdown(SETTLE_MS + 9_001).unwrap().seconds, 1);
        let due = SETTLE_MS + COUNTDOWN_MS;
        assert_eq!(runner.tick(due - 1, &inputs(&document, &adapters)), []);
        assert_eq!(
            runner.tick(due, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
        assert_eq!(runner.countdown(due), None);
        // An activation that cannot start is asked for again without
        // another countdown.
        runner.activation_refused(due, "the service is not available");
        assert_eq!(
            runner.tick(due + SETTLE_MS - 1, &inputs(&document, &adapters)),
            []
        );
        assert_eq!(
            runner.tick(due + SETTLE_MS, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
        assert_eq!(runner.countdown(due + SETTLE_MS), None);
        assert_eq!(runner.activation_started(due + SETTLE_MS).len(), 1);
        let (_, notice) = runner
            .activation_finished(Ok(&report("Plant", StepStatus::Succeeded)))
            .unwrap();
        assert_eq!(notice.unwrap().title, "Activated automatically");
    }

    #[test]
    fn the_user_calls_the_activation_off_or_does_not_wait() {
        let document = document();
        let [plant, office] = [document.profiles[0].id, document.profiles[1].id];
        let connected = lan(AdapterStatus::Connected);
        let unplugged = lan(AdapterStatus::Disconnected);
        let mut runner = counting(&document, &connected);
        assert_eq!(
            runner.cancel_countdown(SETTLE_MS + 3_000),
            [info(
                "Activation of \"Plant\" called off by the user".to_owned()
            )]
        );
        assert_eq!(runner.countdown(SETTLE_MS + 3_000), None);
        assert_eq!(runner.cancel_countdown(SETTLE_MS + 3_000), []);
        // Nothing more for this profile until the choice changes.
        for now in [20_000, 60_000, 200_000] {
            assert_eq!(
                decisions(&mut runner, now, &inputs(&document, &connected)),
                []
            );
        }
        decisions(&mut runner, 300_000, &inputs(&document, &unplugged));
        assert_eq!(
            decisions(&mut runner, 305_000, &inputs(&document, &unplugged)).len(),
            1
        );
        assert_eq!(runner.countdown(305_000).unwrap().profile, office);
        // "Activate now" ends the wait.
        runner.skip_countdown();
        assert_eq!(runner.countdown(305_000), None);
        assert_eq!(
            decisions(&mut runner, 305_000, &inputs(&document, &unplugged)),
            [AutomationStep::Activate(office)]
        );
        assert_ne!(plant, office);
    }

    #[test]
    fn a_countdown_ends_when_the_choice_changes() {
        let document = document();
        let office = document.profiles[1].id;
        let connected = lan(AdapterStatus::Connected);
        let unplugged = lan(AdapterStatus::Disconnected);
        let mut runner = counting(&document, &connected);
        assert_eq!(
            decisions(
                &mut runner,
                SETTLE_MS + 2_000,
                &inputs(&document, &unplugged)
            ),
            [info(
                "\"Plant\" is not activated: its conditions changed".to_owned()
            )]
        );
        assert_eq!(runner.countdown(SETTLE_MS + 2_000), None);
        // The other profile gets its own settle time and countdown.
        let steps = decisions(
            &mut runner,
            2 * SETTLE_MS + 2_000,
            &inputs(&document, &unplugged),
        );
        assert_eq!(steps.len(), 1);
        assert_eq!(
            runner.countdown(2 * SETTLE_MS + 2_000).unwrap().profile,
            office
        );
        // An activation started by hand ends it as well.
        let busy = AutomationInputs {
            busy: true,
            ..inputs(&document, &unplugged)
        };
        assert_eq!(
            decisions(&mut runner, 2 * SETTLE_MS + 3_000, &busy),
            [info(
                "\"Office\" is not activated: another activation runs".to_owned()
            )]
        );
        // Another choice of the notice ends the wait, not the activation.
        let mut runner = counting(&document, &connected);
        runner.set_notice(AutomationNotice::Notification);
        assert_eq!(runner.countdown(SETTLE_MS), None);
        assert_eq!(
            decisions(
                &mut runner,
                SETTLE_MS + 1_000,
                &inputs(&document, &connected)
            ),
            [AutomationStep::Activate(document.profiles[0].id)]
        );
        // Switching off ends it and keeps the choice of the notice.
        let mut runner = counting(&document, &connected);
        runner.set_on(false);
        assert_eq!(runner.countdown(SETTLE_MS), None);
        assert_eq!(runner.notice(), AutomationNotice::Countdown);
    }

    #[test]
    fn a_silent_activation_is_logged_without_notification() {
        let document = document();
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = on();
        runner.set_notice(AutomationNotice::Silent);
        runner.tick(0, &inputs(&document, &adapters));
        runner.tick(SETTLE_MS, &inputs(&document, &adapters));
        runner.activation_started(SETTLE_MS);
        assert_eq!(
            runner.activation_finished(Ok(&report("Plant", StepStatus::Failed))),
            Some((
                AutomationStep::Log(Level::Error, "Activation of \"Plant\" failed".to_owned()),
                None
            ))
        );
    }

    #[test]
    fn switching_on_again_starts_anew() {
        let document = document();
        let plant = document.profiles[0].id;
        let adapters = lan(AdapterStatus::Connected);
        let mut runner = on();
        runner.tick(0, &inputs(&document, &adapters));
        runner.tick(SETTLE_MS, &inputs(&document, &adapters));
        runner.activation_started(SETTLE_MS);
        runner.activation_finished(Ok(&report("Plant", StepStatus::Succeeded)));
        assert_eq!(
            runner.set_on(false),
            [info("Automatic activation switched off".to_owned())]
        );
        assert_eq!(runner.tick(50_000, &inputs(&document, &adapters)), []);
        runner.set_on(true);
        assert_eq!(runner.tick(60_000, &inputs(&document, &adapters)), []);
        assert_eq!(
            runner.tick(60_000 + SETTLE_MS, &inputs(&document, &adapters)),
            [AutomationStep::Activate(plant)]
        );
    }

    #[test]
    fn the_switch_stands_before_the_commands_of_the_program() {
        let command = |command, label| TrayItem::Command {
            command,
            label,
            enabled: true,
        };
        let items = vec![
            TrayItem::Note("No profiles".to_owned()),
            TrayItem::Separator,
            command(AppCommand::ShowWindow, "Open netmorph"),
            command(AppCommand::Quit, "Exit"),
        ];
        let with = with_automation(items.clone(), true);
        assert_eq!(with.len(), items.len() + 2);
        assert_eq!(
            with[2],
            TrayItem::Check {
                command: AppCommand::ToggleAutomation,
                label: "Activate automatically",
                checked: true,
            }
        );
        assert_eq!(with[3], TrayItem::Separator);
        assert_eq!(with[4], items[2]);
    }

    #[test]
    fn a_condition_offers_kinds_and_the_adapters_shown() {
        let adapters = vec![
            adapter(1, "Ethernet", AdapterKind::Lan, AdapterStatus::Connected),
            adapter(2, "Hidden", AdapterKind::Lan, AdapterStatus::Connected),
        ];
        let hidden = BTreeSet::from([adapters[1].id]);
        let labels = |current: &AdapterReference| {
            let (options, selected) = condition_adapters(&adapters, &hidden, current);
            (
                options
                    .into_iter()
                    .map(|option| option.label)
                    .collect::<Vec<_>>(),
                selected,
            )
        };
        assert_eq!(
            labels(&any_adapter(ConnectionKind::Wlan)),
            (
                vec![
                    "Any LAN adapter".to_owned(),
                    "Any WLAN adapter".to_owned(),
                    "Ethernet".to_owned()
                ],
                1
            )
        );
        // A hidden adapter shows while it is the chosen one.
        let chosen = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapters[1]));
        assert_eq!(labels(&chosen).0[3], "Hidden");
        assert_eq!(labels(&chosen).1, 3);
        let gone = AdapterReference::Fixed(FixedAdapter::from_adapter(&adapter(
            9,
            "USB",
            AdapterKind::Lan,
            AdapterStatus::Connected,
        )));
        assert_eq!(labels(&gone).0[3], "USB (not present)");
    }
}
