// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Wi-Fi": the access points in range with search, order, notes of
//! the user, copying and export.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, ClipboardItem, Context, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use netmorph_core::wifi::{ExportFormat, MarkColor};
use netmorph_i18n::tr;
use netmorph_ui::{WifiColumn, WifiRow, WifiTab};

use super::MainView;
use crate::gui::text_input::text_input;
use crate::gui::wifi::{ScanRequest, WifiReply};

/// Page of the Windows settings with the location permission.
const LOCATION_SETTINGS: &str = "ms-settings:privacy-location";

/// How strongly the color of a marked line covers the background.
const MARK_OPACITY: f32 = 0.28;

/// Width of a column in logical pixels; the SSID with the description
/// below it takes the rest.
fn column_width(column: WifiColumn) -> Option<f32> {
    match column {
        WifiColumn::Ssid => None,
        WifiColumn::Bssid => Some(140.),
        WifiColumn::Signal => Some(152.),
        WifiColumn::Channel => Some(96.),
        WifiColumn::Standard => Some(136.),
        WifiColumn::Security => Some(240.),
    }
}

/// The SSID keeps this width when the form for a profile narrows the list;
/// the columns on the right are cut off then.
const SSID_MIN_WIDTH: f32 = 150.;

/// Width of the bar that shows the signal quality.
const SIGNAL_BAR_WIDTH: f32 = 28.;

/// The color of a mark for drawing.
fn mark_color(color: MarkColor) -> Hsla {
    let (red, green, blue) = color.rgb();
    Rgba {
        r: f32::from(red) / 255.,
        g: f32::from(green) / 255.,
        b: f32::from(blue) / 255.,
        a: 1.,
    }
    .into()
}

impl MainView {
    /// Starts a scan unless one is running.
    pub(super) fn scan_wifi(&mut self, cx: &mut Context<Self>) {
        if self.state.wifi_mut().start_scan() {
            let _ = self.workers.wifi.try_send(ScanRequest::Scan);
        }
        cx.notify();
    }

    /// Reads the access points again without a scan.
    pub(super) fn read_wifi(&mut self, _cx: &mut Context<Self>) {
        let _ = self.workers.wifi.try_send(ScanRequest::Read);
    }

    /// Takes what the scan thread reports.
    pub fn set_wifi(&mut self, reply: WifiReply, cx: &mut Context<Self>) {
        match reply {
            WifiReply::Known(result) => self.state.wifi_mut().set_known(result),
            WifiReply::Scanned(result) => self.state.wifi_mut().set_result(result),
            WifiReply::Read(result) => self.state.wifi_mut().set_reading(result),
        }
        cx.notify();
    }

    /// Saves the notes after a change, if there was one.
    fn save_wifi_notes(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            let result = match &self.notes_path {
                Some(path) => self
                    .state
                    .wifi()
                    .notes()
                    .save(path)
                    .map_err(|error| error.to_string()),
                None => Err(tr!("common.the-folder-for-user-data").to_owned()),
            };
            self.state.wifi_mut().notes_saved(result);
        }
        cx.notify();
    }

    pub(super) fn set_wifi_description(&mut self, text: &str, cx: &mut Context<Self>) {
        let changed = self.state.wifi_mut().set_description(text).is_some();
        self.save_wifi_notes(changed, cx);
    }

    fn set_wifi_color(&mut self, color: Option<MarkColor>, cx: &mut Context<Self>) {
        let changed = self.state.wifi_mut().set_color(color).is_some();
        self.save_wifi_notes(changed, cx);
    }

    /// Fills the description field when another access point is selected.
    pub(super) fn sync_wifi_description(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wifi = self.state.wifi();
        let selected = wifi
            .selected()
            .map(|access_point| (access_point.interface, access_point.bssid));
        if selected == self.wifi_described {
            return;
        }
        self.wifi_described = selected;
        let description = wifi
            .selected_note()
            .map(|(description, _)| description.to_owned())
            .unwrap_or_default();
        self.wifi_description_input
            .update(cx, |input, cx| input.set_value(description, window, cx));
    }

    fn copy_wifi(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.state.wifi().copy_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn export_wifi(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        if let Some((text, count)) = self.state.wifi().export_text(format) {
            let done = if count == 1 {
                tr!("wifi.exported-1-access-point").to_owned()
            } else {
                tr!("wifi.exported-access-points", count)
            };
            self.export_to_file(
                text,
                done,
                &format.default_file_name(),
                format.extension(),
                cx,
            );
        }
    }

    fn render_wifi_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let wifi = self.state.wifi();
        let has_rows = !wifi.rows().is_empty();
        let entity = cx.entity();
        h_flex()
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
                    .child(tr!("common.wi-fi")),
            )
            .child(self.render_wifi_tabs(cx))
            .child(
                div()
                    .w(px(240.))
                    .child(text_input(&self.wifi_search_input).small().cleanable(true)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(wifi.count_label()),
            )
            .child(div().flex_1())
            .child(
                Button::new("copy-wifi")
                    .label(tr!("common.copy"))
                    .icon(IconName::Copy)
                    .disabled(!has_rows)
                    .tooltip(if wifi.selected().is_some() {
                        tr!("wifi.copy-the-selected-access-point")
                    } else {
                        tr!("wifi.copy-the-access-points-shown")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.copy_wifi(cx))),
            )
            .child(
                Button::new("export-wifi")
                    .label(tr!("common.export"))
                    .icon(IconName::ChevronDown)
                    .disabled(!has_rows)
                    .dropdown_menu(move |menu, _, _| {
                        ExportFormat::ALL.iter().fold(menu, |menu, &format| {
                            let entity = entity.clone();
                            menu.item(
                                PopupMenuItem::new(format!(
                                    "{} (.{})…",
                                    format.label(),
                                    format.extension()
                                ))
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |this, cx| this.export_wifi(format, cx));
                                }),
                            )
                        })
                    }),
            )
            .child(
                Button::new("scan-wifi")
                    .primary()
                    .label(tr!("common.scan"))
                    .loading(wifi.is_scanning())
                    .on_click(cx.listener(|this, _, _, cx| this.scan_wifi(cx))),
            )
    }

    fn render_wifi_headings(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (sorted_by, descending) = self.state.wifi().sort();
        h_flex()
            .w_full()
            .px_4()
            .py_1()
            .gap_3()
            .items_center()
            .text_sm()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .children(
                WifiColumn::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, column)| {
                        let heading = h_flex()
                            .id(("wifi-heading", index))
                            .gap_1()
                            .items_center()
                            .cursor_pointer()
                            .hover(|heading| heading.text_color(theme.foreground))
                            .child(column.label())
                            .when(column == sorted_by, |heading| {
                                heading.child(
                                    Icon::new(if descending {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronUp
                                    })
                                    .xsmall(),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.wifi_mut().sort_by(column);
                                cx.notify();
                            }));
                        match column_width(column) {
                            Some(width) => heading.flex_none().w(px(width)),
                            None => heading.flex_1().min_w(px(SSID_MIN_WIDTH)).overflow_hidden(),
                        }
                    }),
            )
    }

    fn render_wifi_row(
        &self,
        index: usize,
        row: WifiRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let key = row.key;
        let cell = |column: WifiColumn, content: AnyElement| {
            let cell = div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(content);
            match column_width(column) {
                Some(width) => cell.flex_none().w(px(width)),
                None => cell.flex_1().min_w(px(SSID_MIN_WIDTH)),
            }
        };
        let text = |column: WifiColumn, text: String| cell(column, text.into_any_element());
        let signal_color = match row.quality {
            70.. => theme.success,
            40..70 => theme.warning,
            _ => theme.danger,
        };
        let connected = row.connected;
        let ssid = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .id(("wifi-connected", index))
                    .flex_none()
                    .size(px(8.))
                    .rounded_full()
                    .when(connected, |dot| {
                        dot.bg(theme.success).tooltip(|window, cx| {
                            Tooltip::new(tr!("wifi.connected-to-this-access-point"))
                                .build(window, cx)
                        })
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.ssid.clone()),
                    )
                    .when(!row.description.is_empty(), |name| {
                        name.child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(row.description.clone()),
                        )
                    }),
            );
        let signal = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .w(px(SIGNAL_BAR_WIDTH))
                    .h(px(6.))
                    .rounded_full()
                    .bg(theme.muted)
                    .child(
                        div()
                            .h_full()
                            .w(px(SIGNAL_BAR_WIDTH * f32::from(row.quality.min(100)) / 100.))
                            .rounded_full()
                            .bg(signal_color),
                    ),
            )
            .child(row.signal.clone());
        h_flex()
            .id(("wifi-row", index))
            .w_full()
            .px_4()
            .py_1()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .cursor_pointer()
            .when_some(row.color, |line, color| {
                line.bg(mark_color(color).opacity(MARK_OPACITY))
            })
            .when(row.selected, |line| {
                line.bg(match row.color {
                    Some(color) => mark_color(color).opacity(MARK_OPACITY + 0.15),
                    None => theme.accent,
                })
            })
            .when(!row.selected && row.color.is_none(), |line| {
                line.hover(|line| line.bg(theme.accent.opacity(0.5)))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    this.connect_access_point(key, cx);
                    return;
                }
                this.state.wifi_mut().select(key);
                cx.notify();
            }))
            .child(cell(WifiColumn::Ssid, ssid.into_any_element()))
            .child(text(WifiColumn::Bssid, row.bssid))
            .child(cell(WifiColumn::Signal, signal.into_any_element()))
            .child(text(WifiColumn::Channel, row.channel))
            .child(text(WifiColumn::Standard, row.standard))
            .child(text(WifiColumn::Security, row.security))
    }

    /// Bar below the list with the notes about the selected access point.
    fn render_wifi_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let wifi = self.state.wifi();
        let selected = wifi.selected()?;
        let (_, current) = wifi.selected_note()?;
        let theme = cx.theme().clone();
        let swatch = |index: usize, color: Option<MarkColor>, cx: &mut Context<Self>| {
            let chosen = color == current;
            div()
                .id(("wifi-color", index))
                .flex_none()
                .size(px(20.))
                .rounded_full()
                .cursor_pointer()
                .border_2()
                .border_color(if chosen {
                    theme.foreground
                } else {
                    theme.border
                })
                .when_some(color, |swatch, color| swatch.bg(mark_color(color)))
                .tooltip(move |window, cx| {
                    Tooltip::new(color.map_or(tr!("wifi.no-color"), MarkColor::name))
                        .build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_wifi_color(color, cx)))
        };
        let swatches: Vec<_> = std::iter::once(None)
            .chain(MarkColor::ALL.into_iter().map(Some))
            .enumerate()
            .map(|(index, color)| swatch(index, color, cx))
            .collect();
        Some(
            h_flex()
                .flex_none()
                .w_full()
                .px_4()
                .py_2()
                .gap_3()
                .items_center()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .child(
                    v_flex()
                        .flex_none()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(selected.ssid_text().to_owned()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(selected.bssid.to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_input(&self.wifi_description_input).small()),
                )
                .child(h_flex().flex_none().gap_1().children(swatches))
                .into_any_element(),
        )
    }

    /// The area: the view chosen, the form for a profile right of it and
    /// the bar with questions and results below.
    pub(super) fn render_wifi(&self, cx: &mut Context<Self>) -> AnyElement {
        let (toolbar, content) = match self.state.wifi_profiles().tab() {
            WifiTab::AccessPoints => (
                self.render_wifi_toolbar(cx).into_any_element(),
                self.render_access_points(cx),
            ),
            WifiTab::Profiles => (
                self.render_profiles_toolbar(cx).into_any_element(),
                self.render_wifi_profiles(cx),
            ),
        };
        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(toolbar)
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_start()
                    .child(content)
                    .children(self.render_wifi_form(cx)),
            )
            .children(self.render_wifi_notice(cx))
            .into_any_element()
    }

    fn render_access_points(&self, cx: &mut Context<Self>) -> AnyElement {
        let wifi = self.state.wifi();
        let rows: Vec<_> = wifi
            .rows()
            .into_iter()
            .enumerate()
            .map(|(index, row)| self.render_wifi_row(index, row, cx))
            .collect();
        let theme = cx.theme();
        let message = wifi.message().map(|text| {
            let color = if wifi.has_error() {
                theme.danger
            } else {
                theme.muted_foreground
            };
            v_flex()
                .px_4()
                .py_3()
                .gap_2()
                .items_start()
                .child(div().text_color(color).child(text))
                .when(wifi.offers_location_settings(), |message| {
                    message.child(
                        Button::new("wifi-location-settings")
                            .label(tr!("wifi.open-location-settings"))
                            .on_click(|_, _, cx| cx.open_url(LOCATION_SETTINGS)),
                    )
                })
        });
        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(self.render_wifi_headings(cx))
            .child(
                v_flex()
                    .id("wifi")
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .children(message),
            )
            .children(self.render_wifi_note(cx))
            .into_any_element()
    }
}
