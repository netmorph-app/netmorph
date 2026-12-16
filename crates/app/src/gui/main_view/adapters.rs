// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Network adapters": the adapters of the computer with hiding, and
//! the details of the selected one beside the list.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use netmorph_core::adapter::{AdapterId, AdapterStatus};
use netmorph_i18n::tr;
use netmorph_ui::DetailsPanel;

use super::MainView;

/// Width of the details beside the list.
const DETAILS_WIDTH: f32 = 460.;

/// Width of the labels in the details.
const LABEL_WIDTH: f32 = 132.;

/// Width of the values where the labels are names of the system and take
/// the rest.
const SHORT_VALUE_WIDTH: f32 = 180.;

impl MainView {
    fn refresh_adapters(&mut self, cx: &mut Context<Self>) {
        // The answer with the adapters asks for their details.
        let _ = self.adapter_requests.try_send(());
        cx.notify();
    }

    fn set_show_hidden(&mut self, show: bool, cx: &mut Context<Self>) {
        self.state.adapters_mut().set_show_hidden(show);
        cx.notify();
    }

    fn set_adapter_hidden(&mut self, id: AdapterId, hidden: bool, cx: &mut Context<Self>) {
        if self.state.adapters_mut().set_hidden(id, hidden).is_some()
            && let Err(error) = self.change_preferences(|preferences| {
                preferences.set_adapter_hidden(id, hidden);
            })
        {
            self.state.adapters_mut().set_save_error(error);
        }
        cx.notify();
    }

    /// Shows the details of an adapter, read anew, or closes them.
    fn select_adapter(&mut self, id: AdapterId, cx: &mut Context<Self>) {
        self.state.adapters_mut().select(id);
        if self.state.adapters().selected().is_some() {
            let _ = self.workers.adapter_details.try_send(());
        }
        cx.notify();
    }

    fn copy_adapter_details(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.state.adapters().copy_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn render_adapters(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let adapters = self.state.adapters();
        let panel = adapters.details_panel();

        let toolbar = h_flex()
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("common.network-adapters")),
            )
            .child(div().flex_1())
            .child(
                Checkbox::new("show-hidden")
                    .label(adapters.show_hidden_label())
                    .checked(adapters.show_hidden())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_show_hidden(*checked, cx);
                    })),
            )
            .child(
                Button::new("copy-adapters")
                    .label(tr!("common.copy"))
                    .icon(IconName::Copy)
                    .disabled(!adapters.can_copy())
                    .tooltip(adapters.copy_tooltip())
                    .on_click(cx.listener(|this, _, _, cx| this.copy_adapter_details(cx))),
            )
            .child(
                Button::new("refresh-adapters")
                    .label(tr!("common.refresh"))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_adapters(cx))),
            );

        // With the details open the list is narrow: the kind moves below
        // the name and the MAC address stays in the details.
        let narrow = panel.is_some();
        let rows = adapters.rows().into_iter().enumerate().map(|(index, row)| {
            let id = row.adapter.id;
            let hidden = row.hidden;
            let selected = row.selected;
            let status_color = if row.adapter.status == AdapterStatus::Connected {
                theme.success
            } else {
                theme.muted_foreground
            };
            let description = if narrow {
                format!("{} · {}", row.adapter.kind, row.adapter.description)
            } else {
                row.adapter.description.clone()
            };
            h_flex()
                .id(("adapter-row", index))
                .w_full()
                .px_4()
                .py_2()
                .gap_4()
                .items_center()
                .border_b_1()
                .border_color(theme.border)
                .cursor_pointer()
                .when(selected, |row| row.bg(theme.accent))
                .when(!selected, |row| {
                    row.hover(|row| row.bg(theme.accent.opacity(0.5)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.select_adapter(id, cx)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .when(hidden, |name| name.opacity(0.5))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(row.adapter.name.clone()),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(description),
                        ),
                )
                .when(!narrow, |line| {
                    line.child(
                        div()
                            .flex_none()
                            .w(px(64.))
                            .when(hidden, |kind| kind.opacity(0.5))
                            .child(row.adapter.kind.to_string()),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .w(px(104.))
                        .whitespace_nowrap()
                        .text_color(status_color)
                        .when(hidden, |status| status.opacity(0.5))
                        .child(row.adapter.status.to_string()),
                )
                .when(!narrow, |line| {
                    line.child(
                        div()
                            .flex_none()
                            .w(px(156.))
                            .whitespace_nowrap()
                            .when(hidden, |address| address.opacity(0.5))
                            .child(row.mac_address()),
                    )
                })
                .child(
                    Button::new(("toggle-hidden", index))
                        .flex_none()
                        .small()
                        .ghost()
                        .w(px(96.))
                        .label(row.toggle_label())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // The row below would take the click as well.
                            cx.stop_propagation();
                            this.set_adapter_hidden(id, !hidden, cx);
                        })),
                )
        });

        let message = adapters.message().map(|text| {
            let color = if adapters.has_error() {
                theme.danger
            } else {
                theme.muted_foreground
            };
            div().px_4().py_3().text_color(color).child(text)
        });

        let list = v_flex()
            .id("adapters")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .children(rows)
            .children(message);

        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .child(toolbar)
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_start()
                    .child(list)
                    .children(panel.map(|panel| self.render_adapter_details(panel, cx))),
            )
            .into_any_element()
    }

    /// The details of the selected adapter at the right of the list. A
    /// click on a value copies it.
    fn render_adapter_details(&self, panel: DetailsPanel, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let header = h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_3()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(panel.name),
            )
            .child(
                Button::new("close-adapter-details")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(tr!("common.close"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.adapters_mut().close_details();
                        cx.notify();
                    })),
            );

        let message = panel.message.map(|text| {
            div()
                .text_color(if panel.failed {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(text)
        });

        let sections = panel
            .sections
            .into_iter()
            .enumerate()
            .map(|(section_index, section)| {
                let long_labels = section.long_labels;
                let rows =
                    section
                        .rows
                        .into_iter()
                        .enumerate()
                        .map(|(row_index, row)| {
                            let values = row.values.into_iter().enumerate().map(
                                |(value_index, value)| {
                                    let id = SharedString::from(format!(
                                        "adapter-detail-{section_index}-{row_index}-{value_index}"
                                    ));
                                    let copied = value.clone();
                                    div()
                                        .id(id)
                                        .w_full()
                                        .cursor_pointer()
                                        .rounded_sm()
                                        .hover(|value| value.bg(theme.accent))
                                        .tooltip(|window, cx| {
                                            Tooltip::new(tr!("adapters.click-to-copy"))
                                                .build(window, cx)
                                        })
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copied.clone(),
                                            ));
                                        })
                                        .child(value)
                                },
                            );
                            let label = div().text_color(theme.muted_foreground).child(row.label);
                            let values = v_flex().min_w_0().children(values);
                            let line = h_flex().w_full().gap_3().items_start();
                            if long_labels {
                                line.child(label.flex_1().min_w_0())
                                    .child(values.flex_none().w(px(SHORT_VALUE_WIDTH)))
                            } else {
                                line.child(label.flex_none().w(px(LABEL_WIDTH)))
                                    .child(values.flex_1())
                            }
                        });
                v_flex()
                    .w_full()
                    .gap_1()
                    .text_sm()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(section.title),
                    )
                    .children(rows)
                    .children(
                        section
                            .note
                            .map(|note| div().text_color(theme.muted_foreground).child(note)),
                    )
            });

        v_flex()
            .id("adapter-details")
            .flex_none()
            .h_full()
            .w(px(DETAILS_WIDTH))
            .bg(theme.background)
            .border_l_1()
            .border_color(theme.border)
            .child(header)
            .child(
                v_flex()
                    .id("adapter-details-content")
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_4()
                    .overflow_y_scroll()
                    .children(message)
                    .children(sections),
            )
            .into_any_element()
    }
}
