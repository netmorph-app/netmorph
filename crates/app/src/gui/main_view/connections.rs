// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Tools", tab "Connections": the TCP connections and UDP endpoints
//! with their processes. Design: `docs/tools.md#connections`.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputGroup, InputState};
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Div, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, uniform_list,
};
use netmorph_core::connections::connection_columns;
use netmorph_i18n::tr;
use netmorph_ui::ProtocolFilter;

use super::MainView;
use crate::gui::connections::ConnectionsResult;
use crate::gui::text_input::text_input;
use crate::gui::window_visibility;

/// Time between two readings while the tab is shown.
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

/// Height of a row of the list.
const ROW_HEIGHT: f32 = 28.;

/// Width of a column.
#[derive(Clone, Copy)]
enum Width {
    /// In pixels.
    Fixed(f32),
    /// Share of the room left.
    Share(f32),
}

/// Widths of the columns in the order of [`connection_columns`]. In the
/// smallest window a link-local IPv6 address with zone and port fits.
const COLUMN_WIDTHS: [Width; 6] = [
    Width::Share(1.),
    Width::Fixed(56.),
    Width::Fixed(64.),
    Width::Share(1.8),
    Width::Share(1.8),
    Width::Fixed(96.),
];

/// Creates the input field of the filter.
pub(super) fn filter_input(
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| {
        InputState::new(window, cx).placeholder(tr!("connections.filter-by-process-pid-address"))
    });
    let subscription = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            let text = input.read(cx).value();
            this.state.connections_mut().set_filter(&text);
            cx.notify();
        }
    });
    (input, subscription)
}

/// A cell of the list with the width of its column.
fn cell(column: usize, text: String) -> Div {
    let cell = div()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text);
    match COLUMN_WIDTHS[column] {
        Width::Fixed(width) => cell.flex_none().w(px(width)),
        Width::Share(share) => {
            let mut cell = cell.flex_1().min_w_0();
            cell.style().flex_grow = Some(share);
            cell
        }
    }
}

impl MainView {
    /// The tab "Connections" was entered: reads the connections now and
    /// then again and again until the tab is left. While the window is
    /// hidden nothing is read.
    pub(super) fn watch_connections(&mut self, cx: &mut Context<Self>) {
        if self.state.connections().wants_reading() {
            self.read_connections();
        }
        let window = self.window;
        // Replaces the task of an earlier visit, which ends with it.
        self.connections_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let visible = cx
                    .update_window(window, |_, window, _| window_visibility::is_visible(window))
                    .unwrap_or(false);
                let shown = this.update(cx, |this, _| {
                    let shown = this.state.shows_connections();
                    if shown && visible && this.state.connections().auto_refresh() {
                        this.read_connections();
                    }
                    shown
                });
                if !shown.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn read_connections(&self) {
        let _ = self.workers.connections.try_send(());
    }

    /// Takes the connections that were read.
    pub fn set_connections(&mut self, result: ConnectionsResult, cx: &mut Context<Self>) {
        self.state.connections_mut().loaded(result);
        if self.state.shows_connections() {
            cx.notify();
        }
    }

    pub(super) fn render_connections(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let connections = self.state.connections();
        let count = connections.rows().len();

        let protocol = connections.protocol();
        let protocols = TabBar::new("connections-protocol")
            .segmented()
            .small()
            .selected_index(
                ProtocolFilter::ALL
                    .iter()
                    .position(|&known| known == protocol)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if let Some(&protocol) = ProtocolFilter::ALL.get(*index) {
                    this.state.connections_mut().set_protocol(protocol);
                    cx.notify();
                }
            }))
            .children(ProtocolFilter::ALL.map(ProtocolFilter::label));
        let toolbar = h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(protocols)
            .child(
                div().flex_1().min_w_0().child(
                    InputGroup::new("connections-filter")
                        .small()
                        .input(text_input(&self.connections_filter)),
                ),
            )
            .child(
                Checkbox::new("connections-auto")
                    .label(tr!("connections.auto-refresh"))
                    .tooltip(tr!("connections.reads-the-connections-every-two"))
                    .checked(connections.auto_refresh())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.state.connections_mut().set_auto_refresh(*checked);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("connections-refresh")
                    .label(tr!("common.refresh"))
                    .on_click(cx.listener(|this, _, _, _| this.read_connections())),
            )
            .child(
                Button::new("connections-copy")
                    .label(tr!("common.copy"))
                    .icon(IconName::Copy)
                    .disabled(count == 0)
                    .tooltip(tr!("connections.copy-the-rows-shown-separated"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(text) = this.state.connections().copy_text() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    })),
            );

        let line = || {
            h_flex()
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_4()
                .gap_3()
                .items_center()
        };
        let header = line()
            .flex_none()
            .text_sm()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .children(
                connection_columns()
                    .iter()
                    .enumerate()
                    .map(|(column, title)| cell(column, (*title).to_owned())),
            );
        let entity = cx.entity();
        let list = uniform_list("connections", count, move |range, _, cx| {
            let rows = entity.read(cx).state.connections().rows();
            range
                .filter_map(|index| rows.get(index).map(|connection| (index, connection)))
                .map(|(index, connection)| {
                    let cells = connection.cells().into_iter().enumerate();
                    line().children(cells.map(|(column, text)| {
                        // A long name or address can be cut off.
                        let cut = matches!(COLUMN_WIDTHS[column], Width::Share(_));
                        let full = (cut && !text.is_empty()).then(|| text.clone());
                        // With the text in the ID, a tooltip closes when another
                        // row moves under the mouse.
                        let id = SharedString::from(format!("connection-{index}-{column}-{text}"));
                        cell(column, text).id(id).when_some(full, |cell, full| {
                            cell.tooltip(move |window, cx| {
                                Tooltip::new(full.clone()).build(window, cx)
                            })
                        })
                    }))
                })
                .collect()
        })
        .flex_1()
        .size_full();

        let status = div()
            .flex_none()
            .w_full()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .text_color(if connections.has_error() {
                theme.danger
            } else {
                theme.muted_foreground
            })
            .child(connections.status());

        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(toolbar)
            .child(header)
            .child(v_flex().flex_1().min_h_0().w_full().child(list))
            .child(status)
            .into_any_element()
    }
}
