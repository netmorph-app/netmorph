// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Automation" of the main window: every profile with conditions in
//! the order of its precedence, each condition with what is true right now,
//! what the automation does about it, and the newest lines of its log.
//!
//! [`AutomationRunner::overview`] builds the overview from what the app
//! knows; the application hands it to [`AutomationPage`] whenever it
//! changed. Details in
//! `docs/automation.md#overview-and-notification`.

use std::collections::VecDeque;

use netmorph_core::automation::{self, Facts, Standing, Verdict};
use netmorph_core::log::{self, Level, LogEntry};
use netmorph_core::profile::{ItemId, ProfileDocument};
use netmorph_i18n::tr;

use crate::automation::{AutomationInputs, AutomationRunner, Phase};

/// Most lines of the log the area keeps.
pub const MAX_LOG_ROWS: usize = 200;

/// The mark of a profile or a condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Light {
    /// Met; for a profile: it is the one the automation chooses.
    Met,
    /// Not met.
    NotMet,
    /// Cannot be told yet.
    Unknown,
    /// Does not matter: the profile is switched off or a profile further up
    /// comes first.
    Irrelevant,
}

impl From<Verdict> for Light {
    fn from(verdict: Verdict) -> Self {
        match verdict {
            Verdict::Met => Self::Met,
            Verdict::NotMet => Self::NotMet,
            Verdict::Unknown => Self::Unknown,
        }
    }
}

/// One condition of a profile in the overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionLine {
    /// The condition as the log names it, e.g. `any LAN adapter connected`.
    pub text: String,
    /// Whether it is met right now.
    pub light: Light,
}

/// One profile with conditions in the overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRow {
    /// ID of the profile.
    pub id: ItemId,
    /// Its name.
    pub name: String,
    /// Names of its groups, joined with " / "; empty on the top level.
    pub path: String,
    /// Its mark.
    pub light: Light,
    /// What the mark means, e.g. `Conditions met`.
    pub state: String,
    /// What follows from it, e.g. `Is activated in 3 s`.
    pub note: Option<String>,
    /// How the conditions are combined, if there are several.
    pub combined: Option<&'static str>,
    /// The conditions.
    pub conditions: Vec<ConditionLine>,
}

/// What the area "Automation" shows about the profiles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationOverview {
    /// Whether the main switch is on.
    pub on: bool,
    /// What the automation does right now, one sentence.
    pub headline: String,
    /// The profiles with conditions, the one with the highest precedence
    /// first.
    pub rows: Vec<AutomationRow>,
    /// Number of profiles without conditions.
    pub without: usize,
    /// What could not be read for the conditions.
    pub problems: Vec<String>,
}

fn quoted(document: &ProfileDocument, id: ItemId) -> String {
    document.find_profile(id).map_or_else(
        || tr!("common.a-deleted-profile").to_owned(),
        |profile| format!("\"{}\"", profile.name),
    )
}

fn seconds_text(seconds: u64) -> String {
    match seconds {
        0 => tr!("automation-overview.now").to_owned(),
        seconds => tr!("automation-overview.in-s", seconds),
    }
}

impl AutomationRunner {
    /// The overview for the area "Automation" with what the app knows now.
    /// Switched off, it shows what the automation would choose.
    pub fn overview(&self, now: u64, inputs: &AutomationInputs<'_>) -> AutomationOverview {
        let on = self.is_on();
        let Some(document) = inputs.document else {
            return AutomationOverview {
                on,
                headline: tr!("automation-overview.the-profiles-have-not-been").to_owned(),
                ..AutomationOverview::default()
            };
        };
        let facts = Facts {
            adapters: inputs.adapters,
            hidden: inputs.hidden,
            observed: inputs.observed,
            time: inputs.time,
            user: inputs.user.into(),
        };
        let phase = if on { self.phase(now) } else { Phase::Idle };
        let standings = automation::standings(document, &facts);
        let rows: Vec<AutomationRow> = standings
            .iter()
            .filter_map(|&(id, standing)| {
                let profile = document.find_profile(id)?;
                let automation = profile.automation.as_ref()?;
                Some(row(
                    document,
                    profile.name.clone(),
                    id,
                    automation,
                    standing,
                    &facts,
                    &phase,
                ))
            })
            .collect();
        let without = document
            .all_profiles()
            .into_iter()
            .filter(|profile| profile.automation.is_none())
            .count();
        AutomationOverview {
            on,
            headline: headline(document, on, &standings, &phase),
            rows,
            without,
            problems: inputs.observed.problems.clone(),
        }
    }
}

fn row(
    document: &ProfileDocument,
    name: String,
    id: ItemId,
    automation: &automation::Automation,
    standing: Standing,
    facts: &Facts<'_>,
    phase: &Phase,
) -> AutomationRow {
    let (light, state, note) = match standing {
        Standing::Off if automation.conditions.is_empty() => (
            Light::Irrelevant,
            tr!("automation-overview.no-conditions"),
            None,
        ),
        Standing::Off => (
            Light::Irrelevant,
            tr!("automation-overview.switched-off-for-this-profile"),
            None,
        ),
        Standing::Chosen => (
            Light::Met,
            tr!("automation-overview.conditions-met"),
            chosen_note(id, phase),
        ),
        Standing::Outranked(first) => (
            Light::Irrelevant,
            tr!("automation-overview.conditions-met"),
            Some(tr!(
                "automation-overview.above-comes-first",
                first = quoted(document, first)
            )),
        ),
        Standing::Waiting(first) => (
            Light::Unknown,
            tr!("automation-overview.conditions-met"),
            Some(tr!(
                "automation-overview.waits-for-above-which-cannot",
                first = quoted(document, first)
            )),
        ),
        Standing::NotMet => (
            Light::NotMet,
            tr!("automation-overview.conditions-not-met"),
            None,
        ),
        Standing::Unknown => (
            Light::Unknown,
            tr!("automation-overview.cannot-be-checked-yet"),
            None,
        ),
    };
    AutomationRow {
        id,
        name,
        path: document
            .groups_above(id)
            .iter()
            .map(|group| group.name.as_str())
            .collect::<Vec<_>>()
            .join(" / "),
        light,
        state: state.to_owned(),
        note,
        combined: (automation.conditions.len() > 1).then(|| automation.match_mode.label()),
        conditions: automation
            .conditions
            .iter()
            .map(|condition| ConditionLine {
                text: condition.describe(),
                // The conditions of a profile that is switched off are not
                // read.
                light: if standing == Standing::Off {
                    Light::Irrelevant
                } else {
                    condition.evaluate(facts).into()
                },
            })
            .collect(),
    }
}

/// What the runner does about the chosen profile `id`.
fn chosen_note(id: ItemId, phase: &Phase) -> Option<String> {
    match phase {
        Phase::Running(running) if *running == id => {
            Some(tr!("automation-overview.is-being-activated").to_owned())
        }
        Phase::Due(due, seconds) if *due == id => Some(tr!(
            "automation-overview.is-activated",
            when = seconds_text(*seconds)
        )),
        Phase::Refused(refused, reason) if *refused == id => {
            Some(tr!("automation-overview.cannot-be-activated-now", reason))
        }
        Phase::Done(done, line) if *done == id => line.clone(),
        _ => None,
    }
}

fn headline(
    document: &ProfileDocument,
    on: bool,
    standings: &[(ItemId, Standing)],
    phase: &Phase,
) -> String {
    if !on {
        return tr!("automation-overview.automatic-activation-is-off-the").to_owned();
    }
    if let Phase::Running(id) = phase {
        return tr!(
            "automation-overview.activating",
            profile = quoted(document, *id)
        );
    }
    let find = |wanted: Standing| {
        standings
            .iter()
            .find(|(_, standing)| *standing == wanted)
            .map(|(id, _)| *id)
    };
    if let Some(id) = find(Standing::Chosen) {
        let name = quoted(document, id);
        return match phase {
            Phase::Due(due, seconds) if *due == id => {
                tr!(
                    "automation-overview.profile-is-activated",
                    name,
                    when = seconds_text(*seconds)
                )
            }
            Phase::Refused(refused, reason) if *refused == id => {
                tr!(
                    "automation-overview.profile-cannot-be-activated-now",
                    name,
                    reason
                )
            }
            Phase::Done(done, Some(line)) if *done == id => line.clone(),
            _ => tr!("automation-overview.the-conditions-of-are-met", name),
        };
    }
    if let Some(id) = find(Standing::Unknown) {
        return tr!(
            "automation-overview.nothing-is-activated-while-the",
            profile = quoted(document, id)
        );
    }
    if standings
        .iter()
        .all(|(_, standing)| *standing == Standing::Off)
    {
        return tr!("automation-overview.no-profile-has-conditions-that").to_owned();
    }
    tr!("automation-overview.no-profile-has-its-conditions").to_owned()
}

/// A line of the log of the automation in the area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationLogRow {
    /// Local time, `yyyy-MM-dd HH:mm:ss`.
    pub time: String,
    /// Importance.
    pub level: Level,
    /// Text of the entry.
    pub text: String,
}

/// State of the area "Automation": the overview and the newest lines of
/// the log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationPage {
    overview: AutomationOverview,
    /// The newest line first.
    log: VecDeque<AutomationLogRow>,
    utc_offset_minutes: i32,
}

impl AutomationPage {
    /// An empty area that shows times shifted from UTC by
    /// `utc_offset_minutes`.
    pub fn new(utc_offset_minutes: i32) -> Self {
        Self {
            utc_offset_minutes,
            ..Self::default()
        }
    }

    /// The overview.
    pub fn overview(&self) -> &AutomationOverview {
        &self.overview
    }

    /// Takes a new overview. Returns whether it differs from the one shown.
    pub fn set_overview(&mut self, overview: AutomationOverview) -> bool {
        let changed = overview != self.overview;
        if changed {
            self.overview = overview;
        }
        changed
    }

    /// The lines of the log, the newest first.
    pub fn log(&self) -> impl ExactSizeIterator<Item = &AutomationLogRow> {
        self.log.iter()
    }

    /// Adds entries of the log, the oldest first.
    pub fn add_log<'a>(&mut self, entries: impl IntoIterator<Item = &'a LogEntry>) {
        for entry in entries {
            self.log.push_front(AutomationLogRow {
                time: log::display_time(&entry.time, self.utc_offset_minutes)
                    .unwrap_or_else(|| entry.time.clone()),
                level: entry.level,
                text: entry.message.clone(),
            });
        }
        self.log.truncate(MAX_LOG_ROWS);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use netmorph_core::adapter::{
        AdapterId, AdapterKind, AdapterStatus, ConnectionKind, NetworkAdapter,
    };
    use netmorph_core::automation::{
        AdapterCondition, Automation, Condition, LinkState, MatchMode, SETTLE_MS, any_adapter,
    };
    use netmorph_core::condition::{Observed, PingCondition, Reachability};
    use netmorph_core::preferences::AutomationNotice;
    use netmorph_core::profile::{Profile, ProfileGroup};
    use netmorph_protocol::message::{ActivationReport, StepStatus};

    use crate::automation::{AutomationStep, COUNTDOWN_MS};

    fn adapters(lan: AdapterStatus) -> Vec<NetworkAdapter> {
        [
            ("Ethernet", AdapterKind::Lan, lan),
            ("Wi-Fi", AdapterKind::Wlan, AdapterStatus::Connected),
        ]
        .into_iter()
        .enumerate()
        .map(|(number, (name, kind, status))| NetworkAdapter {
            id: AdapterId::from_u128(number as u128 + 1),
            name: name.to_owned(),
            description: String::new(),
            kind,
            status,
            mac_address: None,
            permanent_mac_address: None,
        })
        .collect()
    }

    fn link(kind: ConnectionKind, state: LinkState) -> Condition {
        Condition::Adapter(AdapterCondition {
            adapter: any_adapter(kind),
            state,
        })
    }

    fn profile(name: &str, match_mode: MatchMode, conditions: Vec<Condition>) -> Profile {
        let mut profile = Profile::new(name);
        profile.automation = Some(Automation {
            apply: true,
            match_mode,
            conditions,
        });
        profile
    }

    /// "Plant" in a group with LAN and a ping, "Office" with LAN or WLAN,
    /// "Home" without LAN, "Off" switched off, "Manual" without conditions.
    fn document() -> ProfileDocument {
        let mut group = ProfileGroup::new("Line 1");
        group.profiles = vec![profile(
            "Plant",
            MatchMode::All,
            vec![
                link(ConnectionKind::Lan, LinkState::Connected),
                Condition::Ping(PingCondition {
                    host: "10.0.0.1".to_owned(),
                    state: Reachability::Reachable,
                }),
            ],
        )];
        let mut off = profile(
            "Off",
            MatchMode::All,
            vec![link(ConnectionKind::Wlan, LinkState::Connected)],
        );
        off.automation.as_mut().unwrap().apply = false;
        ProfileDocument {
            groups: vec![group],
            profiles: vec![
                profile(
                    "Office",
                    MatchMode::Any,
                    vec![
                        link(ConnectionKind::Lan, LinkState::Connected),
                        link(ConnectionKind::Wlan, LinkState::Connected),
                    ],
                ),
                profile(
                    "Home",
                    MatchMode::All,
                    vec![link(ConnectionKind::Lan, LinkState::Disconnected)],
                ),
                off,
                Profile::new("Manual"),
                profile("Empty", MatchMode::All, Vec::new()),
            ],
        }
    }

    const NONE: &BTreeSet<AdapterId> = &BTreeSet::new();

    fn inputs<'a>(
        document: &'a ProfileDocument,
        adapters: &'a [NetworkAdapter],
        observed: &'a Observed,
    ) -> AutomationInputs<'a> {
        AutomationInputs {
            document: Some(document),
            adapters: Some(adapters),
            hidden: NONE,
            observed,
            time: None,
            user: None,
            busy: false,
        }
    }

    fn answers(answer: bool) -> Observed {
        Observed {
            pings: [("10.0.0.1".to_owned(), answer)].into(),
            ..Observed::default()
        }
    }

    fn states(overview: &AutomationOverview) -> Vec<(&str, Light, &str, Option<&str>)> {
        overview
            .rows
            .iter()
            .map(|row| {
                (
                    row.name.as_str(),
                    row.light,
                    row.state.as_str(),
                    row.note.as_deref(),
                )
            })
            .collect()
    }

    #[test]
    fn switched_off_the_overview_shows_what_would_be_chosen() {
        let document = document();
        let adapters = adapters(AdapterStatus::Connected);
        let observed = answers(true);
        let runner = AutomationRunner::default();
        let overview = runner.overview(0, &inputs(&document, &adapters, &observed));
        assert!(!overview.on);
        assert_eq!(
            overview.headline,
            "Automatic activation is off. The list shows what it would do."
        );
        assert_eq!(
            states(&overview),
            [
                ("Plant", Light::Met, "Conditions met", None),
                (
                    "Office",
                    Light::Irrelevant,
                    "Conditions met",
                    Some("\"Plant\" above comes first")
                ),
                ("Home", Light::NotMet, "Conditions not met", None),
                (
                    "Off",
                    Light::Irrelevant,
                    "Switched off for this profile",
                    None
                ),
                ("Empty", Light::Irrelevant, "No conditions", None),
            ]
        );
        assert_eq!(overview.without, 1);
        let plant = &overview.rows[0];
        assert_eq!(plant.path, "Line 1");
        assert_eq!(plant.combined, Some("All conditions"));
        assert_eq!(
            plant.conditions,
            [
                ConditionLine {
                    text: "any LAN adapter connected".to_owned(),
                    light: Light::Met
                },
                ConditionLine {
                    text: "10.0.0.1 answers a ping".to_owned(),
                    light: Light::Met
                },
            ]
        );
        assert_eq!(overview.rows[1].combined, Some("At least one condition"));
        assert_eq!(overview.rows[2].combined, None);
        // The conditions of a profile that is switched off are not read.
        assert_eq!(overview.rows[3].conditions[0].light, Light::Irrelevant);
    }

    #[test]
    fn what_cannot_be_checked_keeps_the_profiles_below_waiting() {
        let document = document();
        let adapters = adapters(AdapterStatus::Connected);
        let observed = Observed {
            problems: vec!["The gateways cannot be read: no".to_owned()],
            ..Observed::default()
        };
        let mut runner = AutomationRunner::default();
        runner.set_on(true);
        let overview = runner.overview(0, &inputs(&document, &adapters, &observed));
        assert_eq!(
            overview.headline,
            "Nothing is activated while the conditions of \"Plant\" cannot be checked"
        );
        assert_eq!(
            states(&overview)[..2],
            [
                ("Plant", Light::Unknown, "Cannot be checked yet", None),
                (
                    "Office",
                    Light::Unknown,
                    "Conditions met",
                    Some("Waits for \"Plant\" above, which cannot be checked yet")
                ),
            ]
        );
        assert_eq!(overview.rows[0].conditions[1].light, Light::Unknown);
        assert_eq!(overview.problems, ["The gateways cannot be read: no"]);

        // No answer to the ping: "Office" is the choice.
        let observed = answers(false);
        let overview = runner.overview(0, &inputs(&document, &adapters, &observed));
        assert_eq!(overview.headline, "The conditions of \"Office\" are met");
        assert_eq!(overview.rows[0].light, Light::NotMet);
        assert_eq!(overview.rows[0].conditions[1].light, Light::NotMet);
        assert_eq!(overview.rows[1].light, Light::Met);
    }

    #[test]
    fn the_overview_follows_the_activation() {
        let document = document();
        let plant = document.groups[0].profiles[0].id;
        let adapters = adapters(AdapterStatus::Connected);
        let observed = answers(true);
        let inputs = inputs(&document, &adapters, &observed);
        let mut runner = AutomationRunner::default();
        runner.set_on(true);
        runner.set_notice(AutomationNotice::Countdown);
        let line = |runner: &AutomationRunner, now| {
            let overview = runner.overview(now, &inputs);
            assert!(overview.on);
            (overview.headline.clone(), overview.rows[0].note.clone())
        };
        runner.tick(0, &inputs);
        assert_eq!(
            line(&runner, 1_500),
            (
                "\"Plant\" is activated in 4 s".to_owned(),
                Some("Is activated in 4 s".to_owned())
            )
        );
        // The countdown follows the settle time.
        runner.tick(SETTLE_MS, &inputs);
        assert_eq!(
            line(&runner, SETTLE_MS + 500).0,
            "\"Plant\" is activated in 10 s"
        );
        let due = SETTLE_MS + COUNTDOWN_MS;
        assert_eq!(runner.tick(due, &inputs), [AutomationStep::Activate(plant)]);
        runner.activation_refused(due, "the service is not available");
        assert_eq!(
            line(&runner, due + 1_000),
            (
                "\"Plant\" cannot be activated now: the service is not available".to_owned(),
                Some("Cannot be activated now: the service is not available".to_owned())
            )
        );
        let again = due + SETTLE_MS;
        assert_eq!(
            runner.tick(again, &inputs),
            [AutomationStep::Activate(plant)]
        );
        runner.activation_started(again);
        assert_eq!(
            line(&runner, again),
            (
                "Activating \"Plant\"…".to_owned(),
                Some("Is being activated".to_owned())
            )
        );
        let report = ActivationReport {
            activation_id: "a".to_owned(),
            profile_id: "p".to_owned(),
            profile_name: "Plant".to_owned(),
            status: StepStatus::Succeeded,
            steps: Vec::new(),
        };
        runner.activation_finished(Ok(&report));
        assert_eq!(
            line(&runner, again + 1_000),
            (
                "\"Plant\" activated".to_owned(),
                Some("\"Plant\" activated".to_owned())
            )
        );
    }

    #[test]
    fn without_profiles_or_conditions_the_headline_says_so() {
        let adapters = adapters(AdapterStatus::Connected);
        let observed = Observed::default();
        let mut runner = AutomationRunner::default();
        runner.set_on(true);
        let empty = ProfileDocument::default();
        let waiting = AutomationInputs {
            document: None,
            ..inputs(&empty, &adapters, &observed)
        };
        assert_eq!(
            runner.overview(0, &waiting).headline,
            "The profiles have not been read yet."
        );
        let mut document = document();
        document.groups.clear();
        document.profiles.drain(..2);
        let overview = runner.overview(0, &inputs(&document, &adapters, &observed));
        assert_eq!(
            overview.headline,
            "No profile has conditions that are switched on."
        );
        let mut document = self::document();
        document.groups.clear();
        document.profiles.remove(0);
        let overview = runner.overview(0, &inputs(&document, &adapters, &observed));
        assert_eq!(
            overview.headline,
            "No profile has its conditions met. Nothing is activated."
        );
    }

    #[test]
    fn the_page_keeps_the_newest_lines_of_the_log_first() {
        let mut page = AutomationPage::new(60);
        let entry = |time: &str, level, message: &str| LogEntry {
            time: time.to_owned(),
            ..LogEntry::new(level, "automation", message)
        };
        page.add_log(&[
            entry("2026-12-10T15:33:55.000Z", Level::Info, "switched on"),
            entry("2026-12-10T23:34:01.120Z", Level::Warning, "waiting"),
        ]);
        assert_eq!(
            page.log().cloned().collect::<Vec<_>>(),
            [
                AutomationLogRow {
                    time: "2026-12-11 00:34:01".to_owned(),
                    level: Level::Warning,
                    text: "waiting".to_owned(),
                },
                AutomationLogRow {
                    time: "2026-12-10 16:33:55".to_owned(),
                    level: Level::Info,
                    text: "switched on".to_owned(),
                },
            ]
        );
        let many: Vec<LogEntry> = (0..MAX_LOG_ROWS)
            .map(|number| entry("x", Level::Info, &number.to_string()))
            .collect();
        page.add_log(&many);
        assert_eq!(page.log().len(), MAX_LOG_ROWS);
        assert_eq!(page.log().next().unwrap().text, "199");
        // A time that cannot be read is shown as written.
        assert_eq!(page.log().next().unwrap().time, "x");

        let overview = AutomationOverview {
            headline: "x".to_owned(),
            ..AutomationOverview::default()
        };
        assert!(page.set_overview(overview.clone()));
        assert!(!page.set_overview(overview));
        assert_eq!(page.overview().headline, "x");
    }
}
