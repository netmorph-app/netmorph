// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Activation engine: turns a profile into an ordered list of steps and runs
//! them.
//!
//! - [`plan`] makes one [`Step`] of every setting the profile applies and
//!   orders the steps on a time line around the network changes.
//! - [`run`] waits the delays, runs every step through a [`StepExecutor`] and
//!   reports progress to an [`ActivationObserver`]. A failed step does not end
//!   the activation. A [`Cancellation`] stops it between steps and during
//!   waits; the running step always completes.
//! - A [`SettingHandler`] applies the settings of the kinds that run in one
//!   process. New setting kinds come in through it.
//!
//! Design: docs/architecture.md#activation-sequence.

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use netmorph_i18n::tr;
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;

use crate::adapter::AdapterReference;
use crate::profile::Profile;
use crate::setting::{Context, Phase, SettingKind, Stage};

/// ID of one activation, at all its log entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActivationId(Uuid);

impl ActivationId {
    /// A new random ID.
    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }
}

impl fmt::Display for ActivationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

/// How a step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepStatus {
    /// Applied.
    Succeeded,
    /// Nothing to do, the state was already as wanted.
    Skipped,
    /// Applied with a remark, or not possible in this situation.
    Warning,
    /// Not applied.
    Failed,
    /// Not run because the activation was canceled. Only the engine sets it.
    Canceled,
}

impl StepStatus {
    /// Severity for the overall status; skipped counts as success.
    fn severity(self) -> u8 {
        match self {
            Self::Succeeded | Self::Skipped => 0,
            Self::Warning => 1,
            Self::Failed => 2,
            Self::Canceled => 3,
        }
    }

    /// Overall status of an activation: the most severe status of its steps
    /// in the order canceled, failed, warning, succeeded. Without steps the
    /// activation succeeded.
    pub fn overall(statuses: impl IntoIterator<Item = Self>) -> Self {
        statuses
            .into_iter()
            .map(|status| match status {
                Self::Skipped => Self::Succeeded,
                other => other,
            })
            .max_by_key(|status| status.severity())
            .unwrap_or(Self::Succeeded)
    }

    /// Word for the user. [`fmt::Display`] gives the name in log fields,
    /// which is the same in every language.
    pub fn label(self) -> &'static str {
        match self {
            Self::Succeeded => tr!("activation.status-succeeded"),
            Self::Skipped => tr!("activation.status-skipped"),
            Self::Warning => tr!("activation.status-warning"),
            Self::Failed => tr!("activation.status-failed"),
            Self::Canceled => tr!("activation.status-canceled"),
        }
    }
}

impl fmt::Display for StepStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Succeeded => "succeeded",
            Self::Skipped => "skipped",
            Self::Warning => "warning",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        })
    }
}

/// Result of applying one setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepOutcome {
    /// How the step ended.
    pub status: StepStatus,
    /// Text for the user, for example why the step failed.
    pub message: Option<String>,
}

impl StepOutcome {
    /// The setting was applied.
    pub fn succeeded() -> Self {
        Self {
            status: StepStatus::Succeeded,
            message: None,
        }
    }

    /// Nothing to do, the state was already as wanted.
    pub fn skipped() -> Self {
        Self {
            status: StepStatus::Skipped,
            message: None,
        }
    }

    /// Applied with a remark, or not possible in this situation.
    pub fn warning(message: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Warning,
            message: Some(message.into()),
        }
    }

    /// Not applied.
    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Failed,
            message: Some(message.into()),
        }
    }

    fn canceled() -> Self {
        Self {
            status: StepStatus::Canceled,
            message: None,
        }
    }
}

/// Applies the settings of the kinds that run in one process.
///
/// The service has one for the kinds of [`Context::Service`], the app and the
/// command line one for [`Context::User`]. Every new setting kind gets an arm
/// in the handler of its context.
pub trait SettingHandler: Sync {
    /// Applies one setting.
    ///
    /// `adapter` is the adapter of the subprofile, for settings that
    /// [use one](SettingKind::uses_adapter), also in the user process.
    /// [`apply_to_adapter`](crate::adapter::apply_to_adapter) finds it. The
    /// handler compares the wanted with the actual state itself and reports
    /// [`StepStatus::Skipped`] if there is nothing to do. Expected problems
    /// are a warning or a failure, never a panic. A step is not interrupted
    /// on cancel, so the handler limits long waits itself.
    fn apply(
        &self,
        setting: &SettingKind,
        adapter: Option<&AdapterReference>,
    ) -> impl Future<Output = StepOutcome> + Send;
}

/// One step of an activation.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Position in the order of execution, from 0.
    pub index: usize,
    /// Name of the subprofile the setting belongs to.
    pub subprofile: String,
    /// The setting to apply, shared so that a step can hand it to a task of
    /// its own.
    pub kind: Arc<SettingKind>,
    /// Adapter of the subprofile, if it has one.
    pub adapter: Option<AdapterReference>,
    /// Process that applies it.
    pub context: Context,
    /// Delay relative to the network changes in seconds.
    pub delay_seconds: i32,
    /// Title for progress and log.
    pub title: String,
}

/// The steps for a profile in the order they run.
///
/// Every setting the profile applies becomes a step. Steps are ordered by
/// their delay. Among steps with the same delay the
/// [phase](SettingKind::phase) of a setting comes first: the script before
/// the changes and ending programs run before, starting programs and the
/// script after the changes after the settings of all subprofiles. Within a
/// phase the steps keep the order of the profile, except that within a
/// subprofile the [stage](SettingKind::stage) decides: enabling the adapter
/// runs before, disabling and restarting it after the other settings.
pub fn plan(profile: &Profile) -> Vec<Step> {
    let mut steps: Vec<(Phase, usize, Stage, Step)> = profile
        .settings_to_apply()
        .map(|selected| {
            let subprofile = profile
                .subprofiles
                .iter()
                .position(|candidate| candidate.id == selected.subprofile.id)
                .unwrap_or_default();
            let step = Step {
                index: 0,
                subprofile: selected.subprofile.name.clone(),
                kind: Arc::new(selected.setting.kind.clone()),
                adapter: selected.subprofile.adapter.clone(),
                context: selected.setting.kind.context(),
                delay_seconds: selected.setting.delay_seconds,
                title: selected.setting.kind.describe(),
            };
            let kind = &selected.setting.kind;
            (kind.phase(), subprofile, kind.stage(), step)
        })
        .collect();
    steps.sort_by_key(|(phase, subprofile, stage, step)| {
        (step.delay_seconds, *phase, *subprofile, *stage)
    });
    steps
        .into_iter()
        .enumerate()
        .map(|(index, (_, _, _, step))| Step { index, ..step })
        .collect()
}

/// Runs a step in the process of its context.
pub trait StepExecutor: Sync {
    /// Runs the step and reports how it ended.
    fn execute(&self, step: &Step) -> impl Future<Output = StepOutcome> + Send;
}

/// Learns about the progress of an activation.
pub trait ActivationObserver: Send {
    /// The engine waits before the next step.
    fn waiting(&mut self, next: &Step, duration: Duration) {
        let _ = (next, duration);
    }

    /// A step starts.
    fn step_started(&mut self, step: &Step) {
        let _ = step;
    }

    /// A step ended, canceled steps included.
    fn step_completed(&mut self, step: &Step, result: &StepResult) {
        let _ = (step, result);
    }
}

impl ActivationObserver for () {}

/// How one step ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    /// Index of the step.
    pub index: usize,
    /// Status and message.
    pub outcome: StepOutcome,
    /// How long the step ran, without the wait before it.
    pub duration: Duration,
}

/// Result of an activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Overall status, see [`StepStatus::overall`].
    pub status: StepStatus,
    /// One result per step, in the order of the steps.
    pub results: Vec<StepResult>,
}

/// Signal to cancel an activation, given to [`run`].
#[derive(Debug, Clone)]
pub struct Cancellation(Option<watch::Receiver<bool>>);

/// Cancels the activation that holds the matching [`Cancellation`].
#[derive(Debug)]
pub struct CancelHandle(watch::Sender<bool>);

impl Cancellation {
    /// A cancellation and the handle that triggers it.
    pub fn new() -> (CancelHandle, Self) {
        let (sender, receiver) = watch::channel(false);
        (CancelHandle(sender), Self(Some(receiver)))
    }

    /// A cancellation that never triggers.
    pub fn never() -> Self {
        Self(None)
    }

    /// Triggers once the watched value turns true.
    pub fn from_watch(receiver: watch::Receiver<bool>) -> Self {
        Self(Some(receiver))
    }

    /// Whether the activation is canceled.
    pub fn is_canceled(&self) -> bool {
        self.0.as_ref().is_some_and(|receiver| *receiver.borrow())
    }

    /// Completes once the activation is canceled; never if the handle goes
    /// away without canceling.
    pub async fn canceled(&mut self) {
        if let Some(receiver) = &mut self.0
            && receiver.wait_for(|canceled| *canceled).await.is_ok()
        {
            return;
        }
        std::future::pending().await
    }
}

impl CancelHandle {
    /// Cancels the activation.
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }
}

/// Runs the steps in order.
///
/// Between two steps the engine waits the difference of their delays, from
/// the end of one to the start of the next. The first step waits only if its
/// delay is positive. After a cancel the running step completes and all
/// further steps end as [`StepStatus::Canceled`]. A handler that reports
/// `Canceled` itself counts as failed.
pub async fn run<E, O>(
    steps: &[Step],
    executor: &E,
    observer: &mut O,
    cancel: &mut Cancellation,
) -> Report
where
    E: StepExecutor,
    O: ActivationObserver,
{
    let mut results = Vec::with_capacity(steps.len());
    let mut previous = steps.first().map_or(0, |step| step.delay_seconds.min(0));
    let mut canceled = false;
    for step in steps {
        canceled = canceled || cancel.is_canceled();
        let wait = step.delay_seconds.saturating_sub(previous);
        if !canceled && wait > 0 {
            let duration = Duration::from_secs(u64::from(wait.unsigned_abs()));
            observer.waiting(step, duration);
            tokio::select! {
                () = tokio::time::sleep(duration) => {}
                () = cancel.canceled() => canceled = true,
            }
        }
        if canceled {
            let result = StepResult {
                index: step.index,
                outcome: StepOutcome::canceled(),
                duration: Duration::ZERO,
            };
            observer.step_completed(step, &result);
            results.push(result);
            continue;
        }
        previous = step.delay_seconds;
        observer.step_started(step);
        let start = Instant::now();
        let mut outcome = executor.execute(step).await;
        if outcome.status == StepStatus::Canceled {
            outcome = StepOutcome::failed(
                outcome
                    .message
                    .unwrap_or_else(|| tr!("activation.the-step-reported-itself-as").to_owned()),
            );
        }
        let result = StepResult {
            index: step.index,
            outcome,
            duration: start.elapsed(),
        };
        observer.step_completed(step, &result);
        results.push(result);
    }
    Report {
        status: StepStatus::overall(results.iter().map(|result| result.outcome.status)),
        results,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::profile::Subprofile;
    use crate::setting::{Setting, TestSetting};

    fn setting(value: u32, delay_seconds: i32) -> Setting {
        Setting {
            delay_seconds,
            ..Setting::new(SettingKind::Test(TestSetting::new(value)))
        }
    }

    fn value(kind: &SettingKind) -> u32 {
        match kind {
            SettingKind::Test(test) | SettingKind::TestUser(test) => test.value,
            _ => unreachable!("the tests use test kinds only"),
        }
    }

    fn profile(settings: Vec<Setting>) -> Profile {
        let mut profile = Profile::new("Machine 1");
        let mut lan = Subprofile::new("LAN");
        lan.settings = settings;
        profile.subprofiles.push(lan);
        profile
    }

    /// Runs every step at once with the outcome given for its value and
    /// records when it started, in seconds after the start of the test.
    struct Recorder {
        start: Instant,
        outcomes: fn(u32) -> StepOutcome,
        runs: Mutex<Vec<(u32, u64)>>,
        cancel_at: Option<(u32, CancelHandle)>,
        step_time: Duration,
    }

    impl Recorder {
        fn new(outcomes: fn(u32) -> StepOutcome) -> Self {
            Self {
                start: Instant::now(),
                outcomes,
                runs: Mutex::new(Vec::new()),
                cancel_at: None,
                step_time: Duration::ZERO,
            }
        }

        fn runs(&self) -> Vec<(u32, u64)> {
            self.runs.lock().unwrap().clone()
        }
    }

    impl StepExecutor for Recorder {
        async fn execute(&self, step: &Step) -> StepOutcome {
            let value = value(&step.kind);
            self.runs
                .lock()
                .unwrap()
                .push((value, self.start.elapsed().as_secs()));
            if let Some((at, handle)) = &self.cancel_at
                && *at == value
            {
                handle.cancel();
            }
            tokio::time::sleep(self.step_time).await;
            (self.outcomes)(value)
        }
    }

    #[derive(Default)]
    struct Events(Vec<String>);

    impl ActivationObserver for Events {
        fn waiting(&mut self, next: &Step, duration: Duration) {
            self.0
                .push(format!("wait {} before {}", duration.as_secs(), next.index));
        }

        fn step_started(&mut self, step: &Step) {
            self.0.push(format!("start {}", step.index));
        }

        fn step_completed(&mut self, step: &Step, result: &StepResult) {
            self.0
                .push(format!("end {} {}", step.index, result.outcome.status));
        }
    }

    fn ok(_: u32) -> StepOutcome {
        StepOutcome::succeeded()
    }

    fn statuses(report: &Report) -> Vec<StepStatus> {
        report.results.iter().map(|r| r.outcome.status).collect()
    }

    #[test]
    fn plan_orders_by_delay_and_keeps_profile_order() {
        let mut skipped = setting(9, 0);
        skipped.apply = false;
        let mut user = setting(4, 0);
        user.kind = SettingKind::TestUser(TestSetting::new(4));
        let steps = plan(&profile(vec![
            setting(1, 5),
            setting(2, 0),
            skipped,
            setting(3, -10),
            user,
            setting(5, 5),
        ]));
        let order: Vec<(usize, u32, i32)> = steps
            .iter()
            .map(|step| (step.index, value(&step.kind), step.delay_seconds))
            .collect();
        assert_eq!(
            order,
            [(0, 3, -10), (1, 2, 0), (2, 4, 0), (3, 1, 5), (4, 5, 5)]
        );
        assert_eq!(steps[2].context, Context::User);
        assert_eq!(steps[2].title, "test-user 4");
        assert_eq!(steps[0].subprofile, "LAN");
    }

    #[test]
    fn plan_enables_the_adapter_first_and_restarts_it_last_per_subprofile() {
        use crate::adapter_state::{AdapterAction, AdapterStateSetting};
        let state =
            |action| Setting::new(SettingKind::AdapterState(AdapterStateSetting::new(action)));
        let mut profile = profile(vec![
            state(AdapterAction::Restart),
            setting(1, 0),
            state(AdapterAction::Enable),
            Setting {
                delay_seconds: -5,
                ..state(AdapterAction::Disable)
            },
        ]);
        let mut wlan = Subprofile::new("WLAN");
        wlan.settings = vec![state(AdapterAction::Disable), setting(2, 0)];
        profile.subprofiles.push(wlan);
        let order: Vec<(usize, String, String)> = plan(&profile)
            .into_iter()
            .map(|step| (step.index, step.subprofile, step.title))
            .collect();
        let step =
            |index, subprofile: &str, title: &str| (index, subprofile.to_owned(), title.to_owned());
        assert_eq!(
            order,
            [
                step(0, "LAN", "Disable adapter"),
                step(1, "LAN", "Enable adapter"),
                step(2, "LAN", "test 1"),
                step(3, "LAN", "Restart adapter"),
                step(4, "WLAN", "test 2"),
                step(5, "WLAN", "Disable adapter"),
            ]
        );
    }

    #[test]
    fn plan_puts_scripts_and_programs_around_the_settings_of_all_subprofiles() {
        use crate::programs::{
            ProgramStart, ProgramStop, StartProgramsSetting, StopProgramsSetting,
        };
        use crate::script::{ScriptLanguage, ScriptSetting};
        let script = || ScriptSetting::new(ScriptLanguage::Batch, "exit 0");
        let mut profile = profile(vec![
            Setting::new(SettingKind::ScriptAfter(script())),
            Setting::new(SettingKind::StartPrograms(StartProgramsSetting {
                programs: vec![ProgramStart::new("a.exe")],
            })),
            setting(1, 0),
            Setting {
                delay_seconds: 5,
                ..setting(3, 0)
            },
        ]);
        let mut wlan = Subprofile::new("WLAN");
        wlan.settings = vec![
            setting(2, 0),
            Setting::new(SettingKind::StopPrograms(StopProgramsSetting {
                programs: vec![ProgramStop::new("b.exe")],
            })),
            Setting::new(SettingKind::ScriptBefore(script())),
            Setting {
                delay_seconds: 5,
                ..Setting::new(SettingKind::ScriptBefore(script()))
            },
        ];
        profile.subprofiles.push(wlan);
        let steps = plan(&profile);
        let order: Vec<(&str, &str, i32)> = steps
            .iter()
            .map(|step| {
                (
                    step.subprofile.as_str(),
                    step.title.as_str(),
                    step.delay_seconds,
                )
            })
            .collect();
        assert_eq!(
            order,
            [
                ("WLAN", "Script before the changes (Batch)", 0),
                ("WLAN", "Stop b.exe", 0),
                ("LAN", "test 1", 0),
                ("WLAN", "test 2", 0),
                ("LAN", "Start a.exe", 0),
                ("LAN", "Script after the changes (Batch)", 0),
                // The delay counts before the phase.
                ("WLAN", "Script before the changes (Batch)", 5),
                ("LAN", "test 3", 5),
            ]
        );
        assert!(steps[..2].iter().all(|step| step.context == Context::User));
        assert!(steps.iter().all(|step| step.adapter.is_none()));
    }

    #[tokio::test(start_paused = true)]
    async fn steps_run_on_the_time_line_around_the_network_changes() {
        // Program A 10 s before, the IP with the changes, program B 5 s after.
        let steps = plan(&profile(vec![
            setting(2, 0),
            setting(1, -10),
            setting(3, 5),
        ]));
        let recorder = Recorder::new(ok);
        let mut events = Events::default();
        let report = run(&steps, &recorder, &mut events, &mut Cancellation::never()).await;
        assert_eq!(recorder.runs(), [(1, 0), (2, 10), (3, 15)]);
        assert_eq!(report.status, StepStatus::Succeeded);
        assert_eq!(
            events.0,
            [
                "start 0",
                "end 0 succeeded",
                "wait 10 before 1",
                "start 1",
                "end 1 succeeded",
                "wait 5 before 2",
                "start 2",
                "end 2 succeeded",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn waits_count_from_the_end_of_the_previous_step() {
        let steps = plan(&profile(vec![setting(1, 0), setting(2, 3)]));
        let mut recorder = Recorder::new(ok);
        recorder.step_time = Duration::from_secs(2);
        run(&steps, &recorder, &mut (), &mut Cancellation::never()).await;
        assert_eq!(recorder.runs(), [(1, 0), (2, 5)]);
    }

    #[tokio::test(start_paused = true)]
    async fn only_positive_delays_wait_before_the_first_step() {
        let steps = plan(&profile(vec![setting(1, 4), setting(2, 6)]));
        let recorder = Recorder::new(ok);
        run(&steps, &recorder, &mut (), &mut Cancellation::never()).await;
        assert_eq!(recorder.runs(), [(1, 4), (2, 6)]);
    }

    #[tokio::test(start_paused = true)]
    async fn negative_delays_alone_start_at_once() {
        let steps = plan(&profile(vec![setting(1, -8), setting(2, -3)]));
        let recorder = Recorder::new(ok);
        run(&steps, &recorder, &mut (), &mut Cancellation::never()).await;
        assert_eq!(recorder.runs(), [(1, 0), (2, 5)]);
    }

    #[tokio::test]
    async fn failed_step_does_not_end_the_activation() {
        let steps = plan(&profile(vec![setting(1, 0), setting(2, 0), setting(3, 0)]));
        let recorder = Recorder::new(|value| match value {
            1 => StepOutcome::skipped(),
            2 => StepOutcome::failed("no adapter"),
            _ => StepOutcome::warning("slow"),
        });
        let report = run(&steps, &recorder, &mut (), &mut Cancellation::never()).await;
        assert_eq!(
            statuses(&report),
            [StepStatus::Skipped, StepStatus::Failed, StepStatus::Warning]
        );
        assert_eq!(report.status, StepStatus::Failed);
        assert_eq!(
            report.results[1].outcome.message.as_deref(),
            Some("no adapter")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn cancel_during_a_wait_cancels_the_rest() {
        let steps = plan(&profile(vec![
            setting(1, 0),
            setting(2, 30),
            setting(3, 40),
        ]));
        let recorder = Recorder::new(ok);
        let (handle, mut cancel) = Cancellation::new();
        let canceler = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            handle.cancel();
        });
        let mut events = Events::default();
        let report = run(&steps, &recorder, &mut events, &mut cancel).await;
        canceler.await.unwrap();
        assert_eq!(recorder.runs(), [(1, 0)]);
        assert_eq!(
            statuses(&report),
            [
                StepStatus::Succeeded,
                StepStatus::Canceled,
                StepStatus::Canceled
            ]
        );
        assert_eq!(report.status, StepStatus::Canceled);
        assert_eq!(
            events.0,
            [
                "start 0",
                "end 0 succeeded",
                "wait 30 before 1",
                "end 1 canceled",
                "end 2 canceled",
            ]
        );
    }

    #[tokio::test]
    async fn running_step_completes_after_cancel() {
        let steps = plan(&profile(vec![setting(1, 0), setting(2, 0), setting(3, 0)]));
        let (handle, mut cancel) = Cancellation::new();
        let mut recorder = Recorder::new(ok);
        recorder.cancel_at = Some((2, handle));
        let report = run(&steps, &recorder, &mut (), &mut cancel).await;
        assert_eq!(
            statuses(&report),
            [
                StepStatus::Succeeded,
                StepStatus::Succeeded,
                StepStatus::Canceled
            ]
        );
    }

    #[tokio::test]
    async fn canceled_before_the_start_runs_nothing() {
        let steps = plan(&profile(vec![setting(1, 0)]));
        let (handle, mut cancel) = Cancellation::new();
        handle.cancel();
        let recorder = Recorder::new(ok);
        let report = run(&steps, &recorder, &mut (), &mut cancel).await;
        assert!(recorder.runs().is_empty());
        assert_eq!(report.status, StepStatus::Canceled);
    }

    #[tokio::test]
    async fn handler_cannot_report_canceled() {
        let steps = plan(&profile(vec![setting(1, 0)]));
        let recorder = Recorder::new(|_| StepOutcome {
            status: StepStatus::Canceled,
            message: None,
        });
        let report = run(&steps, &recorder, &mut (), &mut Cancellation::never()).await;
        assert_eq!(statuses(&report), [StepStatus::Failed]);
    }

    #[tokio::test]
    async fn profile_without_steps_succeeds() {
        let report = run(&[], &Recorder::new(ok), &mut (), &mut Cancellation::never()).await;
        assert_eq!(report.status, StepStatus::Succeeded);
        assert!(report.results.is_empty());
    }

    #[test]
    fn overall_status_is_the_most_severe() {
        use StepStatus::*;
        assert_eq!(StepStatus::overall([Skipped, Skipped]), Succeeded);
        assert_eq!(StepStatus::overall([Succeeded, Warning, Skipped]), Warning);
        assert_eq!(StepStatus::overall([Failed, Warning]), Failed);
        assert_eq!(StepStatus::overall([Failed, Canceled, Warning]), Canceled);
    }

    #[test]
    fn dropped_handle_never_cancels() {
        let (handle, cancel) = Cancellation::new();
        drop(handle);
        assert!(!cancel.is_canceled());
        assert!(!Cancellation::never().is_canceled());
    }
}
