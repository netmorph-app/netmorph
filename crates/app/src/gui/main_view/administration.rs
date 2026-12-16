// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Administration mode in the main window: its part of the area "Settings",
//! the dialog for the administrator password and the note above the editor.
//! Design: `docs/service.md#administration-mode`.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
};
use netmorph_core::administration::{Category, Protection};
use netmorph_i18n::tr;
use netmorph_protocol::message::AdministrationState;
use netmorph_ui::{administration_hint, locked_profiles_hint, protection_hint};

use super::MainView;
use crate::gui::service::Job;
use crate::gui::text_input::text_input;

/// Time between two readings of the state while the mode is unlocked: the
/// service locks it by itself, and the command line can.
const WATCH_INTERVAL: Duration = Duration::from_secs(30);

/// Fields of the dialog for the administrator password. The typed text
/// stays here until the user confirms.
pub(super) struct PasswordInputs {
    password: Entity<InputState>,
    repeated: Entity<InputState>,
    /// Headline of the dialog the fields were made ready for and whether
    /// the service checked the password then.
    shown: Option<(&'static str, bool)>,
}

impl PasswordInputs {
    /// The fields with their placeholders.
    pub(super) fn placeholders(&self) -> [(&Entity<InputState>, &'static str); 2] {
        [
            (&self.password, tr!("common.password")),
            (&self.repeated, tr!("common.repeat-the-password")),
        ]
    }
}

pub(super) fn inputs(
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> (PasswordInputs, Vec<Subscription>) {
    let mut subscriptions = Vec::new();
    let mut field = |placeholder: &'static str| {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(placeholder)
        });
        subscriptions.push(cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_password(cx);
            }
        }));
        input
    };
    let inputs = PasswordInputs {
        password: field(tr!("common.password")),
        repeated: field(tr!("common.repeat-the-password")),
        shown: None,
    };
    (inputs, subscriptions)
}

impl MainView {
    /// Empties the fields for a new dialog, after a wrong password and once
    /// the dialog is closed, so that no password stays in them.
    pub(super) fn sync_password_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .state
            .password_dialog()
            .map(|dialog| (dialog.title(), dialog.is_checking()));
        let shown = self.password_inputs.shown;
        if current == shown {
            return;
        }
        self.password_inputs.shown = current;
        if current.is_some_and(|(_, checking)| checking) {
            return;
        }
        for input in [
            &self.password_inputs.password,
            &self.password_inputs.repeated,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if current.is_some() {
            self.password_inputs
                .password
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            window.blur(cx);
        }
    }

    /// Keeps the shown state current while the mode is unlocked.
    pub(super) fn watch_administration(&mut self, cx: &mut Context<Self>) {
        if !self.state.administration().is_unlocked() {
            self.administration_watch = None;
            return;
        }
        if self.administration_watch.is_some() {
            return;
        }
        self.administration_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH_INTERVAL).await;
                let sent = this.update(cx, |this, _| {
                    this.workers.service.send(Job::LoadAdministration);
                });
                if sent.is_err() {
                    return;
                }
            }
        }));
    }

    /// Whether the settings need the administrator password now; asks for
    /// it if so.
    pub(super) fn settings_locked(&mut self, cx: &mut Context<Self>) -> bool {
        let locked = self.state.is_locked_for(Protection::Settings);
        if locked {
            self.state.request_unlock();
            self.flush(cx);
        }
        locked
    }

    fn submit_password(&mut self, cx: &mut Context<Self>) {
        let password = self.password_inputs.password.read(cx).unmask_value();
        let repeated = self.password_inputs.repeated.read(cx).unmask_value();
        self.state.submit_password(&password, &repeated);
        self.flush(cx);
    }

    fn cancel_password(&mut self, cx: &mut Context<Self>) {
        self.state.cancel_password();
        self.flush(cx);
    }

    pub(super) fn render_password_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.state.password_dialog()?;
        let theme = cx.theme();
        let checking = dialog.is_checking();
        Some(
            div()
                .id("password-dialog")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.4))
                // Modal like the dialog for questions.
                .occlude()
                .on_click(|_, _, _| {})
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.cancel_password(cx);
                    }
                }))
                .child(
                    v_flex()
                        .w(px(420.))
                        .p_5()
                        .gap_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(dialog.title()),
                        )
                        .child(dialog.text().to_owned())
                        .child(text_input(&self.password_inputs.password).disabled(checking))
                        .children(
                            dialog.asks_twice().then(|| {
                                text_input(&self.password_inputs.repeated).disabled(checking)
                            }),
                        )
                        .children(dialog.error().map(|error| {
                            div()
                                .text_sm()
                                .text_color(theme.danger)
                                .child(error.to_owned())
                        }))
                        .child(
                            h_flex()
                                .pt_2()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("password-confirm")
                                        .primary()
                                        .label(dialog.confirm_label())
                                        .loading(checking)
                                        .disabled(checking)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.submit_password(cx)),
                                        ),
                                )
                                .child(
                                    Button::new("password-cancel")
                                        .ghost()
                                        .label(tr!("common.cancel"))
                                        .disabled(checking)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.cancel_password(cx)),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Note above the editor about what of the profile is locked.
    pub(super) fn render_profile_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = self.state.profile_note()?;
        let theme = cx.theme();
        Some(
            h_flex()
                .flex_none()
                .w_full()
                .px_4()
                .py_2()
                .gap_2()
                .items_center()
                .text_sm()
                .border_b_1()
                .border_color(theme.border)
                .text_color(theme.muted_foreground)
                .child(gpui_kit::component::Icon::new(IconName::Lock))
                .child(div().flex_1().min_w_0().child(note))
                .child(self.unlock_button("unlock-editor", cx))
                .into_any_element(),
        )
    }

    /// Note at the top of the area "Settings" while it is protected.
    pub(super) fn render_settings_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.state.is_locked_for(Protection::Settings).then(|| {
            h_flex()
                .gap_3()
                .items_center()
                .child(gpui_kit::component::Icon::new(IconName::Lock))
                .child(tr!("administration.the-settings-need-the-administrator"))
                .child(self.unlock_button("unlock-settings", cx))
                .into_any_element()
        })
    }

    fn unlock_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .outline()
            .label(tr!("administration.unlock-dialog"))
            .disabled(self.state.waits_for_answer())
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.request_unlock();
                this.flush(cx);
            }))
    }

    /// The part "Administration" of the area "Settings".
    pub(super) fn render_administration(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let hint = |text: &'static str| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        let mode = self.state.administration();
        let mut parts = vec![hint(administration_hint())];
        parts.extend(mode.note().map(|note| {
            div()
                .text_sm()
                .text_color(theme.danger)
                .child(note)
                .into_any_element()
        }));
        if !self.state.service_connected() {
            parts.push(hint(tr!("administration.the-netmorph-service-is-not")));
            return parts;
        }
        let Some(state) = mode.state() else {
            return parts;
        };
        let busy = mode.is_running() || self.state.waits_for_answer();
        let new_password = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            Button::new(id)
                .outline()
                .label(label)
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.request_new_password();
                    this.flush(cx);
                }))
        };
        let buttons = match state {
            AdministrationState::Off => vec![new_password(
                "set-password",
                tr!("administration.set-password-dialog"),
                cx,
            )],
            AdministrationState::Locked => vec![self.unlock_button("unlock-administration", cx)],
            AdministrationState::Unlocked => vec![
                Button::new("lock-now")
                    .outline()
                    .label(tr!("administration.lock"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.lock_administration();
                        this.flush(cx);
                    })),
                new_password("change-password", tr!("administration.change-password"), cx),
                Button::new("remove-password")
                    .outline()
                    .label(tr!("administration.remove-password"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.request_remove_password();
                        this.flush(cx);
                    })),
            ],
            AdministrationState::Damaged { .. } => Vec::new(),
        };
        parts.push(h_flex().gap_2().children(buttons).into_any_element());
        if matches!(
            state,
            AdministrationState::Off | AdministrationState::Damaged { .. }
        ) {
            return parts;
        }

        let can_change = mode.can_change();
        let row = |label: &'static str, control: Switch| {
            h_flex()
                .gap_3()
                .items_center()
                .child(div().w(px(220.)).child(label))
                .child(control)
                .into_any_element()
        };
        let title = |text: &'static str| {
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(text)
                .into_any_element()
        };
        parts.push(title(tr!("administration.the-password-is-needed-for")));
        for protection in Protection::ALL {
            parts.push(row(
                protection.label(),
                Switch::new(("protection", protection as usize))
                    .checked(mode.protects(protection))
                    .disabled(!can_change)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.state.set_protected(protection, *checked);
                        this.flush(cx);
                    })),
            ));
            parts.push(hint(protection_hint(protection)));
        }
        parts.push(title(tr!("administration.restricted-settings-in-profiles")));
        for category in Category::ALL {
            parts.push(row(
                category.label(),
                Switch::new(("restricted", category as usize))
                    .checked(mode.restricts(category))
                    .disabled(!can_change)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.state.set_restricted(category, *checked);
                        this.flush(cx);
                    })),
            ));
        }
        parts.push(hint(tr!("administration.the-profiles-can-be-activated")));
        parts.push(title(tr!("common.locked-profiles")));
        parts.push(hint(locked_profiles_hint()));
        parts
    }
}
