// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Window at the tray icon that counts down before the automation
//! activates a profile. "Cancel" calls the activation off, "Activate now"
//! ends the wait. The window opens without taking the focus, so that keys
//! typed in another program do not press its buttons.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, Size, Styled as _, Window, WindowControlArea, div, px, size,
};
use netmorph_i18n::tr;
use netmorph_ui::Countdown;

/// Size of the window, with room for two lines of conditions.
pub const SIZE: Size<Pixels> = size(px(380.), px(172.));

/// What the window reports to the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountdownEvent {
    /// The user called the activation off.
    Cancel,
    /// The user does not want to wait.
    ActivateNow,
}

/// View of the countdown window.
pub struct CountdownView {
    countdown: Countdown,
}

impl EventEmitter<CountdownEvent> for CountdownView {}

impl CountdownView {
    pub fn new(countdown: Countdown) -> Self {
        Self { countdown }
    }

    /// Shows the time left, or another profile.
    pub fn set(&mut self, countdown: Countdown, cx: &mut Context<Self>) {
        if countdown != self.countdown {
            self.countdown = countdown;
            cx.notify();
        }
    }
}

impl Render for CountdownView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let countdown = &self.countdown;
        v_flex()
            .id("countdown")
            .size_full()
            .px_4()
            .py_3()
            .gap_1()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .child(
                // The title moves the window.
                div()
                    .id("countdown-title")
                    .window_control_area(WindowControlArea::Drag)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("countdown-window.netmorph-automatic-activation")),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(tr!(
                        "countdown-window.is-activated-in-s",
                        name = countdown.name,
                        seconds = countdown.seconds
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(countdown.conditions.clone()),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("countdown-now")
                            .small()
                            .label(tr!("countdown-window.activate-now"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(CountdownEvent::ActivateNow);
                            })),
                    )
                    .child(
                        Button::new("countdown-cancel")
                            .small()
                            .primary()
                            .label(tr!("common.cancel"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(CountdownEvent::Cancel))),
                    ),
            )
    }
}
