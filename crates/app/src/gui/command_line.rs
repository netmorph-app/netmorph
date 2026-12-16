// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Activation from the command line of the app (`--activate`): in a process
//! of its own without tray icon and single instance, with the activation
//! dialog, only a notification at the end or silent. The process ends with
//! the exit code of [`ExitStatus`].

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use async_channel::Sender;
use gpui_kit::component::Theme;
use gpui_kit::{AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, QuitMode};
use netmorph_core::command_line::{ExitStatus, SelectedProfile};
use netmorph_core::preferences::UserPreferences;
use netmorph_i18n::tr;
use netmorph_platform::client::{self, ActivationCallbacks, UserSettings};
use netmorph_ui::{
    AUTO_CLOSE_DELAY_MS, ActivationSequence, Effect, Notice, ProfileResult, continues_after,
    exit_status, failure_notice, result_notice,
};

use super::activation_panel::{self, DialogAction, OnAction, PanelOptions};
use super::activation_window::{self, ActivationView};
use super::service::{self, Job, Jobs, Reply};
use super::{MessageKind, assets, placement, shell, show_message};

/// How long reading the profiles waits for the service.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Most of the work area the activation window takes in height.
const MAX_HEIGHT: f32 = 0.8;

/// What the activation shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    /// The activation dialog per profile.
    Dialog,
    /// A Windows notification at the end.
    Notify,
    /// Nothing.
    Silent,
}

/// Activates the profiles named by `arguments` one after the other. All
/// are looked up first; if one names no single profile, nothing is
/// activated.
pub fn run(arguments: &[String], display: Display) -> ExitStatus {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            report_failure(&error.to_string(), display);
            return ExitStatus::Failed;
        }
    };
    let profiles = match runtime.block_on(client::find_profiles(arguments, REQUEST_TIMEOUT)) {
        Ok(profiles) => profiles,
        Err(not_activated) => {
            report_failure(&not_activated.messages().join("\n"), display);
            return not_activated.exit_status();
        }
    };
    match display {
        Display::Dialog => {
            drop(runtime);
            run_dialogs(profiles)
        }
        Display::Notify | Display::Silent => {
            let results = runtime.block_on(activate_all(&profiles));
            if display == Display::Notify {
                show_notice(result_notice(&results, profiles.len()));
            }
            exit_status(&results)
        }
    }
}

/// An error before the first activation: in a message window with the
/// dialog, as notification with `--notify`.
fn report_failure(text: &str, display: Display) {
    match display {
        Display::Dialog => show_message(text, MessageKind::Error),
        Display::Notify => show_notice(failure_notice(text)),
        Display::Silent => {}
    }
}

/// Activates without dialog until the end or a cancel in another program.
/// User steps run in this process.
async fn activate_all(profiles: &[SelectedProfile]) -> Vec<ProfileResult> {
    let mut results = Vec::new();
    for profile in profiles {
        let mut callbacks = ActivationCallbacks::new(UserSettings, |_| {});
        let result = client::activate(profile.id, &mut callbacks, std::future::pending()).await;
        let result = ProfileResult {
            name: profile.name.clone(),
            result: result.map_err(|error| error.to_string()),
        };
        let go_on = continues_after(&result);
        results.push(result);
        if !go_on {
            break;
        }
    }
    results
}

/// Shows a notification and ends. Windows keeps it in the notification
/// centre after the end of the process.
fn show_notice(notice: Notice) {
    gpui_kit::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.set_app_identity(super::APP_USER_MODEL_ID, netmorph_core::PRODUCT_NAME);
            super::notify(notice, cx);
            cx.quit();
        });
}

/// One activation window after the other until the last is closed.
fn run_dialogs(profiles: Vec<SelectedProfile>) -> ExitStatus {
    // Stays "failed" if the program ends without a result.
    let exit = Rc::new(Cell::new(ExitStatus::Failed));
    let result = exit.clone();
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::sync_system_appearance(None, cx);
            let (jobs, replies) = service::spawn();
            let runner = cx.new(|_| Runner::new(profiles, jobs, result));
            super::forward(cx, &runner, replies, Runner::service_reply);
            runner.update(cx, Runner::flush);
        });
    exit.get()
}

/// Carries out the [`ActivationSequence`] and shows its dialog.
struct Runner {
    sequence: ActivationSequence,
    jobs: Jobs,
    /// Cancels the running activation.
    cancel: Option<Sender<()>>,
    /// The window, `None` until it is open, and the position of the
    /// profile it shows.
    window: Option<(Option<AnyWindowHandle>, (usize, usize))>,
    preferences_path: Option<PathBuf>,
    exit: Rc<Cell<ExitStatus>>,
}

impl Runner {
    fn new(profiles: Vec<SelectedProfile>, jobs: Jobs, exit: Rc<Cell<ExitStatus>>) -> Self {
        let preferences_path = netmorph_platform::preferences_path().ok();
        let close_on_success = preferences_path
            .as_deref()
            .map(UserPreferences::load)
            .unwrap_or_default()
            .close_activation_on_success;
        Self {
            sequence: ActivationSequence::new(
                profiles,
                close_on_success,
                netmorph_platform::utc_offset_minutes(),
            ),
            jobs,
            cancel: None,
            window: None,
            preferences_path,
            exit,
        }
    }

    fn service_reply(&mut self, reply: Reply, cx: &mut Context<Self>) {
        match reply {
            Reply::Event(event) => self.sequence.activation_event(&event),
            Reply::Activated(result) => {
                self.cancel = None;
                self.sequence.activation_finished(result);
            }
            // This window does not ask for the password.
            Reply::Protected(Effect::Activate(_), refusal) => {
                self.cancel = None;
                self.sequence.activation_finished(Err(refusal));
            }
            Reply::ActivationLog(id, result) => self.sequence.activation_log_loaded(&id, result),
            Reply::Status(_)
            | Reply::Profiles(_)
            | Reply::Saved(_)
            | Reply::Changed(_)
            | Reply::Log(_)
            | Reply::BeforeSignIn(_)
            | Reply::BeforeSignInSaved(_)
            | Reply::Encryption(_)
            | Reply::EncryptionSaved(_)
            | Reply::Administration(_)
            | Reply::AdministrationChanged(_)
            | Reply::Updates(_)
            | Reply::UpdatesChecked(_)
            | Reply::UpdateCheckSaved(_)
            | Reply::UpdateStarted(_)
            | Reply::Protected(..) => {}
        }
        self.flush(cx);
    }

    fn dialog_action(&mut self, action: DialogAction, cx: &mut Context<Self>) {
        match action {
            DialogAction::Cancel => self.sequence.cancel(),
            DialogAction::Retry => self.sequence.retry(),
            DialogAction::Close => self.sequence.close(),
            DialogAction::ToggleDetails => self.sequence.toggle_details(),
            DialogAction::CloseOnSuccess(close) => self.sequence.set_close_on_success(close),
        }
        self.flush(cx);
    }

    /// Carries out the effects of the last change and shows the window of
    /// the current profile.
    fn flush(&mut self, cx: &mut Context<Self>) {
        for effect in self.sequence.take_effects() {
            match effect {
                Effect::Activate(id) => {
                    let (sender, cancel) = async_channel::bounded(1);
                    self.cancel = Some(sender);
                    self.jobs.send(Job::Activate { id, cancel });
                }
                Effect::CancelActivation => {
                    if let Some(cancel) = &self.cancel {
                        let _ = cancel.try_send(());
                    }
                }
                Effect::LoadActivationLog(id) => {
                    self.jobs.send(Job::LoadActivationLog(id));
                }
                Effect::CloseActivationLater(run) => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(AUTO_CLOSE_DELAY_MS))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.sequence.auto_close(run);
                            this.flush(cx);
                        });
                    })
                    .detach();
                }
                Effect::SaveCloseOnSuccess(close) => self.save_close_on_success(close),
                Effect::Quit => {
                    self.exit.set(self.sequence.exit_status());
                    self.close_window(cx);
                    cx.quit();
                    return;
                }
                _ => {}
            }
        }
        self.show_window(cx);
        cx.notify();
    }

    fn save_close_on_success(&self, close: bool) {
        let Some(path) = &self.preferences_path else {
            return;
        };
        let mut preferences = UserPreferences::load(path);
        preferences.close_activation_on_success = close;
        if let Err(error) = preferences.save(path) {
            eprintln!(
                "netmorph-app: {}",
                tr!("common.cannot-save-the-preferences", error)
            );
        }
    }

    /// A window per profile: the next opens when the dialog of the previous
    /// one was closed.
    fn show_window(&mut self, cx: &mut Context<Self>) {
        let wanted = self.sequence.dialog().map(|_| self.sequence.position());
        if self.window.as_ref().map(|(_, position)| *position) == wanted {
            return;
        }
        self.close_window(cx);
        let Some(position) = wanted else {
            return;
        };
        self.window = Some((None, position));
        // The window renders the runner at once, so it opens after this
        // update.
        let runner = cx.entity();
        cx.defer(move |cx| open_window(&runner, position, cx));
    }

    /// The click on "Close" is handled within an update of the window. GPUI
    /// does not find the window until that ends, so it is removed afterwards.
    fn close_window(&mut self, cx: &mut App) {
        if let Some((Some(handle), _)) = self.window.take() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
}

/// Opens the window for the profile at `position`, unless another one is
/// wanted by now. Without a window the program could not end, so it ends at
/// once as failed.
fn open_window(runner: &Entity<Runner>, position: (usize, usize), cx: &mut App) {
    if runner.read(cx).window != Some((None, position)) {
        return;
    }
    let Some(place) = placement::bottom_right(activation_window::SIZE, MAX_HEIGHT) else {
        window_failed(runner, tr!("command-line.no-screen-for-it"), cx);
        return;
    };
    let owner = runner.clone();
    let window = gpui_kit::open_window(shell::popup_options(place), cx, move |window, cx| {
        let weak = owner.downgrade();
        // Alt+F4 closes like "Close", but not during the activation. The
        // window goes with the next flush, outside of this callback.
        window.on_window_should_close(cx, move |_, cx| {
            let weak = weak.clone();
            cx.defer(move |cx| {
                if let Some(runner) = weak.upgrade() {
                    runner.update(cx, |runner, cx| {
                        runner.dialog_action(DialogAction::Close, cx);
                    });
                }
            });
            false
        });
        cx.new(|cx| ActivationView::new(owner, runner_panel, cx))
    });
    let runner = runner.clone();
    cx.spawn(async move |cx| {
        let opened = window.await;
        cx.update(|cx| window_opened(&runner, position, opened, cx));
    })
    .detach();
}

/// Keeps the window that was opened for the profile at `position`. GPUI
/// opens it after the request; if it is unwanted by then, it closes at once.
fn window_opened(
    runner: &Entity<Runner>,
    position: (usize, usize),
    opened: gpui_kit::Result<(AnyWindowHandle, Entity<ActivationView<Runner>>)>,
    cx: &mut App,
) {
    let wanted = runner.read(cx).window == Some((None, position));
    match opened {
        Ok((handle, _)) if wanted => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            runner.update(cx, |runner, _| {
                runner.window = Some((Some(handle), position));
            });
        }
        Ok((handle, _)) => {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        Err(error) if wanted => window_failed(runner, &error.to_string(), cx),
        Err(_) => {}
    }
}

/// Ends the program as failed: without a window nobody could end it.
fn window_failed(runner: &Entity<Runner>, error: &str, cx: &mut App) {
    eprintln!(
        "netmorph-app: {}",
        tr!("common.cannot-open-the-activation-window", error)
    );
    runner.update(cx, |runner, _| runner.exit.set(ExitStatus::Failed));
    cx.quit();
}

/// The dialog of the current profile.
fn runner_panel(entity: &Entity<Runner>, runner: &Runner, cx: &App) -> Option<AnyElement> {
    let dialog = runner.sequence.dialog()?;
    let (number, total) = runner.sequence.position();
    let options = PanelOptions {
        close_on_success: runner.sequence.close_on_success(),
        can_retry: true,
        subtitle: (total > 1).then(|| tr!("command-line.profile-of", number, total)),
    };
    let entity = entity.clone();
    let handler: OnAction = Rc::new(move |action, cx| {
        entity.update(cx, |runner, cx| runner.dialog_action(action, cx));
    });
    Some(activation_panel::activation_panel(
        dialog, options, &handler, cx,
    ))
}
