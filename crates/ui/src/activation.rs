// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The activation dialog: progress and result of every step, the log of a
//! failed activation, cancel, retry and closing by itself after success.

use netmorph_core::profile::ItemId;
use netmorph_i18n::{decimal_separator, tr};
use netmorph_protocol::message::{
    ActivationReport, Event, LogEntry, LogLevel, LogQuery, StepContext, StepStatus,
};
use serde_json::Value;

/// How long a successful activation stays visible before the dialog closes
/// by itself, in milliseconds.
pub const AUTO_CLOSE_DELAY_MS: u64 = 1500;

/// Most log entries of one activation the dialog shows.
const DETAIL_LIMIT: u32 = 100;

/// The query for the log of one activation: its entries from level info on.
pub fn activation_log_query(activation_id: &str) -> LogQuery {
    LogQuery {
        activation_id: Some(activation_id.to_owned()),
        min_level: Some(LogLevel::Info),
        limit: Some(DETAIL_LIMIT),
        ..LogQuery::default()
    }
}

/// State of one step in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    /// Planned, not yet started.
    Pending,
    /// The service waits this many seconds before the step.
    Waiting(u32),
    /// The step runs.
    Running,
    /// The step ended.
    Done(StepStatus),
    /// The activation ended without a result for the step, for example
    /// because the connection to the service broke.
    NoResult,
}

/// One step of the activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    /// Position in the order of execution, from 1.
    pub number: usize,
    /// Title of the step.
    pub title: String,
    /// Name of the subprofile.
    pub subprofile: String,
    /// Whether the step runs in this program instead of the service.
    pub user: bool,
    /// State of the step.
    pub state: StepState,
    /// Text of the result, for example why the step failed.
    pub message: Option<String>,
    /// How long the step ran.
    pub duration_ms: Option<u64>,
}

impl StepRow {
    fn new(number: usize, title: String, subprofile: String, user: bool) -> Self {
        Self {
            number,
            title,
            subprofile,
            user,
            state: StepState::Pending,
            message: None,
            duration_ms: None,
        }
    }

    /// Text of the state, e.g. `Done, 120 ms` or `Waiting 5 s`.
    pub fn state_text(&self) -> String {
        let text = match self.state {
            StepState::Pending => return tr!("activation.pending").to_owned(),
            StepState::Waiting(seconds) => return tr!("activation.waiting-s", seconds),
            StepState::Running => return tr!("activation.running").to_owned(),
            StepState::NoResult => return tr!("activation.no-result").to_owned(),
            StepState::Done(StepStatus::Canceled) => return tr!("activation.canceled").to_owned(),
            StepState::Done(StepStatus::Succeeded) => tr!("activation.done"),
            StepState::Done(StepStatus::Skipped) => tr!("common.unchanged"),
            StepState::Done(StepStatus::Warning) => tr!("activation.warning"),
            StepState::Done(StepStatus::Failed) => tr!("activation.failed"),
        };
        match self.duration_ms {
            Some(ms) => format!("{text}, {}", duration_text(ms)),
            None => text.to_owned(),
        }
    }

    /// Line below the title: subprofile, and where the step runs.
    pub fn detail(&self) -> String {
        if self.user {
            tr!(
                "activation.runs-in-this-program",
                subprofile = self.subprofile
            )
        } else {
            self.subprofile.clone()
        }
    }

    fn is_open(&self) -> bool {
        matches!(
            self.state,
            StepState::Pending | StepState::Waiting(_) | StepState::Running
        )
    }
}

/// A duration for the user: `120 ms` or `2.4 s`.
fn duration_text(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        // Tenths of a second; the precision lost in the cast does not show.
        #[allow(clippy::cast_precision_loss)]
        let seconds = ms as f64 / 1000.0;
        format!("{seconds:.1} s").replace('.', decimal_separator())
    }
}

/// One line of the log of the activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailRow {
    /// Local time, `yyyy-MM-dd HH:mm:ss`.
    pub time: String,
    /// Importance.
    pub level: LogLevel,
    /// Text, with the reason of a step if it has one.
    pub text: String,
}

/// The log of the activation, shown when it did not succeed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Details {
    /// Not needed: the activation runs or succeeded.
    None,
    /// Asked from the service.
    Loading,
    /// The entries, oldest first.
    Loaded(Vec<DetailRow>),
    /// The log cannot be read, with the reason.
    Failed(String),
}

impl Details {
    /// The entries as text to copy: one line per entry.
    pub fn copy_text(&self) -> Option<String> {
        let Self::Loaded(rows) = self else {
            return None;
        };
        Some(
            rows.iter()
                .map(|row| format!("{} {} {}", row.time, level_text(row.level), row.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
}

/// Name of a log level as in the log file.
pub fn level_text(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Debug => "debug",
        LogLevel::Info => "info",
        LogLevel::Warning => "warning",
        LogLevel::Error => "error",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Asked the service, the plan has not arrived yet.
    Starting,
    Running,
    /// Cancel was sent; the current step runs to its end.
    Canceling,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// The service reported the end.
    Report(ActivationReport),
    /// The call failed without a report.
    Failed(String),
}

/// What the window does after [`ActivationDialog::finish`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Finished {
    /// Read the log of this activation for the details.
    pub load_details: Option<String>,
    /// Close the dialog after [`AUTO_CLOSE_DELAY_MS`] if
    /// [`ActivationDialog::auto_close_due`] still agrees for this run.
    pub auto_close: Option<u64>,
}

/// The activation dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationDialog {
    profile_id: ItemId,
    profile: String,
    run: u64,
    activation_id: Option<String>,
    steps: Vec<StepRow>,
    phase: Phase,
    outcome: Option<Outcome>,
    details: Details,
    details_open: bool,
    close_on_success: bool,
    utc_offset_minutes: i32,
}

impl ActivationDialog {
    /// The dialog for an activation of the profile that was just asked for.
    /// `run` identifies the activation for [`Self::auto_close_due`]; the
    /// window numbers its runs, so that a timer of an earlier dialog cannot
    /// close a later one.
    pub fn new(
        profile_id: ItemId,
        profile: impl Into<String>,
        run: u64,
        close_on_success: bool,
        utc_offset_minutes: i32,
    ) -> Self {
        Self {
            profile_id,
            profile: profile.into(),
            run,
            activation_id: None,
            steps: Vec::new(),
            phase: Phase::Starting,
            outcome: None,
            details: Details::None,
            details_open: false,
            close_on_success,
            utc_offset_minutes,
        }
    }

    /// ID of the activated profile.
    pub fn profile_id(&self) -> ItemId {
        self.profile_id
    }

    /// Name of the profile.
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// The steps in the order they run.
    pub fn steps(&self) -> &[StepRow] {
        &self.steps
    }

    /// Whether the activation runs.
    pub fn is_running(&self) -> bool {
        self.phase != Phase::Finished
    }

    /// Whether "Cancel" is possible: the activation runs and cancel has not
    /// been asked for yet.
    pub fn can_cancel(&self) -> bool {
        matches!(self.phase, Phase::Starting | Phase::Running)
    }

    /// Headline of the dialog.
    pub fn title(&self) -> String {
        tr!("activation.activate", profile = self.profile)
    }

    /// Takes an event of the service. Events of another activation, such
    /// as a late one of an earlier run, are dropped.
    pub fn handle(&mut self, event: &Event) {
        if self.phase == Phase::Finished {
            return;
        }
        if let Event::ActivationPlanned {
            activation_id,
            profile_name,
            steps,
            ..
        } = event
        {
            if self.activation_id.is_some() {
                return;
            }
            self.activation_id = Some(activation_id.clone());
            profile_name.clone_into(&mut self.profile);
            self.steps = steps
                .iter()
                .enumerate()
                .map(|(position, step)| {
                    StepRow::new(
                        position + 1,
                        step.title.clone(),
                        step.subprofile.clone(),
                        step.context == StepContext::User,
                    )
                })
                .collect();
            if self.phase == Phase::Starting {
                self.phase = Phase::Running;
            }
            return;
        }
        let (id, index) = match event {
            Event::Waiting {
                activation_id,
                index,
                ..
            }
            | Event::StepStarted {
                activation_id,
                index,
            } => (activation_id, *index),
            Event::StepCompleted {
                activation_id,
                step,
            } => (activation_id, step.index),
            Event::ActivationPlanned { .. } => return,
        };
        if self.activation_id.as_ref() != Some(id) {
            return;
        }
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|index| self.steps.get_mut(index))
        else {
            return;
        };
        match event {
            Event::Waiting { seconds, .. } => row.state = StepState::Waiting(*seconds),
            Event::StepStarted { .. } => row.state = StepState::Running,
            Event::StepCompleted { step, .. } => {
                row.state = StepState::Done(step.status);
                row.message.clone_from(&step.message);
                row.duration_ms = Some(step.duration_ms);
            }
            Event::ActivationPlanned { .. } => {}
        }
    }

    /// The user pressed "Cancel". Returns whether to send the cancel to the
    /// service.
    pub fn request_cancel(&mut self) -> bool {
        if self.can_cancel() {
            self.phase = Phase::Canceling;
            true
        } else {
            false
        }
    }

    /// The end of the activation. The report of the service decides the
    /// state of every step; steps without a result are marked as such.
    pub fn finish(&mut self, result: Result<ActivationReport, String>) -> Finished {
        if self.phase == Phase::Finished {
            return Finished::default();
        }
        self.phase = Phase::Finished;
        let mut finished = Finished::default();
        match result {
            Ok(report) => {
                for step in &report.steps {
                    let Ok(index) = usize::try_from(step.index) else {
                        continue;
                    };
                    // Without the plan the titles are unknown.
                    while self.steps.len() <= index {
                        let number = self.steps.len() + 1;
                        self.steps.push(StepRow::new(
                            number,
                            tr!("activation.step", number),
                            String::new(),
                            false,
                        ));
                    }
                    let row = &mut self.steps[index];
                    row.state = StepState::Done(step.status);
                    row.message.clone_from(&step.message);
                    row.duration_ms = Some(step.duration_ms);
                }
                self.mark_open_steps();
                self.activation_id = Some(report.activation_id.clone());
                if is_success(report.status) {
                    if self.close_on_success {
                        finished.auto_close = Some(self.run);
                    }
                } else {
                    finished.load_details = Some(report.activation_id.clone());
                }
                report.profile_name.clone_into(&mut self.profile);
                self.outcome = Some(Outcome::Report(report));
            }
            Err(error) => {
                self.mark_open_steps();
                finished.load_details.clone_from(&self.activation_id);
                self.outcome = Some(Outcome::Failed(error));
            }
        }
        if finished.load_details.is_some() {
            self.details = Details::Loading;
        }
        finished
    }

    fn mark_open_steps(&mut self) {
        for row in self.steps.iter_mut().filter(|row| row.is_open()) {
            row.state = StepState::NoResult;
        }
    }

    /// Overall status once the activation ended; a failed call counts as
    /// failed.
    pub fn result(&self) -> Option<StepStatus> {
        match self.outcome.as_ref()? {
            Outcome::Report(report) => Some(report.status),
            Outcome::Failed(_) => Some(StepStatus::Failed),
        }
    }

    /// Fraction of the steps that ended, from 0 to 1, while the activation
    /// runs.
    pub fn progress(&self) -> Option<f32> {
        if !self.is_running() || self.steps.is_empty() {
            return None;
        }
        let done = self
            .steps
            .iter()
            .filter(|row| matches!(row.state, StepState::Done(_)))
            .count();
        // Step counts are small, the cast loses nothing.
        #[allow(clippy::cast_precision_loss)]
        Some(done as f32 / self.steps.len() as f32)
    }

    /// What happens now, or the result with the first step that did not
    /// succeed.
    pub fn status_text(&self) -> String {
        match (&self.phase, &self.outcome) {
            (Phase::Starting, _) => tr!("activation.starting-the-activation").to_owned(),
            (Phase::Canceling, _) => tr!("activation.canceling-after-the-current-step").to_owned(),
            (Phase::Running, _) => self.running_text(),
            (Phase::Finished, Some(Outcome::Failed(error))) => {
                tr!("activation.the-activation-did-not-run", error)
            }
            (Phase::Finished, Some(Outcome::Report(report))) => self.result_text(report.status),
            (Phase::Finished, None) => String::new(),
        }
    }

    fn running_text(&self) -> String {
        let total = self.steps.len();
        if total == 0 {
            return tr!("activation.nothing-to-apply").to_owned();
        }
        for row in &self.steps {
            match row.state {
                StepState::Running => {
                    return tr!(
                        "activation.step-of",
                        number = row.number,
                        total,
                        title = row.title
                    );
                }
                StepState::Waiting(seconds) => {
                    return tr!(
                        "activation.waiting-s-before-step",
                        seconds,
                        number = row.number
                    );
                }
                _ => {}
            }
        }
        let done = self.steps.iter().filter(|row| !row.is_open()).count();
        tr!("activation.of-steps-done", done, total)
    }

    fn result_text(&self, status: StepStatus) -> String {
        let first = |wanted: StepStatus| {
            self.steps
                .iter()
                .find(|row| row.state == StepState::Done(wanted))
                .map(|row| match &row.message {
                    Some(message) => tr!(
                        "activation.step-with-message",
                        number = row.number,
                        title = row.title,
                        message
                    ),
                    None => tr!(
                        "activation.step-with-title",
                        number = row.number,
                        title = row.title
                    ),
                })
        };
        match status {
            StepStatus::Succeeded | StepStatus::Skipped if self.steps.is_empty() => {
                tr!("activation.activated-the-profile-applies-no").to_owned()
            }
            StepStatus::Succeeded | StepStatus::Skipped => tr!("activation.activated").to_owned(),
            StepStatus::Warning => match first(StepStatus::Warning) {
                Some(step) => tr!("activation.activated-with-warnings-first", step),
                None => tr!("activation.activated-with-warnings").to_owned(),
            },
            StepStatus::Failed => match first(StepStatus::Failed) {
                Some(step) => tr!("activation.activation-failed-first", step),
                None => tr!("activation.activation-failed").to_owned(),
            },
            StepStatus::Canceled => tr!("activation.activation-canceled").to_owned(),
        }
    }

    /// The report of the service, once it arrived.
    pub fn report(&self) -> Option<&ActivationReport> {
        match self.outcome.as_ref()? {
            Outcome::Report(report) => Some(report),
            Outcome::Failed(_) => None,
        }
    }

    /// The error of a call that failed without report.
    pub fn error(&self) -> Option<&str> {
        match self.outcome.as_ref()? {
            Outcome::Failed(error) => Some(error),
            Outcome::Report(_) => None,
        }
    }

    /// The log of the activation.
    pub fn details(&self) -> &Details {
        &self.details
    }

    /// Whether the log of the activation is unfolded.
    pub fn details_open(&self) -> bool {
        self.details_open
    }

    /// Unfolds or folds the log of the activation.
    pub fn toggle_details(&mut self) {
        self.details_open = !self.details_open;
    }

    /// Takes the log of an activation. Entries of another activation than
    /// the shown one are dropped.
    pub fn details_loaded(&mut self, activation_id: &str, result: Result<Vec<LogEntry>, String>) {
        if self.phase != Phase::Finished || self.activation_id.as_deref() != Some(activation_id) {
            return;
        }
        self.details = match result {
            Ok(entries) => Details::Loaded(
                entries
                    .iter()
                    .map(|entry| DetailRow {
                        time: netmorph_core::log::display_time(
                            &entry.time,
                            self.utc_offset_minutes,
                        )
                        .unwrap_or_else(|| entry.time.clone()),
                        level: entry.level,
                        text: match entry.fields.get("reason").and_then(Value::as_str) {
                            Some(reason) => format!("{}: {reason}", entry.message),
                            None => entry.message.clone(),
                        },
                    })
                    .collect(),
            ),
            Err(error) => Details::Failed(error),
        };
    }

    /// Whether the dialog closes by itself after a successful activation.
    pub fn close_on_success(&self) -> bool {
        self.close_on_success
    }

    /// Changes whether the dialog closes by itself. Checking it after the
    /// success does not close the dialog any more.
    pub fn set_close_on_success(&mut self, close: bool) {
        self.close_on_success = close;
    }

    /// Whether the dialog closes now, [`AUTO_CLOSE_DELAY_MS`] after `run`
    /// succeeded: only if the option is still set and no retry started.
    pub fn auto_close_due(&self, run: u64) -> bool {
        run == self.run && self.close_on_success && self.result().is_some_and(is_success)
    }

    /// The user pressed "Retry"; `run` identifies the new activation.
    /// Returns whether it starts.
    pub fn retry(&mut self, run: u64) -> bool {
        if self.is_running() {
            return false;
        }
        self.run = run;
        self.activation_id = None;
        self.steps.clear();
        self.phase = Phase::Starting;
        self.outcome = None;
        self.details = Details::None;
        self.details_open = false;
        true
    }
}

/// Whether an overall status counts as success.
fn is_success(status: StepStatus) -> bool {
    matches!(status, StepStatus::Succeeded | StepStatus::Skipped)
}

/// Text for the end of an activation, e.g. `"Line 1" activated`.
pub fn report_text(report: &ActivationReport) -> String {
    let name = &report.profile_name;
    match report.status {
        StepStatus::Succeeded | StepStatus::Skipped => tr!("activation.profile-activated", name),
        StepStatus::Warning => tr!("activation.activated-with-warnings-see-the", name),
        StepStatus::Failed => {
            let reason = report
                .steps
                .iter()
                .find(|step| step.status == StepStatus::Failed)
                .and_then(|step| step.message.as_deref());
            match reason {
                Some(reason) => tr!("activation.activation-of-failed", name, reason),
                None => tr!("activation.activation-of-failed-without-reason", name),
            }
        }
        StepStatus::Canceled => tr!("activation.activation-of-canceled", name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_protocol::message::{StepInfo, StepReport};
    use serde_json::Map;

    fn info(index: u32, title: &str, context: StepContext) -> StepInfo {
        StepInfo {
            index,
            title: title.to_owned(),
            subprofile: "LAN".to_owned(),
            context,
            delay_seconds: 0,
        }
    }

    fn planned(id: &str) -> Event {
        Event::ActivationPlanned {
            activation_id: id.to_owned(),
            profile_id: "p".to_owned(),
            profile_name: "Line 1".to_owned(),
            steps: vec![
                info(0, "IPv4 LAN", StepContext::Service),
                info(1, "Drive", StepContext::User),
            ],
        }
    }

    fn step(index: u32, status: StepStatus, message: Option<&str>) -> StepReport {
        StepReport {
            index,
            status,
            message: message.map(str::to_owned),
            duration_ms: 1200,
        }
    }

    fn completed(id: &str, index: u32, status: StepStatus) -> Event {
        Event::StepCompleted {
            activation_id: id.to_owned(),
            step: step(index, status, None),
        }
    }

    fn report(id: &str, status: StepStatus, steps: Vec<StepReport>) -> ActivationReport {
        ActivationReport {
            activation_id: id.to_owned(),
            profile_id: "p".to_owned(),
            profile_name: "Line 1".to_owned(),
            status,
            steps,
        }
    }

    fn dialog(close_on_success: bool) -> ActivationDialog {
        ActivationDialog::new(ItemId::random(), "Line 1", 1, close_on_success, 0)
    }

    #[test]
    fn steps_follow_the_events() {
        let mut dialog = dialog(false);
        assert_eq!(dialog.status_text(), "Starting the activation…");
        assert!(dialog.can_cancel());
        dialog.handle(&planned("a"));
        assert_eq!(dialog.steps().len(), 2);
        assert_eq!(dialog.steps()[0].state, StepState::Pending);
        assert_eq!(dialog.steps()[1].detail(), "LAN, runs in this program");
        assert_eq!(dialog.status_text(), "0 of 2 steps done");
        assert_eq!(dialog.progress(), Some(0.0));

        dialog.handle(&Event::StepStarted {
            activation_id: "a".to_owned(),
            index: 0,
        });
        assert_eq!(dialog.steps()[0].state_text(), "Running");
        assert_eq!(dialog.status_text(), "Step 1 of 2: IPv4 LAN");
        dialog.handle(&completed("a", 0, StepStatus::Skipped));
        assert_eq!(dialog.steps()[0].state_text(), "Unchanged, 1.2 s");
        dialog.handle(&Event::Waiting {
            activation_id: "a".to_owned(),
            index: 1,
            seconds: 5,
        });
        assert_eq!(dialog.steps()[1].state_text(), "Waiting 5 s");
        assert_eq!(dialog.status_text(), "Waiting 5 s before step 2");
        assert_eq!(dialog.progress(), Some(0.5));
    }

    #[test]
    fn events_of_another_activation_are_dropped() {
        let mut dialog = dialog(false);
        dialog.handle(&planned("a"));
        dialog.handle(&planned("b"));
        dialog.handle(&completed("b", 0, StepStatus::Failed));
        assert_eq!(dialog.steps()[0].state, StepState::Pending);
        dialog.handle(&completed("a", 7, StepStatus::Failed));
        assert!(
            dialog
                .steps()
                .iter()
                .all(|row| row.state == StepState::Pending)
        );
    }

    #[test]
    fn the_report_decides_and_failures_load_the_log() {
        let mut dialog = dialog(true);
        dialog.handle(&planned("a"));
        dialog.handle(&completed("a", 0, StepStatus::Succeeded));
        let finished = dialog.finish(Ok(report(
            "a",
            StepStatus::Failed,
            vec![
                step(0, StepStatus::Warning, Some("slow")),
                step(1, StepStatus::Failed, Some("access denied")),
            ],
        )));
        assert_eq!(finished.load_details.as_deref(), Some("a"));
        assert_eq!(finished.auto_close, None);
        assert!(!dialog.is_running());
        assert!(!dialog.can_cancel());
        assert_eq!(dialog.result(), Some(StepStatus::Failed));
        assert_eq!(
            dialog.steps()[0].state,
            StepState::Done(StepStatus::Warning)
        );
        assert_eq!(
            dialog.status_text(),
            "Activation failed. First: step 2, Drive: access denied"
        );
        assert_eq!(dialog.details(), &Details::Loading);
        // A late event changes nothing.
        dialog.handle(&completed("a", 1, StepStatus::Succeeded));
        assert_eq!(dialog.steps()[1].state, StepState::Done(StepStatus::Failed));

        let mut fields = Map::new();
        fields.insert("reason".to_owned(), "access denied".into());
        let entry = LogEntry {
            time: "2026-12-06T10:00:00.000Z".to_owned(),
            level: LogLevel::Error,
            category: "activation".to_owned(),
            message: "Step 2 failed".to_owned(),
            activation_id: Some("a".to_owned()),
            fields,
        };
        dialog.details_loaded("b", Ok(vec![entry.clone()]));
        assert_eq!(dialog.details(), &Details::Loading);
        dialog.details_loaded("a", Ok(vec![entry]));
        assert_eq!(
            dialog.details().copy_text().as_deref(),
            Some("2026-12-06 10:00:00 error Step 2 failed: access denied")
        );
    }

    #[test]
    fn success_closes_later_unless_unchecked_or_retried() {
        let mut dialog = dialog(true);
        dialog.handle(&planned("a"));
        let finished = dialog.finish(Ok(report(
            "a",
            StepStatus::Succeeded,
            vec![
                step(0, StepStatus::Succeeded, None),
                step(1, StepStatus::Skipped, None),
            ],
        )));
        assert_eq!(finished.load_details, None);
        assert_eq!(dialog.details(), &Details::None);
        let run = finished.auto_close.expect("auto close");
        assert_eq!(dialog.status_text(), "Activated.");
        assert!(dialog.auto_close_due(run));
        dialog.set_close_on_success(false);
        assert!(!dialog.auto_close_due(run));
        dialog.set_close_on_success(true);

        assert!(dialog.retry(2));
        assert!(!dialog.retry(3));
        assert!(dialog.steps().is_empty());
        assert!(dialog.is_running());
        assert!(!dialog.auto_close_due(run));
        // Events of the first run that arrive late are dropped once the new
        // plan is there.
        dialog.handle(&planned("b"));
        dialog.handle(&completed("a", 0, StepStatus::Failed));
        assert_eq!(dialog.steps()[0].state, StepState::Pending);
    }

    #[test]
    fn cancel_is_sent_once_and_open_steps_get_no_result() {
        let mut dialog = dialog(false);
        dialog.handle(&planned("a"));
        assert!(dialog.request_cancel());
        assert!(!dialog.request_cancel());
        assert_eq!(dialog.status_text(), "Canceling after the current step…");
        let finished = dialog.finish(Ok(report(
            "a",
            StepStatus::Canceled,
            vec![step(0, StepStatus::Succeeded, None)],
        )));
        assert_eq!(finished.load_details.as_deref(), Some("a"));
        assert_eq!(dialog.steps()[1].state, StepState::NoResult);
        assert_eq!(dialog.status_text(), "Activation canceled.");
    }

    #[test]
    fn a_failed_call_shows_the_error() {
        let mut dialog = dialog(true);
        let finished = dialog.finish(Err("the service is busy".to_owned()));
        assert_eq!(finished, Finished::default());
        assert_eq!(dialog.result(), Some(StepStatus::Failed));
        assert_eq!(dialog.error(), Some("the service is busy"));
        assert!(dialog.status_text().contains("the service is busy"));

        // After the plan the log of the activation is read.
        let mut dialog = self::dialog(false);
        dialog.handle(&planned("a"));
        dialog.handle(&Event::StepStarted {
            activation_id: "a".to_owned(),
            index: 0,
        });
        let finished = dialog.finish(Err("connection closed".to_owned()));
        assert_eq!(finished.load_details.as_deref(), Some("a"));
        assert_eq!(dialog.steps()[0].state, StepState::NoResult);
    }

    #[test]
    fn a_report_without_plan_still_shows_the_steps() {
        let mut dialog = dialog(false);
        dialog.finish(Ok(report(
            "a",
            StepStatus::Warning,
            vec![step(0, StepStatus::Warning, Some("no user process"))],
        )));
        assert_eq!(dialog.steps()[0].title, "Step 1");
        assert_eq!(
            dialog.status_text(),
            "Activated with warnings. First: step 1, Step 1: no user process"
        );
    }

    #[test]
    fn durations_are_readable() {
        assert_eq!(duration_text(0), "0 ms");
        assert_eq!(duration_text(999), "999 ms");
        assert_eq!(duration_text(1000), "1.0 s");
        assert_eq!(duration_text(12_345), "12.3 s");
    }

    #[test]
    fn report_text_names_the_first_failure() {
        let mut report = report(
            "a",
            StepStatus::Succeeded,
            vec![step(0, StepStatus::Failed, Some("access denied"))],
        );
        assert_eq!(report_text(&report), "\"Line 1\" activated");
        report.status = StepStatus::Failed;
        assert_eq!(
            report_text(&report),
            "Activation of \"Line 1\" failed: access denied"
        );
        report.status = StepStatus::Warning;
        assert!(report_text(&report).contains("warnings"));
    }
}
