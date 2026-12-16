// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Tools", tab "Console": the console with a form for `ping`, `tracert`, `nslookup`,
//! `netstat` and `ipconfig`, the command the form makes and the output of
//! the programs. Design: `docs/tools.md#console`.

use std::collections::HashMap;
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
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FontWeight, IntoElement,
    ParentElement as _, Styled as _, Subscription, UniformListScrollHandle, Window, div, px,
    uniform_list,
};
use netmorph_core::console::{
    Family, Ipconfig, Protocol, RecordType, TargetGroup, TargetKind, Tool, targets,
};
use netmorph_i18n::tr;
use netmorph_ui::{ConsoleField, ConsoleSwitch, LineKind};

use super::MainView;
use crate::gui::console::ConsoleReply;
use crate::gui::text_input::text_input;

/// Height of a line of the output.
const LINE_HEIGHT: f32 = 18.;

/// The output shows its end if it is at most this far away; the offset and
/// the end are rounded differently.
const END_TOLERANCE: f32 = 1.;

/// Width of the labels of the form.
const LABEL_WIDTH: f32 = 136.;

/// A field that takes the room left keeps this width; what follows it in
/// its line moves below it in a narrow window.
const MIN_FIELD_WIDTH: f32 = 240.;

/// The input fields of the console, one per field of its form.
pub(super) type ConsoleInputs = HashMap<ConsoleField, Entity<InputState>>;

/// Creates the input fields of the console. Typing changes the form, Enter
/// runs the command.
pub(super) fn inputs(
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> (ConsoleInputs, Vec<Subscription>) {
    let mut inputs = ConsoleInputs::new();
    let mut subscriptions = Vec::new();
    for field in ConsoleField::ALL {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(field.placeholder()));
        subscriptions.push(
            cx.subscribe(
                &input,
                move |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        this.state.console_mut().set_value(field, &text);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.run_console(cx),
                    _ => {}
                },
            ),
        );
        inputs.insert(field, input);
    }
    (inputs, subscriptions)
}

/// A number for the element ID of a field.
fn field_id(field: ConsoleField) -> usize {
    ConsoleField::ALL
        .iter()
        .position(|&known| known == field)
        .unwrap_or_default()
}

impl MainView {
    /// "Run": starts the command of the form.
    fn run_console(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.state.console_mut().start() {
            self.workers.console.stop.store(false, Ordering::Relaxed);
            if self.workers.console.runs.try_send(run).is_err() {
                self.state
                    .console_mut()
                    .ended(Err(tr!("console.the-thread-of-the-console").to_owned()));
            }
        }
        cx.notify();
    }

    /// "Stop": ends the running program.
    fn stop_console(&mut self, cx: &mut Context<Self>) {
        if self.state.console_mut().stop() {
            self.workers.console.stop.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// Takes what the thread of the console reports.
    pub fn console_reply(&mut self, reply: ConsoleReply, cx: &mut Context<Self>) {
        match reply {
            ConsoleReply::Output(lines) => self.state.console_mut().add_output(lines),
            ConsoleReply::Ended(result) => self.state.console_mut().ended(result),
        }
        cx.notify();
    }

    /// Puts a text into a field of the form, e.g. a chosen target.
    pub(super) fn set_console_value(
        &mut self,
        field: ConsoleField,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.console_mut().set_value(field, text);
        if let Some(input) = self.console_inputs.get(&field) {
            let text = text.to_owned();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        cx.notify();
    }

    fn change_console(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut netmorph_ui::Console),
    ) {
        change(self.state.console_mut());
        cx.notify();
    }

    /// "Clear": empties the output.
    fn clear_console(&mut self, cx: &mut Context<Self>) {
        // Without lines the list is not laid out, so the handle would keep
        // the position in the old output. A new one starts at the end.
        self.console_scroll = UniformListScrollHandle::new();
        self.change_console(cx, netmorph_ui::Console::clear);
    }

    /// Keeps the end of the output in sight unless the user scrolled away
    /// from it.
    ///
    /// Runs before the lines of this frame are laid out: the scroll handle
    /// still has the end of the last frame and what the user scrolled since.
    fn sync_console(&self) {
        let scroll = self.console_scroll.0.borrow().base_handle.clone();
        if scroll.max_offset().y + scroll.offset().y <= px(END_TOLERANCE) {
            self.console_scroll.scroll_to_bottom();
        }
    }

    pub(super) fn render_console(&self, cx: &mut Context<Self>) -> AnyElement {
        self.sync_console();
        let theme = cx.theme().clone();
        let console = self.state.console();
        let tool = console.tool();
        let running = console.running().is_some();

        let tools = TabBar::new("console-tool")
            .segmented()
            .small()
            .selected_index(
                Tool::ALL
                    .iter()
                    .position(|&known| known == tool)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if let Some(&tool) = Tool::ALL.get(*index) {
                    this.change_console(cx, |console| console.set_tool(tool));
                }
            }))
            .children(Tool::ALL.map(Tool::label));

        let header = h_flex()
            .w_full()
            .px_4()
            .py_2()
            .gap_4()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(tools);

        let switches: Vec<AnyElement> = ConsoleSwitch::of(tool)
            .iter()
            .map(|&switch| {
                Checkbox::new(("console-switch", switch as usize))
                    .label(switch.label())
                    .tooltip(format!("{} {}", tool.name(), switch.option()))
                    .checked(console.is_on(switch))
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        let on = *checked;
                        this.change_console(cx, |console| console.set_switch(switch, on));
                    }))
                    .into_any_element()
            })
            .collect();

        let mut rows: Vec<AnyElement> = Vec::new();
        match tool {
            Tool::Ping | Tool::Tracert => {
                let mut first = vec![self.console_with_menu(
                    ConsoleField::Target,
                    self.render_target_menu(ConsoleField::Target, false, cx),
                )];
                let numbers: &[ConsoleField] = if tool == Tool::Ping {
                    &[
                        ConsoleField::Count,
                        ConsoleField::Size,
                        ConsoleField::Timeout,
                    ]
                } else {
                    &[ConsoleField::Hops, ConsoleField::Timeout]
                };
                for &field in numbers {
                    first.push(
                        self.console_pair(field.label(tool), self.console_input(field, Some(96.))),
                    );
                }
                rows.push(self.console_row(ConsoleField::Target.label(tool), first));
                let family = TabBar::new("console-family")
                    .segmented()
                    .small()
                    .selected_index(
                        Family::ALL
                            .iter()
                            .position(|&known| known == console.family())
                            .unwrap_or_default(),
                    )
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        if let Some(&family) = Family::ALL.get(*index) {
                            this.change_console(cx, |console| console.set_family(family));
                        }
                    }))
                    .children(Family::ALL.map(Family::label));
                let mut second = vec![family.into_any_element()];
                second.extend(switches);
                rows.push(self.console_row(tr!("console.ip-version"), second));
            }
            Tool::Nslookup => {
                rows.push(self.console_row(
                    ConsoleField::Target.label(tool),
                    vec![
                        self.console_with_menu(
                            ConsoleField::Target,
                            self.render_target_menu(ConsoleField::Target, false, cx),
                        ),
                        self.console_pair(tr!("common.type"), self.render_record_menu(cx)),
                    ],
                ));
                rows.push(self.console_row(
                    ConsoleField::Server.label(tool),
                    vec![self.console_with_menu(
                        ConsoleField::Server,
                        self.render_target_menu(ConsoleField::Server, true, cx),
                    )],
                ));
            }
            Tool::Netstat => {
                rows.push(self.console_row(tr!("common.show"), switches));
                rows.push(
                    self.console_row(tr!("common.protocol"), vec![self.render_protocol_menu(cx)]),
                );
            }
            Tool::Ipconfig => {
                let modes = TabBar::new("console-ipconfig")
                    .segmented()
                    .small()
                    .selected_index(
                        Ipconfig::ALL
                            .iter()
                            .position(|&known| known == console.ipconfig())
                            .unwrap_or_default(),
                    )
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        if let Some(&mode) = Ipconfig::ALL.get(*index) {
                            this.change_console(cx, |console| console.set_ipconfig(mode));
                        }
                    }))
                    .children(Ipconfig::ALL.map(Ipconfig::label));
                rows.push(self.console_row(tr!("console.action"), vec![modes.into_any_element()]));
            }
        }
        let options = ConsoleField::Options(tool);
        rows.push(self.console_row(options.label(tool), vec![self.console_input(options, None)]));

        let preview = console.preview();
        let command = match &preview {
            Ok(line) => div()
                .font_family(theme.mono_font_family.clone())
                .child(format!("> {line}")),
            Err(problem) => div()
                .text_color(theme.muted_foreground)
                .child(problem.clone()),
        };
        let action = if running {
            Button::new("console-stop")
                .label(tr!("common.stop"))
                .danger()
                .disabled(console.is_stopping())
                .on_click(cx.listener(|this, _, _, cx| this.stop_console(cx)))
        } else {
            Button::new("console-run")
                .label(tr!("console.run"))
                .primary()
                .disabled(!console.can_run())
                .on_click(cx.listener(|this, _, _, cx| this.run_console(cx)))
        };
        let command_row = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                command
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis(),
            )
            .children(console.status().map(|status| {
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(status)
            }))
            .child(
                Button::new("console-copy")
                    .label(tr!("common.copy"))
                    .icon(IconName::Copy)
                    .disabled(console.line_count() == 0)
                    .tooltip(tr!("console.copy-the-output-as-text"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(text) = this.state.console().copy_text() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    })),
            )
            .child(
                Button::new("console-clear")
                    .label(tr!("console.clear"))
                    .disabled(console.line_count() == 0)
                    .tooltip(tr!("console.empty-the-output"))
                    .on_click(cx.listener(|this, _, _, cx| this.clear_console(cx))),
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

        let count = console.line_count();
        let entity = cx.entity();
        let colors = (
            theme.foreground,
            theme.info,
            theme.muted_foreground,
            theme.danger,
        );
        let lines = uniform_list("console-output", count, move |range, _, cx| {
            let console = entity.read(cx).state.console();
            range
                .map(|index| {
                    let (kind, text) = console
                        .line(index)
                        .map_or((LineKind::Output, String::new()), |line| {
                            (line.kind, line.text.clone())
                        });
                    let color = match kind {
                        LineKind::Output => colors.0,
                        LineKind::Command => colors.1,
                        LineKind::Note => colors.2,
                        LineKind::Error => colors.3,
                    };
                    div()
                        .w_full()
                        .h(px(LINE_HEIGHT))
                        .px_4()
                        .whitespace_nowrap()
                        .text_color(color)
                        .when(kind == LineKind::Command, |line| {
                            line.font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(text)
                })
                .collect()
        })
        .track_scroll(&self.console_scroll)
        .flex_1()
        .size_full()
        .py_2()
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .line_height(px(LINE_HEIGHT));

        let output = if count == 0 {
            div()
                .flex_1()
                .px_4()
                .py_3()
                .text_color(theme.muted_foreground)
                .child(tr!("console.the-output-of-the-commands"))
                .into_any_element()
        } else {
            lines.into_any_element()
        };

        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(header)
            .child(form)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(theme.sidebar)
                    .child(output),
            )
            .into_any_element()
    }

    /// A line of the form: its label and what belongs to it, which wraps
    /// in a narrow window.
    fn console_row(&self, label: &'static str, children: Vec<AnyElement>) -> AnyElement {
        h_flex()
            .w_full()
            .gap_3()
            .items_start()
            .child(
                div()
                    .flex_none()
                    .w(px(LABEL_WIDTH))
                    .py(px(2.))
                    .whitespace_nowrap()
                    .child(label),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_2()
                    .items_center()
                    .children(children),
            )
            .into_any_element()
    }

    /// A label within a line with what it names; they wrap together.
    fn console_pair(&self, label: &'static str, element: AnyElement) -> AnyElement {
        h_flex()
            .flex_none()
            .gap_2()
            .items_center()
            .child(div().flex_none().whitespace_nowrap().child(label))
            .child(element)
            .into_any_element()
    }

    /// A field that takes the room left, with the button of its menu.
    fn console_with_menu(&self, field: ConsoleField, menu: AnyElement) -> AnyElement {
        h_flex()
            .flex_1()
            .min_w(px(MIN_FIELD_WIDTH))
            .gap_2()
            .items_center()
            .child(self.console_input(field, None))
            .child(menu)
            .into_any_element()
    }

    /// The input of a field of the form, marked if its text cannot be
    /// used. Without a width it takes the room left.
    fn console_input(&self, field: ConsoleField, width: Option<f32>) -> AnyElement {
        let Some(input) = self.console_inputs.get(&field) else {
            return div().into_any_element();
        };
        let console = self.state.console();
        let group = InputGroup::new(("console-field", field_id(field)))
            .small()
            .input(text_input(input).disabled(!console.is_field_used(field)))
            .invalid(console.is_field_used(field) && console.field_error(field).is_some());
        match width {
            Some(width) => div().flex_none().w(px(width)).child(group),
            None => div().flex_1().min_w_0().child(group),
        }
        .into_any_element()
    }

    /// The button beside a field that offers targets: the ones that ran
    /// before and the addresses of the adapters, read when the menu opens.
    /// With `servers_only` it offers the DNS servers of the adapters.
    fn render_target_menu(
        &self,
        field: ConsoleField,
        servers_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let hidden = self.state.adapters().hidden().clone();
        let adapters = self.state.adapters().adapters().to_vec();
        let recent: Vec<String> = if servers_only {
            Vec::new()
        } else {
            self.state.console().recent_targets().to_vec()
        };
        Button::new(("console-targets", field_id(field)))
            .outline()
            .small()
            .icon(IconName::ChevronDown)
            .tooltip(if servers_only {
                tr!("console.take-a-dns-server-of")
            } else {
                tr!("console.take-an-address-of-an")
            })
            .dropdown_menu(move |menu, _, _| {
                let item = |label: String, text: String| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.set_console_value(field, &text, window, cx);
                        });
                    })
                };
                let mut menu = menu.scrollable(true).max_h(px(420.));
                let mut empty = true;
                if !recent.is_empty() {
                    empty = false;
                    menu = menu.label(tr!("console.used-before"));
                    for target in &recent {
                        menu = menu.item(item(target.clone(), target.clone()));
                    }
                }
                let groups: Vec<TargetGroup> = match netmorph_platform::addresses::read() {
                    Ok(addresses) => targets(&adapters, &hidden, &addresses),
                    Err(error) => {
                        return menu.item(
                            PopupMenuItem::new(tr!("common.cannot-read-the-addresses", error))
                                .disabled(true),
                        );
                    }
                };
                for group in groups {
                    let offered: Vec<_> = group
                        .targets
                        .iter()
                        .filter(|target| !servers_only || target.is(TargetKind::DnsServer))
                        .collect();
                    if offered.is_empty() {
                        continue;
                    }
                    if !empty {
                        menu = menu.separator();
                    }
                    empty = false;
                    menu = menu.label(group.adapter.clone());
                    for target in offered {
                        let label = if servers_only {
                            target.address.to_string()
                        } else {
                            target.label()
                        };
                        menu = menu.item(item(label, target.address.to_string()));
                    }
                }
                if empty {
                    menu = menu.item(
                        PopupMenuItem::new(if servers_only {
                            tr!("console.no-adapter-has-a-dns")
                        } else {
                            tr!("console.no-adapter-has-an-address")
                        })
                        .disabled(true),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// The choice of the record type of `nslookup`.
    fn render_record_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        fn addresses() -> &'static str {
            tr!("common.addresses")
        }
        let entity = cx.entity();
        let chosen = self.state.console().record();
        Button::new("console-record")
            .outline()
            .small()
            .label(chosen.map_or(addresses(), RecordType::label))
            .icon(IconName::ChevronDown)
            .tooltip(tr!("console.the-type-of-the-records"))
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, record: Option<RecordType>| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label)
                        .checked(record == chosen)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.change_console(cx, |console| console.set_record(record));
                            });
                        })
                };
                RecordType::ALL.iter().fold(
                    menu.item(item(addresses(), None)).separator(),
                    |menu, &kind| menu.item(item(kind.label(), Some(kind))),
                )
            })
            .into_any_element()
    }

    /// The choice of the protocol of `netstat`.
    fn render_protocol_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        fn every() -> &'static str {
            tr!("console.all-protocols")
        }
        let entity = cx.entity();
        let chosen = self.state.console().protocol();
        Button::new("console-protocol")
            .outline()
            .small()
            .label(chosen.map_or(every(), Protocol::label))
            .icon(IconName::ChevronDown)
            .tooltip("netstat -p")
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, protocol: Option<Protocol>| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label)
                        .checked(protocol == chosen)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.change_console(cx, |console| console.set_protocol(protocol));
                            });
                        })
                };
                Protocol::ALL
                    .iter()
                    .fold(menu.item(item(every(), None)).separator(), |menu, &kind| {
                        menu.item(item(kind.label(), Some(kind)))
                    })
            })
            .into_any_element()
    }
}
