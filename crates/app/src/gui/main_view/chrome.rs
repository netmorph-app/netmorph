// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Frame of the main window: hint about the service, bar of areas, status
//! line, log area and the dialog for questions.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, TitleBar, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, img, px,
};
use netmorph_i18n::tr;
use netmorph_protocol::message::{LogLevel, StepStatus};
use netmorph_ui::{Answer, Area, HintKind, StatusKind};

use super::MainView;
use crate::gui::assets;

/// Symbol of an area in the bar.
fn area_icon(area: Area) -> IconName {
    match area {
        Area::Profiles => IconName::ListTree,
        Area::WiFi => IconName::Wifi,
        Area::Adapters => IconName::EthernetPort,
        Area::Automation => IconName::Zap,
        Area::Tools => IconName::Wrench,
        Area::Settings => IconName::Settings,
    }
}

impl MainView {
    /// Title bar with the wordmark in place of icon and window title.
    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let wordmark = if cx.theme().is_dark() {
            assets::WORDMARK_DARK
        } else {
            assets::WORDMARK
        };
        TitleBar::new()
            // Lower by half the descender, so that the letters are centered.
            .child(img(wordmark).relative().top(px(2.)).w(px(96.)).h(px(22.)))
            .into_any_element()
    }

    pub(super) fn render_service_hint(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hint = self.state.service_hint()?;
        let theme = cx.theme();
        // Text in the color of the kind on a faint background of the same
        // color stays readable in light and dark themes.
        let color = match hint.kind {
            HintKind::Info => theme.info,
            HintKind::Warning => theme.warning,
            HintKind::Error => theme.danger,
        };
        Some(
            h_flex()
                .w_full()
                .px_4()
                .py_2()
                .gap_3()
                .bg(color.opacity(0.15))
                .border_b_1()
                .border_color(color.opacity(0.5))
                .text_color(color)
                .child(div().flex_1().child(hint.text))
                .children(hint.action.map(|action| {
                    Button::new("service-action")
                        .label(action.label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.service_action(action, cx);
                        }))
                }))
                .into_any_element(),
        )
    }

    /// The hint about a new version of netmorph.
    pub(super) fn render_update_hint(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hint = self.state.updates().hint()?;
        let color = cx.theme().info;
        Some(
            h_flex()
                .w_full()
                .px_4()
                .py_2()
                .gap_3()
                .bg(color.opacity(0.15))
                .border_b_1()
                .border_color(color.opacity(0.5))
                .text_color(color)
                .child(div().flex_1().child(hint.text))
                .when(hint.can_install, |row| {
                    row.children(self.release_page_button("update-hint-page"))
                        .child(self.install_button("update-hint-install", cx))
                        .child(
                            Button::new("update-hint-close")
                                .ghost()
                                .icon(IconName::Close)
                                .tooltip(tr!("update.hide-until-the-next-version"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.dismiss_update();
                                    cx.notify();
                                })),
                        )
                })
                .into_any_element(),
        )
    }

    /// Installs the new version.
    pub(super) fn install_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .primary()
            .label(tr!("update.install"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.request_update();
                this.flush(cx);
            }))
    }

    /// Opens the page with the changes of the new version, if it has one.
    pub(super) fn release_page_button(&self, id: &'static str) -> Option<Button> {
        let page = self.state.updates().page()?;
        Some(
            Button::new(id)
                .outline()
                .label(tr!("update.changes"))
                .on_click(move |_, _, cx| cx.open_url(&page)),
        )
    }

    pub(super) fn render_area_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let current = self.state.area();
        let button = |area: Area, cx: &mut Context<Self>| {
            Button::new(("area", area as usize))
                .ghost()
                .icon(area_icon(area))
                .selected(area == current)
                .tooltip(area.label())
                .on_click(cx.listener(move |this, _, _, cx| this.request_area(area, cx)))
        };
        let top: Vec<Button> = Area::TOP.iter().map(|&area| button(area, cx)).collect();
        v_flex()
            .flex_none()
            .w(px(48.))
            .h_full()
            .py_2()
            .gap_1()
            .items_center()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(top)
            .child(div().flex_1())
            .child(button(Area::Settings, cx))
            .into_any_element()
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let service_color = if self.state.service_connected() {
            theme.success
        } else {
            theme.warning
        };
        let (message, message_color): (Option<String>, Hsla) =
            match (self.state.activation(), self.state.status()) {
                (Some(activation), _) if activation.is_running() => {
                    (Some(activation.status_text()), theme.info)
                }
                (Some(_), None) => (None, theme.foreground),
                (_, Some(status)) => (
                    Some(status.text.clone()),
                    match status.kind {
                        StatusKind::Success => theme.foreground,
                        StatusKind::Warning => theme.warning,
                        StatusKind::Error => theme.danger,
                    },
                ),
                (None, None) => (None, theme.foreground),
            };
        let last = self.state.log().last_activation().map(|last| {
            let text = match last.status.as_deref() {
                Some("succeeded" | "warning") => {
                    tr!("chrome.active", profile = last.profile, time = last.time)
                }
                Some(status) => tr!(
                    "chrome.last-activation-with-status",
                    status = StepStatus::from_name(status).map_or(status, |status| status.label()),
                    profile = last.profile
                ),
                None => tr!("chrome.last-activation", profile = last.profile),
            };
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(theme.muted_foreground)
                .child(text)
        });
        let log_open = self.state.log().is_open();
        h_flex()
            .flex_none()
            .w_full()
            .h(px(30.))
            .px_3()
            .gap_4()
            .items_center()
            .text_sm()
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .child(div().size(px(8.)).rounded_full().bg(service_color))
                    .child(self.state.service_text()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(message_color)
                    .children(message),
            )
            .children(last)
            .children(self.state.administration().is_unlocked().then(|| {
                Button::new("lock-administration")
                    .ghost()
                    .xsmall()
                    .icon(IconName::LockOpen)
                    .label(tr!("chrome.administration-unlocked"))
                    .tooltip(tr!("chrome.lock-the-administration-mode"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.lock_administration();
                        this.flush(cx);
                    }))
            }))
            .child(
                Button::new("toggle-log")
                    .ghost()
                    .xsmall()
                    .icon(if log_open {
                        IconName::PanelBottomClose
                    } else {
                        IconName::PanelBottomOpen
                    })
                    .label(tr!("common.log"))
                    .selected(log_open)
                    .tooltip(if log_open {
                        tr!("chrome.hide-the-log")
                    } else {
                        tr!("chrome.show-the-log")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.toggle_log();
                        this.flush(cx);
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_log(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let log = self.state.log();
        let rows: Vec<_> = log
            .rows()
            .into_iter()
            .rev()
            .enumerate()
            .map(|(index, row)| {
                let color = match row.level {
                    LogLevel::Error => theme.danger,
                    LogLevel::Warning => theme.warning,
                    LogLevel::Info | LogLevel::Debug => theme.foreground,
                };
                h_flex()
                    .id(("log-row", index))
                    .w_full()
                    .gap_3()
                    .px_3()
                    .py(px(2.))
                    .text_sm()
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child(row.time),
                    )
                    .child(div().flex_1().min_w_0().text_color(color).child(row.text))
            })
            .collect();
        let empty = rows.is_empty();
        v_flex()
            .size_full()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("chrome.log-newest-first"))
                    .child(div().flex_1())
                    .child(
                        Button::new("reload-log")
                            .ghost()
                            .xsmall()
                            .icon(IconName::RefreshCw)
                            .tooltip(tr!("chrome.read-the-log-again"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.reload_log();
                                this.flush(cx);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("log")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px_3()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(log.error().map_or_else(
                                    || tr!("chrome.no-activations-in-the-log").to_owned(),
                                    |error| tr!("common.the-log-cannot-be-read", error),
                                )),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn render_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let question = self.state.question()?;
        let theme = cx.theme();
        let buttons: Vec<Button> = question
            .answers()
            .iter()
            .enumerate()
            .map(|(index, &answer)| {
                let button = Button::new(("answer", index)).label(answer.label());
                let button = match answer {
                    Answer::Cancel => button.ghost(),
                    Answer::Delete | Answer::Remove => button.danger(),
                    _ if index == 0 => button.primary(),
                    _ => button,
                };
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.state.answer(answer);
                    this.flush(cx);
                }))
            })
            .collect();
        Some(
            div()
                .id("question")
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
                                .child(question.title()),
                        )
                        .child(question.text())
                        .child(h_flex().pt_2().gap_2().justify_end().children(buttons)),
                )
                .into_any_element(),
        )
    }
}
