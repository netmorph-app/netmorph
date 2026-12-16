// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Activation from the command line of the app: one profile after the
//! other, with the activation dialog, a notification at the end or nothing.

use netmorph_core::activation::StepStatus as CoreStatus;
use netmorph_core::command_line::{ExitStatus, SelectedProfile};
use netmorph_i18n::tr;
use netmorph_protocol::message::{ActivationReport, Event, LogEntry, StepStatus};

use crate::activation::{ActivationDialog, report_text};
use crate::main_window::{Effect, Notice};

/// Tag of the notification at the end; a later one replaces it.
pub const NOTICE_TAG: &str = "netmorph-command-line";

/// How one profile of the command line ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileResult {
    /// Name of the profile.
    pub name: String,
    /// The report of the service, or why the activation did not run to its
    /// end.
    pub result: Result<ActivationReport, String>,
}

impl ProfileResult {
    /// Overall status; an activation without report counts as failed.
    pub fn status(&self) -> StepStatus {
        match &self.result {
            Ok(report) => report.status,
            Err(_) => StepStatus::Failed,
        }
    }

    /// One sentence about the result, e.g. `"Line 1" activated.`
    pub fn sentence(&self) -> String {
        match &self.result {
            Ok(report) => format!("{}.", report_text(report)),
            Err(error) => tr!(
                "command-line.could-not-be-activated",
                name = self.name,
                error
            ),
        }
    }
}

/// Whether the next profile runs after this one: not after a cancel.
pub fn continues_after(result: &ProfileResult) -> bool {
    result.status() != StepStatus::Canceled
}

/// The exit status of the profiles that ran.
pub fn exit_status(results: &[ProfileResult]) -> ExitStatus {
    ExitStatus::of_activations(results.iter().map(|result| core_status(result.status())))
}

fn core_status(status: StepStatus) -> CoreStatus {
    match status {
        StepStatus::Succeeded => CoreStatus::Succeeded,
        StepStatus::Skipped => CoreStatus::Skipped,
        StepStatus::Warning => CoreStatus::Warning,
        StepStatus::Failed => CoreStatus::Failed,
        StepStatus::Canceled => CoreStatus::Canceled,
    }
}

/// The notification at the end: the overall result as headline, below one
/// sentence per profile. `total` is the number of profiles asked for; those
/// that did not run after a cancel are counted at the end.
pub fn result_notice(results: &[ProfileResult], total: usize) -> Notice {
    let title = match exit_status(results) {
        ExitStatus::Success => tr!("command-line.activation-succeeded"),
        ExitStatus::Warning => tr!("command-line.activation-with-warnings"),
        ExitStatus::Canceled => tr!("command-line.activation-canceled"),
        _ => tr!("command-line.activation-failed"),
    };
    let mut lines: Vec<String> = results.iter().map(ProfileResult::sentence).collect();
    match total.saturating_sub(results.len()) {
        0 => {}
        1 => lines.push(tr!("command-line.1-more-profile-was-not").to_owned()),
        more => lines.push(tr!("command-line.more-profiles-were-not-activated", more)),
    }
    Notice {
        tag: NOTICE_TAG.to_owned(),
        title: title.to_owned(),
        body: lines.join("\n"),
    }
}

/// The notification when nothing was activated, e.g. because a profile is
/// unknown or the service is not available.
pub fn failure_notice(message: &str) -> Notice {
    Notice {
        tag: NOTICE_TAG.to_owned(),
        title: tr!("command-line.nothing-activated").to_owned(),
        body: message.to_owned(),
    }
}

/// The activation of several profiles from the command line with the
/// activation dialog: one dialog per profile, the next opens when the
/// previous one is closed, by the user or after success by itself. "Retry"
/// works as in the main window; the last run of a profile counts.
///
/// The window carries out the [`Effect`]s: `Activate`, `CancelActivation`,
/// `LoadActivationLog`, `CloseActivationLater`, `SaveCloseOnSuccess` and at
/// the end `Quit`.
#[derive(Debug, Clone)]
pub struct ActivationSequence {
    profiles: Vec<SelectedProfile>,
    next: usize,
    dialog: Option<ActivationDialog>,
    results: Vec<ProfileResult>,
    runs: u64,
    close_on_success: bool,
    utc_offset_minutes: i32,
    effects: Vec<Effect>,
    finished: bool,
}

impl ActivationSequence {
    /// Starts the activation of the first profile.
    pub fn new(
        profiles: Vec<SelectedProfile>,
        close_on_success: bool,
        utc_offset_minutes: i32,
    ) -> Self {
        let mut sequence = Self {
            profiles,
            next: 0,
            dialog: None,
            results: Vec::new(),
            runs: 0,
            close_on_success,
            utc_offset_minutes,
            effects: Vec::new(),
            finished: false,
        };
        sequence.start_next();
        sequence
    }

    fn start_next(&mut self) {
        let Some(profile) = self.profiles.get(self.next).cloned() else {
            self.finish();
            return;
        };
        self.next += 1;
        self.runs += 1;
        self.dialog = Some(ActivationDialog::new(
            profile.id,
            profile.name,
            self.runs,
            self.close_on_success,
            self.utc_offset_minutes,
        ));
        self.effects.push(Effect::Activate(profile.id));
    }

    fn finish(&mut self) {
        if !self.finished {
            self.finished = true;
            self.dialog = None;
            self.effects.push(Effect::Quit);
        }
    }

    /// The dialog of the current profile.
    pub fn dialog(&self) -> Option<&ActivationDialog> {
        self.dialog.as_ref()
    }

    /// Number of the current profile from 1, and the number of all.
    pub fn position(&self) -> (usize, usize) {
        (self.next, self.profiles.len())
    }

    /// Whether every profile ran or the sequence was canceled.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// The profiles that ran so far, each with its last run.
    pub fn results(&self) -> &[ProfileResult] {
        &self.results
    }

    /// Exit status of the program.
    pub fn exit_status(&self) -> ExitStatus {
        exit_status(&self.results)
    }

    /// The work for the window since the last call.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// An event of the running activation.
    pub fn activation_event(&mut self, event: &Event) {
        if let Some(dialog) = &mut self.dialog {
            dialog.handle(event);
        }
    }

    /// The end of the running activation.
    pub fn activation_finished(&mut self, result: Result<ActivationReport, String>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let finished = dialog.finish(result);
        if let Some(id) = finished.load_details {
            self.effects.push(Effect::LoadActivationLog(id));
        }
        if let Some(run) = finished.auto_close {
            self.effects.push(Effect::CloseActivationLater(run));
        }
    }

    /// The answer to [`Effect::LoadActivationLog`].
    pub fn activation_log_loaded(
        &mut self,
        activation_id: &str,
        result: Result<Vec<LogEntry>, String>,
    ) {
        if let Some(dialog) = &mut self.dialog {
            dialog.details_loaded(activation_id, result);
        }
    }

    /// The user pressed "Cancel".
    pub fn cancel(&mut self) {
        if let Some(dialog) = &mut self.dialog
            && dialog.request_cancel()
        {
            self.effects.push(Effect::CancelActivation);
        }
    }

    /// The user pressed "Retry": the same profile runs again.
    pub fn retry(&mut self) {
        if let Some(dialog) = &mut self.dialog
            && dialog.retry(self.runs + 1)
        {
            self.runs += 1;
            self.effects.push(Effect::Activate(dialog.profile_id()));
        }
    }

    /// Unfolds or folds the log in the dialog.
    pub fn toggle_details(&mut self) {
        if let Some(dialog) = &mut self.dialog {
            dialog.toggle_details();
        }
    }

    /// Whether the dialog closes by itself after success.
    pub fn close_on_success(&self) -> bool {
        self.close_on_success
    }

    /// The user changed whether the dialog closes by itself; it applies to
    /// the following profiles as well and is saved.
    pub fn set_close_on_success(&mut self, close: bool) {
        if close == self.close_on_success {
            return;
        }
        self.close_on_success = close;
        if let Some(dialog) = &mut self.dialog {
            dialog.set_close_on_success(close);
        }
        self.effects.push(Effect::SaveCloseOnSuccess(close));
    }

    /// [`Effect::CloseActivationLater`] is due.
    pub fn auto_close(&mut self, run: u64) {
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.auto_close_due(run))
        {
            self.close();
        }
    }

    /// The user closed the dialog; possible once the activation ended. The
    /// next profile starts, after a cancel or the last profile the sequence
    /// ends.
    pub fn close(&mut self) {
        let Some(dialog) = self.dialog.take_if(|dialog| !dialog.is_running()) else {
            return;
        };
        let result = ProfileResult {
            name: dialog.profile().to_owned(),
            result: match (dialog.report(), dialog.error()) {
                (Some(report), _) => Ok(report.clone()),
                (None, error) => Err(error.unwrap_or_default().to_owned()),
            },
        };
        let go_on = continues_after(&result);
        self.results.push(result);
        if go_on {
            self.start_next();
        } else {
            self.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netmorph_core::profile::ItemId;

    fn profile(name: &str) -> SelectedProfile {
        SelectedProfile {
            id: ItemId::random(),
            name: name.to_owned(),
        }
    }

    fn report(name: &str, status: StepStatus) -> ActivationReport {
        ActivationReport {
            activation_id: format!("{name}-run"),
            profile_id: "p".to_owned(),
            profile_name: name.to_owned(),
            status,
            steps: Vec::new(),
        }
    }

    fn result(name: &str, status: StepStatus) -> ProfileResult {
        ProfileResult {
            name: name.to_owned(),
            result: Ok(report(name, status)),
        }
    }

    #[test]
    fn results_give_sentence_and_exit_status() {
        let failed = ProfileResult {
            name: "Lab".to_owned(),
            result: Err("another activation is running".to_owned()),
        };
        assert_eq!(failed.status(), StepStatus::Failed);
        assert_eq!(
            failed.sentence(),
            "\"Lab\" could not be activated: another activation is running"
        );
        assert_eq!(
            result("Office", StepStatus::Skipped).sentence(),
            "\"Office\" activated."
        );
        assert_eq!(
            exit_status(&[result("A", StepStatus::Warning), failed.clone()]),
            ExitStatus::Failed
        );
        assert!(continues_after(&failed));
        assert!(!continues_after(&result("A", StepStatus::Canceled)));
    }

    #[test]
    fn notice_has_one_sentence_per_profile_and_counts_the_rest() {
        let notice = result_notice(
            &[
                result("Office", StepStatus::Succeeded),
                result("Lab", StepStatus::Canceled),
            ],
            4,
        );
        assert_eq!(notice.tag, NOTICE_TAG);
        assert_eq!(notice.title, "Activation canceled");
        assert_eq!(
            notice.body,
            "\"Office\" activated.\nActivation of \"Lab\" canceled.\n2 more profiles were not activated."
        );
        let notice = result_notice(&[result("Office", StepStatus::Warning)], 1);
        assert_eq!(notice.title, "Activation with warnings");
        assert_eq!(
            failure_notice("no profile 'Lab'").title,
            "Nothing activated"
        );
    }

    #[test]
    fn profiles_run_one_after_the_other() {
        let (office, lab) = (profile("Office"), profile("Lab"));
        let mut sequence = ActivationSequence::new(vec![office.clone(), lab.clone()], false, 0);
        assert_eq!(sequence.take_effects(), [Effect::Activate(office.id)]);
        assert_eq!(sequence.position(), (1, 2));
        // Closing is not possible while the activation runs.
        sequence.close();
        assert_eq!(sequence.dialog().unwrap().profile(), "Office");

        sequence.activation_finished(Ok(report("Office", StepStatus::Failed)));
        assert_eq!(
            sequence.take_effects(),
            [Effect::LoadActivationLog("Office-run".to_owned())]
        );
        // A failed profile does not stop the sequence.
        sequence.close();
        assert_eq!(sequence.take_effects(), [Effect::Activate(lab.id)]);
        assert_eq!(sequence.dialog().unwrap().profile(), "Lab");
        assert_eq!(sequence.position(), (2, 2));

        sequence.activation_finished(Ok(report("Lab", StepStatus::Succeeded)));
        sequence.close();
        assert!(sequence.is_finished());
        assert!(sequence.dialog().is_none());
        assert_eq!(sequence.take_effects(), [Effect::Quit]);
        assert_eq!(sequence.exit_status(), ExitStatus::Failed);
        assert_eq!(sequence.results().len(), 2);
    }

    #[test]
    fn a_cancel_ends_the_sequence() {
        let mut sequence =
            ActivationSequence::new(vec![profile("Office"), profile("Lab")], false, 0);
        sequence.take_effects();
        sequence.cancel();
        sequence.cancel();
        assert_eq!(sequence.take_effects(), [Effect::CancelActivation]);
        sequence.activation_finished(Ok(report("Office", StepStatus::Canceled)));
        sequence.take_effects();
        sequence.close();
        assert!(sequence.is_finished());
        assert_eq!(sequence.take_effects(), [Effect::Quit]);
        assert_eq!(sequence.exit_status(), ExitStatus::Canceled);
    }

    #[test]
    fn the_last_run_of_a_profile_counts() {
        let office = profile("Office");
        let mut sequence = ActivationSequence::new(vec![office.clone()], true, 0);
        sequence.take_effects();
        sequence.activation_finished(Err("connection closed".to_owned()));
        sequence.take_effects();
        sequence.retry();
        assert_eq!(sequence.take_effects(), [Effect::Activate(office.id)]);
        sequence.activation_finished(Ok(report("Office", StepStatus::Succeeded)));
        let effects = sequence.take_effects();
        let [Effect::CloseActivationLater(run)] = effects[..] else {
            panic!("no auto close: {effects:?}");
        };
        sequence.auto_close(run);
        assert!(sequence.is_finished());
        assert_eq!(sequence.exit_status(), ExitStatus::Success);
        assert_eq!(sequence.take_effects(), [Effect::Quit]);
    }

    #[test]
    fn close_on_success_is_saved_once_and_kept_for_the_next_profile() {
        let mut sequence =
            ActivationSequence::new(vec![profile("Office"), profile("Lab")], false, 0);
        sequence.take_effects();
        sequence.set_close_on_success(true);
        sequence.set_close_on_success(true);
        assert_eq!(sequence.take_effects(), [Effect::SaveCloseOnSuccess(true)]);
        sequence.activation_finished(Ok(report("Office", StepStatus::Warning)));
        sequence.close();
        assert!(sequence.dialog().unwrap().close_on_success());
    }

    #[test]
    fn an_empty_sequence_ends_at_once() {
        let mut sequence = ActivationSequence::new(Vec::new(), false, 0);
        assert!(sequence.is_finished());
        assert_eq!(sequence.take_effects(), [Effect::Quit]);
        assert_eq!(sequence.exit_status(), ExitStatus::Success);
    }
}
