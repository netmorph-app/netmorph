// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Window with the network info at the tray icon: a tool window without a
//! taskbar button. The values can be selected and copied, "Copy all" copies
//! everything as text. The window hides when it loses the focus and with
//! Escape, unless "Keep open" is set.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    ClipboardItem, Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Size,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, WindowControlArea, div,
    px, rems, size,
};
use netmorph_i18n::tr;
use netmorph_ui::NetworkInfo;

/// Width of the window, so that IPv6 addresses fit in one line.
pub const WIDTH: Pixels = px(460.);

/// What the window reports to the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoEvent {
    /// The user closed the window.
    Close,
    /// The user changed "Keep open".
    KeepOpen(bool),
    /// The window lost the focus.
    FocusLost,
}

/// View of the network info window.
pub struct InfoView {
    info: NetworkInfo,
    keep_open: bool,
    focus: FocusHandle,
    _activation: gpui_kit::Subscription,
}

impl EventEmitter<InfoEvent> for InfoView {}

impl InfoView {
    pub fn new(
        info: NetworkInfo,
        keep_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let activation = cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                cx.emit(InfoEvent::FocusLost);
            }
        });
        Self {
            info,
            keep_open,
            focus,
            _activation: activation,
        }
    }

    /// Shows new values.
    pub fn set_info(&mut self, info: NetworkInfo, cx: &mut Context<Self>) {
        if info != self.info {
            self.info = info;
            cx.notify();
        }
    }

    /// Size the window wants for its content, before the limit of the work
    /// area.
    pub fn wanted_size(info: &NetworkInfo) -> Size<Pixels> {
        // Head and foot of the window, a line of text, and per adapter the
        // padding of its block and the gaps.
        let lines = info.line_count() as f32;
        let adapters = info.adapters().len().max(1) as f32;
        size(WIDTH, px(108. + lines * 21. + adapters * 30.))
    }

    fn copy_all(&self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.info.copy_text()));
    }
}

impl Render for InfoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = h_flex()
            .id("info-header")
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                // The title moves the window; the button beside it does not.
                div()
                    .id("info-title")
                    .flex_1()
                    .window_control_area(WindowControlArea::Drag)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("common.network-info")),
            )
            .child(
                Button::new("info-close")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(tr!("info-window.close-esc"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(InfoEvent::Close))),
            );
        let body = div()
            .id("info-body")
            .flex_1()
            .min_h_0()
            .px_3()
            .py_2()
            .overflow_y_scroll()
            .text_sm()
            .child(
                TextView::markdown("info-text", self.info.markdown())
                    .style(
                        TextViewStyle::default()
                            .paragraph_gap(rems(0.5))
                            .code_block(StyleRefinement::default().px_2().py_1()),
                    )
                    // Each adapter's values can also be copied on their own.
                    .code_block_actions(|block, _, _| {
                        let code = block.code();
                        let mut hasher = std::hash::DefaultHasher::new();
                        std::hash::Hash::hash(&code, &mut hasher);
                        let id = std::hash::Hasher::finish(&hasher) as usize;
                        Button::new(("info-copy-block", id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .tooltip(tr!("info-window.copy-these-values"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                            })
                    })
                    .selectable(true),
            );
        let footer = h_flex()
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .child(
                Checkbox::new("info-keep-open")
                    .label(tr!("info-window.keep-open"))
                    .checked(self.keep_open)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.keep_open = *checked;
                        cx.emit(InfoEvent::KeepOpen(*checked));
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("info-copy")
                    .small()
                    .icon(IconName::Copy)
                    .label(tr!("info-window.copy-all"))
                    .tooltip(tr!("info-window.copy-the-network-info-as"))
                    .on_click(cx.listener(|this, _, _, cx| this.copy_all(cx))),
            );
        v_flex()
            .id("network-info")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "escape" {
                    cx.emit(InfoEvent::Close);
                } else if keystroke.key == "c"
                    && keystroke.modifiers.control
                    && keystroke.modifiers.shift
                {
                    this.copy_all(cx);
                }
            }))
            .size_full()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .child(header)
            .child(body)
            .child(footer)
    }
}
