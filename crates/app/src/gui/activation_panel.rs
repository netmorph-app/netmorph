// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The activation dialog: status, steps, the log of a failed activation,
//! "close automatically" and the buttons. The main window shows it over its
//! content, an activation from the tray or the command line in a window of
//! its own. The owner of the dialog gets the buttons as [`DialogAction`]s.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Theme, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClipboardItem, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use netmorph_i18n::tr;
use netmorph_protocol::message::{LogLevel, StepStatus};
use netmorph_ui::{ActivationDialog, Details, StepRow, StepState, level_text};

/// What a button or the checkbox of the dialog asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogAction {
    /// "Cancel" during the activation.
    Cancel,
    /// "Retry" after the end.
    Retry,
    /// "Close" after the end.
    Close,
    /// Unfold or fold the log of the activation.
    ToggleDetails,
    /// "Close automatically after a successful activation" changed.
    CloseOnSuccess(bool),
}

/// Receives the [`DialogAction`]s of the dialog.
pub type OnAction = Rc<dyn Fn(DialogAction, &mut App)>;

/// What the dialog shows besides the [`ActivationDialog`].
#[derive(Debug, Clone, Default)]
pub struct PanelOptions {
    /// State of the checkbox.
    pub close_on_success: bool,
    /// Whether "Retry" is possible.
    pub can_retry: bool,
    /// Line below the title, e.g. "Profile 1 of 3".
    pub subtitle: Option<String>,
}

/// Color of a result.
fn status_color(status: StepStatus, theme: &Theme) -> Hsla {
    match status {
        StepStatus::Succeeded | StepStatus::Skipped => theme.success,
        StepStatus::Warning => theme.warning,
        StepStatus::Failed => theme.danger,
        StepStatus::Canceled => theme.muted_foreground,
    }
}

/// Symbol of the state of a step.
fn state_symbol(state: StepState, theme: &Theme) -> AnyElement {
    let icon =
        |name: IconName, color: Hsla| Icon::new(name).small().text_color(color).into_any_element();
    match state {
        StepState::Pending => icon(IconName::Circle, theme.muted_foreground),
        StepState::Waiting(_) => icon(IconName::Timer, theme.info),
        StepState::Running => Spinner::new().small().color(theme.info).into_any_element(),
        StepState::Done(status @ (StepStatus::Succeeded | StepStatus::Skipped)) => {
            icon(IconName::CircleCheck, status_color(status, theme))
        }
        StepState::Done(status @ StepStatus::Warning) => {
            icon(IconName::TriangleAlert, status_color(status, theme))
        }
        StepState::Done(status @ StepStatus::Failed) => {
            icon(IconName::CircleX, status_color(status, theme))
        }
        StepState::Done(status @ StepStatus::Canceled) => {
            icon(IconName::Ban, status_color(status, theme))
        }
        StepState::NoResult => icon(IconName::CircleAlert, theme.muted_foreground),
    }
}

/// A click handler that hands `action` to the owner.
fn on_action(
    handler: &OnAction,
    action: DialogAction,
) -> impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut App) + 'static {
    let handler = handler.clone();
    move |_, _, cx| handler(action, cx)
}

/// The dialog over the content of a window: dimmed background, the panel
/// centred.
pub fn modal(panel: AnyElement, cx: &App) -> AnyElement {
    div()
        .id("activation")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui_kit::black().opacity(0.4))
        // The dialog is modal: clicks beside it go nowhere, and neither
        // they nor the pointer reach what lies below it.
        .occlude()
        .on_click(|_, _, _| {})
        .child(
            div()
                .w(px(560.))
                .max_w(gpui_kit::relative(0.9))
                .max_h(gpui_kit::relative(0.9))
                .flex()
                .rounded(px(8.))
                .border_1()
                .border_color(cx.theme().border)
                .child(panel),
        )
        .into_any_element()
}

/// Content of the activation dialog. Fills the space it gets.
pub fn activation_panel(
    dialog: &ActivationDialog,
    options: PanelOptions,
    handler: &OnAction,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let status_color = dialog
        .result()
        .map_or(theme.foreground, |status| status_color(status, &theme));

    let steps: Vec<AnyElement> = dialog
        .steps()
        .iter()
        .map(|row| render_step(row, &theme))
        .collect();
    let steps_empty = steps.is_empty();

    let mut buttons: Vec<Button> = Vec::new();
    if dialog.is_running() {
        buttons.push(
            Button::new("activation-cancel")
                .label(tr!("common.cancel"))
                .disabled(!dialog.can_cancel())
                .on_click(on_action(handler, DialogAction::Cancel)),
        );
    } else {
        buttons.push(
            Button::new("activation-retry")
                .label(tr!("common.retry"))
                .disabled(!options.can_retry)
                .tooltip(tr!("activation-panel.activate-the-saved-profile-again"))
                .on_click(on_action(handler, DialogAction::Retry)),
        );
        buttons.push(
            Button::new("activation-close")
                .primary()
                .label(tr!("common.close"))
                .on_click(on_action(handler, DialogAction::Close)),
        );
    }

    v_flex()
        .size_full()
        .p_5()
        .gap_3()
        .rounded(px(8.))
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(dialog.title()),
        )
        .children(options.subtitle.map(|subtitle| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(subtitle)
        }))
        .child(div().text_color(status_color).child(dialog.status_text()))
        .children(
            dialog
                .progress()
                .map(|fraction| Progress::new("activation-progress").value(fraction * 100.)),
        )
        .child(
            v_flex()
                .id("activation-steps")
                .flex_shrink(1.)
                .min_h(px(48.))
                .overflow_y_scroll()
                .border_1()
                .border_color(theme.border)
                .rounded(px(6.))
                .children(steps)
                .when(steps_empty, |list| {
                    list.child(
                        div()
                            .p_3()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(if dialog.is_running() {
                                tr!("activation-panel.waiting-for-the-plan-of")
                            } else {
                                tr!("activation-panel.no-steps")
                            }),
                    )
                }),
        )
        .children(render_details(handler, dialog, &theme))
        // Keeps the controls at the bottom when the panel is taller than
        // its content, as in the window at the tray icon.
        .child(div().flex_1())
        .child({
            let handler = handler.clone();
            Checkbox::new("close-on-success")
                .label(tr!(
                    "activation-panel.close-automatically-after-a-successful"
                ))
                .checked(options.close_on_success)
                .on_click(move |checked: &bool, _, cx| {
                    handler(DialogAction::CloseOnSuccess(*checked), cx);
                })
        })
        .child(h_flex().pt_2().gap_2().justify_end().children(buttons))
        .into_any_element()
}

/// The log of an activation that did not succeed, folded at first.
fn render_details(
    handler: &OnAction,
    dialog: &ActivationDialog,
    theme: &Theme,
) -> Option<AnyElement> {
    let details = dialog.details();
    if matches!(details, Details::None) {
        return None;
    }
    let open = dialog.details_open();
    let header = h_flex()
        .gap_2()
        .items_center()
        .child(
            Button::new("activation-details")
                .ghost()
                .small()
                .icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .label(tr!("activation-panel.log-of-this-activation"))
                .on_click(on_action(handler, DialogAction::ToggleDetails)),
        )
        .child(div().flex_1())
        .children(details.copy_text().filter(|_| open).map(|text| {
            Button::new("activation-copy-log")
                .ghost()
                .small()
                .icon(IconName::Copy)
                .tooltip(tr!("activation-panel.copy-the-log-of-this"))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })
        }));
    let body = open.then(|| {
        let content: AnyElement = match details {
            Details::None => div().into_any_element(),
            Details::Loading => div()
                .text_color(theme.muted_foreground)
                .child(tr!("activation-panel.reading-the-log"))
                .into_any_element(),
            Details::Failed(error) => div()
                .text_color(theme.danger)
                .child(tr!("common.the-log-cannot-be-read", error))
                .into_any_element(),
            Details::Loaded(rows) if rows.is_empty() => div()
                .text_color(theme.muted_foreground)
                .child(tr!("activation-panel.the-log-has-no-entries"))
                .into_any_element(),
            Details::Loaded(rows) => v_flex()
                .children(rows.iter().map(|row| {
                    let color = match row.level {
                        LogLevel::Error => theme.danger,
                        LogLevel::Warning => theme.warning,
                        LogLevel::Info | LogLevel::Debug => theme.foreground,
                    };
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} {}", row.time, level_text(row.level))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(color)
                                .child(row.text.clone()),
                        )
                }))
                .into_any_element(),
        };
        v_flex()
            .id("activation-log")
            .max_h(px(160.))
            .overflow_y_scroll()
            .p_2()
            .text_xs()
            .rounded(px(6.))
            .bg(theme.sidebar)
            .child(content)
    });
    Some(
        v_flex()
            .gap_1()
            .flex_none()
            .child(header)
            .children(body)
            .into_any_element(),
    )
}

fn render_step(row: &StepRow, theme: &Theme) -> AnyElement {
    let state_color = match row.state {
        StepState::Done(status) => status_color(status, theme),
        StepState::Running | StepState::Waiting(_) => theme.info,
        StepState::Pending | StepState::NoResult => theme.muted_foreground,
    };
    let message_color = match row.state {
        StepState::Done(StepStatus::Failed) => theme.danger,
        StepState::Done(StepStatus::Warning) => theme.warning,
        _ => theme.muted_foreground,
    };
    h_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_3()
        .items_start()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_none()
                .pt(px(2.))
                .child(state_symbol(row.state, theme)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(format!("{}. {}", row.number, row.title))
                .when(!row.subprofile.is_empty(), |column| {
                    column.child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(row.detail()),
                    )
                })
                .children(
                    row.message
                        .clone()
                        .map(|message| div().text_sm().text_color(message_color).child(message)),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_sm()
                .whitespace_nowrap()
                .text_color(state_color)
                .child(row.state_text()),
        )
        .into_any_element()
}
