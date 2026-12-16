// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Tools", tab "Network scanner": the form of a scan, the hosts with
//! filter and favorites, the actions of a host, the free addresses and the
//! vendor list. Design: `docs/tools.md#network-scanner`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::Ordering;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputGroup, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px, uniform_list,
};
use netmorph_core::console::Tool;
use netmorph_core::scanner::{TextFormat, subnets, wake_targets};
use netmorph_core::windows_pages::WindowsPage;
use netmorph_i18n::tr;
use netmorph_ui::{
    ScanMethod, ScannerField, ScannerView, ToolsTab, VendorList, windows_pages_label,
};

use super::MainView;
use crate::gui::scanner::{ScannerReply, VendorJob};
use crate::gui::text_input::text_input;

/// Height of a row of the list.
const ROW_HEIGHT: f32 = 28.;

/// Width of the labels of the form.
const LABEL_WIDTH: f32 = 136.;

/// Widths of the fixed columns.
const STAR_WIDTH: f32 = 28.;
const ADDRESS_WIDTH: f32 = 128.;
const MAC_WIDTH: f32 = 148.;
const PING_WIDTH: f32 = 64.;

/// Name the file dialog of an export suggests.
const EXPORT_NAME: &str = "hosts.csv";

/// The input fields of the scanner, one per field of its form.
pub(super) type ScannerInputs = HashMap<ScannerField, Entity<InputState>>;

/// Creates the input fields of the scanner. Typing changes the form, Enter
/// in the range or the timeout starts the scan.
pub(super) fn inputs(
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> (ScannerInputs, Vec<Subscription>) {
    let mut inputs = ScannerInputs::new();
    let mut subscriptions = Vec::new();
    for field in ScannerField::ALL {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(field.placeholder()));
        subscriptions.push(
            cx.subscribe(
                &input,
                move |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        this.state.scanner_mut().set_value(field, &text);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } if field != ScannerField::Filter => {
                        this.start_scan(cx);
                    }
                    _ => {}
                },
            ),
        );
        inputs.insert(field, input);
    }
    (inputs, subscriptions)
}

impl MainView {
    /// Shows a tab of the area "Tools".
    fn show_tools_tab(&mut self, tab: ToolsTab, cx: &mut Context<Self>) {
        if tab != self.state.tools_tab() {
            self.state.set_tools_tab(tab);
            self.tools_tab_entered(cx);
        }
        cx.notify();
    }

    /// A tab of the area "Tools" is shown, because it or the area was
    /// chosen: the scanner reads the vendor list the first time, the
    /// connection monitor starts reading.
    pub(super) fn tools_tab_entered(&mut self, cx: &mut Context<Self>) {
        match self.state.tools_tab() {
            ToolsTab::Console => {}
            ToolsTab::Scanner => {
                if self.state.scanner_mut().take_vendor_read() {
                    let _ = self.workers.scanner.vendors.try_send(VendorJob::Read);
                }
            }
            ToolsTab::Connections => self.watch_connections(cx),
        }
    }

    /// "Scan": starts the scan of the form.
    fn start_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.state.scanner_mut().start() {
            self.workers.scanner.stop.store(false, Ordering::Relaxed);
            if self.workers.scanner.scans.try_send(request).is_err() {
                self.state
                    .scanner_mut()
                    .ended(Err(tr!("scanner.the-thread-of-the-scanner").to_owned()));
            }
        }
        cx.notify();
    }

    /// "Stop": ends the running scan.
    fn stop_scan(&mut self, cx: &mut Context<Self>) {
        if self.state.scanner_mut().stop() {
            self.workers.scanner.stop.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// Takes what the threads of the scanner report.
    pub fn scanner_reply(&mut self, reply: ScannerReply, cx: &mut Context<Self>) {
        let scanner = self.state.scanner_mut();
        match reply {
            ScannerReply::Events(events) => {
                let mut favorites = None;
                for event in events {
                    favorites = scanner.add(event).or(favorites);
                }
                if let Some(favorites) = favorites {
                    self.save_favorites(favorites);
                }
            }
            ScannerReply::Ended(result) => scanner.ended(result),
            ScannerReply::VendorsRead(result) => scanner.vendors_read(result),
            ScannerReply::Downloaded(result) => scanner.downloaded(result),
        }
        cx.notify();
    }

    fn save_favorites(&mut self, favorites: Vec<netmorph_core::scanner::Favorite>) {
        if let Err(error) =
            self.change_preferences(|preferences| preferences.scanner_favorites = favorites)
        {
            self.state
                .scanner_mut()
                .set_notice(tr!("scanner.the-favorites-were-not-saved", error));
        }
    }

    fn toggle_favorite(&mut self, address: IpAddr, cx: &mut Context<Self>) {
        let favorites = self.state.scanner_mut().toggle_favorite(address);
        self.save_favorites(favorites);
        cx.notify();
    }

    /// Puts a text into a field of the form, e.g. a chosen subnet.
    fn set_scanner_value(
        &mut self,
        field: ScannerField,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.scanner_mut().set_value(field, text);
        if let Some(input) = self.scanner_inputs.get(&field) {
            let text = text.to_owned();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        cx.notify();
    }

    fn change_scanner(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut netmorph_ui::Scanner),
    ) {
        change(self.state.scanner_mut());
        cx.notify();
    }

    /// Opens the console with a program for an address.
    fn open_in_console(
        &mut self,
        tool: Tool,
        address: IpAddr,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = address.to_string();
        self.state.open_in_console(tool, &target);
        self.set_console_value(netmorph_ui::ConsoleField::Target, &target, window, cx);
    }

    /// Sends Wake-on-LAN to the MAC address of a row, to the broadcast
    /// addresses of all subnets.
    fn wake(&mut self, address: IpAddr, cx: &mut Context<Self>) {
        let Some(mac) = self.state.scanner().wake_mac(address) else {
            return;
        };
        let result = netmorph_platform::addresses::read().and_then(|addresses| {
            let targets = wake_targets(&addresses);
            netmorph_platform::scanner::wake(mac, &targets).map(|()| targets.len())
        });
        let notice = match result {
            Ok(1) => tr!("scanner.wake-on-lan-sent-through-1-address", mac),
            Ok(count) => tr!("scanner.wake-on-lan-sent", mac, count),
            Err(error) => tr!("scanner.wake-on-lan-was-not", error),
        };
        self.state.scanner_mut().set_notice(notice);
        cx.notify();
    }

    fn download_vendors(&mut self, cx: &mut Context<Self>) {
        if self.state.scanner_mut().start_download()
            && self
                .workers
                .scanner
                .vendors
                .try_send(VendorJob::Download)
                .is_err()
        {
            self.state
                .scanner_mut()
                .downloaded(Err(tr!("scanner.the-thread-of-the-vendor").to_owned()));
        }
        cx.notify();
    }

    fn export_hosts(&mut self, cx: &mut Context<Self>) {
        let scanner = self.state.scanner();
        let Some(text) = scanner.export(TextFormat::Csv) else {
            return;
        };
        let count = scanner.rows().len();
        let done = match count {
            1 => tr!("scanner.1-host-exported").to_owned(),
            count => tr!("scanner.hosts-exported", count),
        };
        self.export_to_file(text, done, EXPORT_NAME, "csv", cx);
    }

    /// The area "Tools": its tabs and the tab shown.
    pub(super) fn render_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let tab = self.state.tools_tab();
        let tabs = TabBar::new("tools-tabs")
            .underline()
            .px_2()
            .selected_index(
                ToolsTab::ALL
                    .iter()
                    .position(|&known| known == tab)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if let Some(&tab) = ToolsTab::ALL.get(*index) {
                    this.show_tools_tab(tab, cx);
                }
            }))
            .children(ToolsTab::ALL.map(ToolsTab::label))
            .suffix(self.render_windows_pages(cx));
        let content = match tab {
            ToolsTab::Console => self.render_console(cx),
            ToolsTab::Scanner => self.render_scanner(cx),
            ToolsTab::Connections => self.render_connections(cx),
        };
        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(tabs),
            )
            .child(content)
            .into_any_element()
    }

    /// The menu with the pages of the Windows settings.
    fn render_windows_pages(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        Button::new("windows-pages")
            .ghost()
            .small()
            .label(windows_pages_label())
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                WindowsPage::ALL.into_iter().fold(menu, |menu, page| {
                    let entity = entity.clone();
                    menu.item(PopupMenuItem::new(page.label()).on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.open_windows_page(page, cx));
                    }))
                })
            })
            .into_any_element()
    }

    /// Opens a page of the Windows settings; the status line reports an
    /// error.
    fn open_windows_page(&mut self, page: WindowsPage, cx: &mut Context<Self>) {
        let opened = crate::gui::open_windows_page(page, cx);
        cx.spawn(async move |this, cx| {
            if let Err(text) = opened.await {
                let _ = this.update(cx, |view, cx| {
                    view.state.windows_page_failed(text);
                    view.flush(cx);
                });
            }
        })
        .detach();
    }

    fn render_scanner(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let scanner = self.state.scanner();
        let running = scanner.is_running();
        let method = scanner.method();

        let methods = TabBar::new("scanner-method")
            .segmented()
            .small()
            .selected_index(
                ScanMethod::ALL
                    .iter()
                    .position(|&known| known == method)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if let Some(&method) = ScanMethod::ALL.get(*index) {
                    this.change_scanner(cx, |scanner| scanner.set_method(method));
                }
            }))
            .children(ScanMethod::ALL.map(ScanMethod::label));

        let mut rows = vec![self.scanner_row(tr!("common.scan"), vec![methods.into_any_element()])];
        if method == ScanMethod::Range {
            rows.push(self.scanner_row(
                tr!("scanner.range"),
                vec![
                    h_flex()
                        .flex_1()
                        .min_w(px(240.))
                        .gap_2()
                        .items_center()
                        .child(self.scanner_input(ScannerField::Range, None))
                        .child(self.render_subnet_menu(cx))
                        .into_any_element(),
                ],
            ));
        }
        rows.push(self.scanner_row(
            tr!("scanner.options"),
            vec![
                h_flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .child(div().whitespace_nowrap().child(tr!("common.timeout")))
                    .child(self.scanner_input(ScannerField::Timeout, Some(96.)))
                    .into_any_element(),
                Checkbox::new("scanner-names")
                    .label(tr!("scanner.look-up-names"))
                    .checked(scanner.names())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        let on = *checked;
                        this.change_scanner(cx, |scanner| scanner.set_names(on));
                    }))
                    .into_any_element(),
                Checkbox::new("scanner-shares")
                    .label(tr!("scanner.read-shares"))
                    .tooltip(tr!("scanner.asks-every-host-with-file"))
                    .checked(scanner.shares())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        let on = *checked;
                        this.change_scanner(cx, |scanner| scanner.set_shares(on));
                    }))
                    .into_any_element(),
            ],
        ));

        let status = match (scanner.status(), scanner.problem()) {
            (_, Some(problem)) if !running => {
                div().text_color(theme.muted_foreground).child(problem)
            }
            (Some(status), _) => div().child(status),
            (None, _) => div()
                .text_color(theme.muted_foreground)
                .child(tr!("scanner.ready-to-scan")),
        };
        let action = if running {
            Button::new("scanner-stop")
                .label(tr!("common.stop"))
                .danger()
                .disabled(scanner.is_stopping())
                .on_click(cx.listener(|this, _, _, cx| this.stop_scan(cx)))
        } else {
            Button::new("scanner-start")
                .label(tr!("common.scan"))
                .primary()
                .disabled(!scanner.can_start())
                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx)))
        };
        let command_row = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                status
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis(),
            )
            .child(action);

        let form = v_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_3()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .children(rows)
            .child(command_row);

        let view = scanner.view();
        let views = TabBar::new("scanner-view")
            .segmented()
            .small()
            .selected_index(
                ScannerView::ALL
                    .iter()
                    .position(|&known| known == view)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if let Some(&view) = ScannerView::ALL.get(*index) {
                    this.change_scanner(cx, |scanner| scanner.set_view(view));
                }
            }))
            .children(ScannerView::ALL.map(ScannerView::label));
        let toolbar = h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(views)
            .when(view == ScannerView::Hosts, |toolbar| {
                toolbar
                    .child(self.scanner_input(ScannerField::Filter, None))
                    .child(
                        Checkbox::new("scanner-favorites")
                            .label(tr!("scanner.favorites"))
                            .tooltip(tr!("scanner.only-the-favorites-also-those"))
                            .checked(scanner.favorites_only())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let on = *checked;
                                this.change_scanner(cx, |scanner| {
                                    scanner.set_favorites_only(on);
                                });
                            })),
                    )
                    .child(
                        Button::new("scanner-copy")
                            .label(tr!("common.copy"))
                            .icon(IconName::Copy)
                            .disabled(scanner.rows().is_empty())
                            .tooltip(tr!("scanner.copy-the-hosts-shown-separated"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(text) = this.state.scanner().export(TextFormat::Tabs) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                            })),
                    )
                    .child(
                        Button::new("scanner-export")
                            .label(tr!("common.export-dialog"))
                            .disabled(scanner.rows().is_empty())
                            .tooltip(tr!("scanner.save-the-hosts-shown-as"))
                            .on_click(cx.listener(|this, _, _, cx| this.export_hosts(cx))),
                    )
            })
            .when(view == ScannerView::Free, |toolbar| {
                toolbar.child(div().flex_1()).child(
                    Button::new("scanner-copy-free")
                        .label(tr!("common.copy"))
                        .icon(IconName::Copy)
                        .disabled(scanner.free_text().is_none())
                        .tooltip(tr!("scanner.copy-the-free-ranges-one"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(text) = this.state.scanner().free_text() {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                        })),
                )
            });

        let list = match view {
            ScannerView::Hosts => self.render_hosts(cx),
            ScannerView::Free => self.render_free(cx),
        };

        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(form)
            .child(toolbar)
            .child(list)
            .when(view == ScannerView::Hosts, |area| {
                area.children(self.render_host_actions(cx))
            })
            .child(self.render_vendor_line(cx))
            .into_any_element()
    }

    /// A line of the form: its label and what belongs to it.
    fn scanner_row(&self, label: &'static str, children: Vec<AnyElement>) -> AnyElement {
        h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .w(px(LABEL_WIDTH))
                    .whitespace_nowrap()
                    .child(label),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x_4()
                    .gap_y_2()
                    .items_center()
                    .children(children),
            )
            .into_any_element()
    }

    /// The input of a field, marked if its text cannot be used. Without a
    /// width it takes the room left.
    fn scanner_input(&self, field: ScannerField, width: Option<f32>) -> AnyElement {
        let Some(input) = self.scanner_inputs.get(&field) else {
            return div().into_any_element();
        };
        let scanner = self.state.scanner();
        let group = InputGroup::new(("scanner-field", field as usize))
            .small()
            .input(
                text_input(input).disabled(scanner.is_running() && field != ScannerField::Filter),
            )
            .invalid(scanner.field_error(field).is_some());
        match width {
            Some(width) => div().flex_none().w(px(width)).child(group),
            None => div().flex_1().min_w_0().child(group),
        }
        .into_any_element()
    }

    /// The button beside the range that offers the subnets of the
    /// adapters, read when the menu opens.
    fn render_subnet_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let hidden = self.state.adapters().hidden().clone();
        let adapters = self.state.adapters().adapters().to_vec();
        Button::new("scanner-subnets")
            .outline()
            .small()
            .icon(IconName::ChevronDown)
            .disabled(self.state.scanner().is_running())
            .tooltip(tr!("scanner.take-the-subnet-of-an"))
            .dropdown_menu(move |menu, _, _| {
                let offered = match netmorph_platform::addresses::read() {
                    Ok(addresses) => subnets(&adapters, &hidden, &addresses),
                    Err(error) => {
                        return menu.item(
                            PopupMenuItem::new(tr!("common.cannot-read-the-addresses", error))
                                .disabled(true),
                        );
                    }
                };
                if offered.is_empty() {
                    return menu.item(
                        PopupMenuItem::new(tr!("scanner.no-connected-adapter-has-an"))
                            .disabled(true),
                    );
                }
                offered.into_iter().fold(menu, |menu, subnet| {
                    let entity = entity.clone();
                    let text = subnet.text();
                    let label = tr!(
                        "scanner.subnet-of-adapter",
                        text,
                        adapter = subnet.adapter,
                        count = subnet.range.len()
                    );
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.set_scanner_value(ScannerField::Range, &text, window, cx);
                        });
                    }))
                })
            })
            .into_any_element()
    }

    /// The hosts with a header line.
    fn render_hosts(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let scanner = self.state.scanner();
        let rows = scanner.rows();
        let count = rows.len();
        if count == 0 {
            let text = if scanner.favorites_only() && scanner.favorites().is_empty() {
                tr!("scanner.no-favorites-yet-select-a")
            } else if scanner.is_running() {
                tr!("scanner.no-host-has-answered-yet")
            } else if scanner.status().is_some() {
                tr!("scanner.no-host-to-show")
            } else {
                tr!("scanner.the-hosts-that-answer-appear")
            };
            return div()
                .flex_1()
                .px_4()
                .py_3()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element();
        }
        let header = h_flex()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_4()
            .gap_3()
            .items_center()
            .text_sm()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().w(px(STAR_WIDTH)))
            .child(
                div()
                    .flex_none()
                    .w(px(ADDRESS_WIDTH))
                    .child(tr!("common.address")),
            )
            .child(div().flex_1().min_w_0().child(tr!("common.name")))
            .child(
                div()
                    .flex_none()
                    .w(px(MAC_WIDTH))
                    .child(tr!("common.mac-address")),
            )
            .child(div().flex_1().min_w_0().child(tr!("scanner.vendor")))
            .child(
                div()
                    .flex_none()
                    .w(px(PING_WIDTH))
                    .child(tr!("common.ping")),
            )
            .child(div().flex_1().min_w_0().child(tr!("scanner.shares")));
        let entity = cx.entity();
        let selected = scanner.selected();
        let colors = (theme.accent, theme.muted_foreground, theme.warning);
        let list = uniform_list("scanner-hosts", count, move |range, _, cx| {
            let rows = entity.read(cx).state.scanner().rows();
            range
                .filter_map(|index| rows.get(index).cloned().map(|row| (index, row)))
                .map(|(index, row)| {
                    let address = row.host.address;
                    let cell = |text: String| {
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(text)
                    };
                    let is_selected = selected == Some(address);
                    h_flex()
                        .id(("scanner-host", index))
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .px_4()
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .when(is_selected, |line| line.bg(colors.0))
                        .when(!is_selected, |line| {
                            line.hover(|line| line.bg(colors.0.opacity(0.5)))
                        })
                        .when(!row.online, |line| line.text_color(colors.1))
                        .on_click({
                            let entity = entity.clone();
                            move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.change_scanner(cx, |scanner| scanner.select(address));
                                });
                            }
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(px(STAR_WIDTH))
                                .text_color(colors.2)
                                .when(row.favorite, |star| star.child("★")),
                        )
                        .child(cell(address.to_string()).flex_none().w(px(ADDRESS_WIDTH)))
                        .child(
                            cell(row.host.name.clone().unwrap_or_default())
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(
                            cell(row.host.mac.map(|mac| mac.to_string()).unwrap_or_default())
                                .flex_none()
                                .w(px(MAC_WIDTH)),
                        )
                        .child(
                            cell(row.vendor.clone().unwrap_or_default())
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(
                            cell(match (row.online, row.host.response_ms) {
                                (false, _) => tr!("scanner.offline").to_owned(),
                                (true, Some(ms)) => format!("{ms} ms"),
                                (true, None) => "–".to_owned(),
                            })
                            .flex_none()
                            .w(px(PING_WIDTH)),
                        )
                        .child(cell(row.shares_text()).flex_1().min_w_0())
                })
                .collect()
        })
        .flex_1()
        .size_full();
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(header)
            .child(list)
            .into_any_element()
    }

    /// The bar with the actions of the selected host.
    fn render_host_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let scanner = self.state.scanner();
        let notice = scanner.notice().map(str::to_owned);
        let row = scanner.selected_row();
        if row.is_none() && notice.is_none() {
            return None;
        }
        let mut bar = h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .flex_wrap()
            .border_t_1()
            .border_color(theme.border);
        if let Some(row) = row {
            let address = row.host.address;
            let title = match &row.host.name {
                Some(name) => format!("{address}  {name}"),
                None => address.to_string(),
            };
            let console = |id: &'static str, label: &'static str, tool: Tool| {
                Button::new(id)
                    .small()
                    .label(label)
                    .tooltip(tr!("scanner.in-the-console", tool = tool.name(), address))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_in_console(tool, address, window, cx);
                    }))
            };
            bar = bar
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(div().flex_1())
                .child(console("scanner-ping", tr!("common.ping"), Tool::Ping))
                .child(console(
                    "scanner-tracert",
                    tr!("scanner.trace-route"),
                    Tool::Tracert,
                ))
                .child(console(
                    "scanner-nslookup",
                    tr!("scanner.look-up"),
                    Tool::Nslookup,
                ))
                .child(
                    Button::new("scanner-wake")
                        .small()
                        .label(tr!("scanner.wake-up"))
                        .disabled(row.host.mac.is_none())
                        .tooltip(if row.host.mac.is_some() {
                            tr!("scanner.send-wake-on-lan-to")
                        } else {
                            tr!("scanner.wake-on-lan-needs-the")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.wake(address, cx))),
                )
                .child(
                    Button::new("scanner-favorite")
                        .small()
                        .label(if row.favorite {
                            tr!("scanner.remove-favorite")
                        } else {
                            tr!("scanner.mark-as-favorite")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_favorite(address, cx);
                        })),
                )
                .child(
                    Button::new("scanner-copy-address")
                        .small()
                        .icon(IconName::Copy)
                        .tooltip(tr!("scanner.copy-the-address"))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(address.to_string()));
                        }),
                );
        }
        if let Some(notice) = notice {
            bar = bar.child(
                div()
                    .w_full()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(notice),
            );
        }
        Some(bar.into_any_element())
    }

    /// The free addresses of the range scanned last.
    fn render_free(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let scanner = self.state.scanner();
        let mut list = v_flex()
            .id("scanner-free")
            .flex_1()
            .min_h_0()
            .w_full()
            .px_4()
            .py_3()
            .gap_1()
            .overflow_y_scroll()
            .child(
                div()
                    .pb_2()
                    .text_color(theme.muted_foreground)
                    .child(scanner.free_status()),
            );
        if let Some((free, count)) = scanner.free() {
            list = list.child(div().font_weight(FontWeight::SEMIBOLD).child(match count {
                1 => tr!("scanner.1-free-address").to_owned(),
                count => tr!("scanner.count-free-addresses", count),
            }));
            for range in free {
                let size = range.len();
                list = list.child(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .w(px(260.))
                                .font_family(theme.mono_font_family.clone())
                                .child(range.to_string()),
                        )
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(if size == 1 {
                                    tr!("scanner.1-address").to_owned()
                                } else {
                                    tr!("scanner.count-addresses", size)
                                }),
                        ),
                );
            }
        }
        list.into_any_element()
    }

    /// The line about the vendor list with the button to load it.
    fn render_vendor_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let scanner = self.state.scanner();
        let loaded = matches!(scanner.vendors(), VendorList::Loaded(_));
        h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.muted_foreground)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(scanner.vendor_status()),
            )
            .child(
                Button::new("scanner-vendors")
                    .small()
                    .icon(IconName::Download)
                    .label(if loaded {
                        tr!("scanner.update-vendor-list")
                    } else {
                        tr!("scanner.load-vendor-list")
                    })
                    .disabled(scanner.is_downloading())
                    .tooltip(tr!(
                        "scanner.downloads-the-list-of-the",
                        vendor_list_url = netmorph_core::oui::VENDOR_LIST_URL
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.download_vendors(cx))),
            )
            .into_any_element()
    }
}
