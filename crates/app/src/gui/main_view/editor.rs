// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Editor of the selected profile: head with name, "Save" and "Activate",
//! a tab per subprofile, which can be dragged to another place, and in the
//! tab shown the name and switch of the subprofile, the adapter row, the
//! cards of IPv4 and of IPv6 and the rows of "Further settings". Settings
//! with more than one field open in a side panel at the right of the editor.
//! The rows and panels of the settings of the driver are in `driver.rs`.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputGroup;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use netmorph_core::adapter_state::AdapterAction;
use netmorph_core::netbios::NetbiosMode;
use netmorph_core::script::ScriptTime;
use netmorph_core::setting::SettingIssue;
use netmorph_i18n::tr;
use netmorph_ui::{
    AdapterOption, AdapterSetting, Field, IpFamily, IpForm, MatchKind, Panel, PasteTarget,
    ProfileEditor, RowKey, RowList, TcpipField, TcpipForm, TcpipSetting, adapter_match,
    adapter_options,
};

use super::{InputKey, MainView};
use crate::gui::text_input::{text_area, text_input};

/// Every text field of the further TCP/IP settings with its text and
/// placeholder.
pub(super) fn tcpip_fields(form: &TcpipForm) -> Vec<(InputKey, String, &'static str)> {
    form.text_fields()
        .into_iter()
        .map(|(field, text)| {
            let placeholder = match field {
                TcpipField::DnsSuffix => "plant.example",
                TcpipField::InterfaceMetric => tr!("common.automatic-lower"),
                TcpipField::RouteMetric(_) => tr!("common.auto"),
                TcpipField::PrimaryDnsSuffix => tr!("common.none"),
                TcpipField::DnsSearchList => tr!("editor.from-the-suffixes"),
                TcpipField::RouteDestination(_) => "10.10.0.0/16",
                TcpipField::RouteGateway(_) => tr!("editor.on-link"),
                TcpipField::HostsAddress(_) => tr!("editor.ip-address"),
                TcpipField::HostsNames(_) => tr!("editor.names-separated-by-spaces"),
                TcpipField::HostsComment(_) => "",
                TcpipField::DriveLetter(_) => "Z",
                TcpipField::DrivePath(_) => r"\\server\share",
                TcpipField::DriveUser(_) => tr!("editor.user-name-optional"),
                TcpipField::ProxyScript => "http://proxy.example/proxy.pac",
                TcpipField::ProxyAddress | TcpipField::WinhttpAddress => "proxy.example",
                TcpipField::ProxyPort | TcpipField::WinhttpPort => "8080",
                TcpipField::ProxyExceptions | TcpipField::WinhttpExceptions => {
                    "*.plant.example; 10.*"
                }
                TcpipField::Run(field) => super::run::placeholder(field),
            };
            (InputKey::Tcpip(field), text.to_owned(), placeholder)
        })
        .collect()
}

/// Width of the names in the rows of "Further settings", in logical
/// pixels, so that the content of all rows starts at the same place.
pub(super) const FURTHER_LABEL_WIDTH: f32 = 220.;

/// Narrowest content of a row of "Further settings"; below it the content
/// goes to a line of its own.
pub(super) const FURTHER_CONTENT_MIN_WIDTH: f32 = 200.;

/// Width of the side panel, in logical pixels: half the editor, within
/// these bounds, so that the cards on its left keep their minimum width in a
/// small window.
const PANEL_MIN_WIDTH: f32 = 440.;
const PANEL_MAX_WIDTH: f32 = 560.;

/// Width of the area bar and the profile column left of the editor.
const LEFT_OF_EDITOR: f32 = 56. + super::profiles::PROFILE_COLUMN_WIDTH;

/// Every field of the form with its family, text and placeholder, also
/// those of an automatic part, so that their input fields keep what was
/// typed.
pub(super) fn form_fields(form: &IpForm) -> Vec<((IpFamily, Field), String, &'static str)> {
    let family = form.family();
    let ipv4 = family == IpFamily::V4;
    let mut fields = Vec::new();
    let mut push = |field: Field, text: &str, placeholder: &'static str| {
        fields.push(((family, field), text.to_owned(), placeholder));
    };
    for row in form.addresses() {
        push(
            Field::Address(row.key),
            &row.address,
            if ipv4 { "192.168.0.10" } else { "fd00::10" },
        );
        push(
            Field::Prefix(row.key),
            &row.prefix,
            if ipv4 {
                tr!("editor.24-or-255-255-255")
            } else {
                "64"
            },
        );
    }
    for row in form.gateways() {
        push(
            Field::Gateway(row.key),
            &row.address,
            if ipv4 { "192.168.0.1" } else { "fe80::1" },
        );
        push(
            Field::Metric(row.key),
            &row.metric,
            tr!("common.automatic-lower"),
        );
    }
    for row in form.dns_servers() {
        push(
            Field::DnsServer(row.key),
            &row.address,
            if ipv4 { "192.168.0.1" } else { "fd00::1" },
        );
    }
    for row in form.wins_servers() {
        push(Field::WinsServer(row.key), &row.address, "192.168.0.5");
    }
    fields
}

/// Window width, in logical pixels, from which "Unsaved changes" fits next
/// to the profile name.
const HINT_MIN_WINDOW_WIDTH: f32 = 900.;

/// A number that tells the families apart, for the IDs of their elements.
fn family_id(family: IpFamily) -> usize {
    match family {
        IpFamily::V4 => 0,
        IpFamily::V6 => 1,
    }
}

/// A tab being dragged, and the view that follows the pointer.
#[derive(Clone)]
struct DraggedTab {
    index: usize,
    label: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .opacity(0.85)
            .child(self.label.clone())
    }
}

/// What the context menu of a tab does.
#[derive(Debug, Clone, Copy)]
enum TabAction {
    Rename,
    CopySettings,
    PasteSettings,
    MoveLeft,
    MoveRight,
    Remove,
}

impl MainView {
    pub(super) fn change_editor(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ProfileEditor),
    ) {
        if let Some(editor) = self.state.editor_mut() {
            change(editor);
        }
        // Opening a side panel of the driver reads the driver.
        self.flush(cx);
    }

    fn tab_action(&mut self, index: usize, action: TabAction, cx: &mut Context<Self>) {
        match action {
            TabAction::Rename => self.state.rename_subprofile(index),
            TabAction::CopySettings => {
                self.state.select_tab(index);
                self.state.copy_tab_settings();
            }
            TabAction::PasteSettings => {
                self.state.select_tab(index);
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.state.paste(&text, PasteTarget::Tab);
                }
            }
            TabAction::MoveLeft => {
                if let Some(to) = index.checked_sub(1) {
                    self.state.move_subprofile(index, to);
                }
            }
            TabAction::MoveRight => self.state.move_subprofile(index, index + 1),
            TabAction::Remove => self.state.remove_subprofile(index),
        }
        self.flush(cx);
    }

    /// A setting with its context menu: copy it, paste copied settings into
    /// the tab.
    fn with_setting_menu(
        &self,
        id: impl Into<ElementId>,
        kind: &'static str,
        label: &'static str,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        div()
            .id(id)
            .w_full()
            .child(row)
            .context_menu(move |menu, _, _| {
                let copy = entity.clone();
                let paste = entity.clone();
                menu.item(
                    PopupMenuItem::new(tr!("editor.copy-setting", label)).on_click(
                        move |_, _, cx| {
                            copy.update(cx, |this, cx| {
                                this.state.copy_setting(kind);
                                this.flush(cx);
                            });
                        },
                    ),
                )
                .item(
                    PopupMenuItem::new(tr!("editor.paste-settings")).on_click(move |_, _, cx| {
                        paste.update(cx, |this, cx| {
                            if let Some(text) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                this.state.paste(&text, PasteTarget::Tab);
                            }
                            this.flush(cx);
                        });
                    }),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_editor(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(editor) = self.state.editor() else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(if !self.state.profiles().is_loaded() {
                    tr!("editor.the-profiles-are-read-from")
                } else if !self.state.profiles().has_profiles() {
                    tr!("editor.add-a-profile-with-profile")
                } else {
                    tr!("editor.select-a-profile")
                })
                .into_any_element();
        };
        if let Some(profile) = self.state.read_only_profile() {
            return self.render_read_only(&profile, cx);
        }
        let panel = editor.panel().map(|panel| {
            let editor_width = f32::from(window.viewport_size().width) - LEFT_OF_EDITOR;
            let width = (editor_width / 2.).clamp(PANEL_MIN_WIDTH, PANEL_MAX_WIDTH);
            self.render_panel(editor, panel, width, cx)
        });
        let content = v_flex()
            .id("editor")
            .flex_1()
            .min_w_0()
            .h_full()
            .p_4()
            .gap_4()
            .overflow_y_scroll()
            .child(self.render_subprofile_row(editor, cx))
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .when(!editor.subprofile_applies(), |content| content.opacity(0.5))
                    .child(self.render_adapter_row(editor, cx))
                    .child(self.with_setting_menu(
                        "setting-ipv4",
                        "ipv4",
                        tr!("editor.ipv4-and-dns"),
                        self.render_ip(editor, IpFamily::V4, cx),
                        cx,
                    ))
                    .child(self.with_setting_menu(
                        "setting-ipv6",
                        "ipv6",
                        tr!("editor.ipv6-and-dns"),
                        self.render_ip(editor, IpFamily::V6, cx),
                        cx,
                    ))
                    .child(self.render_further_settings(editor, cx)),
            );
        // The side panel stands next to the content, below head and tabs,
        // so that it hides nothing.
        v_flex()
            .size_full()
            .child(self.render_head(editor, window, cx))
            .children(self.render_profile_note(cx))
            .child(self.render_tabs(editor, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_start()
                    .child(content)
                    .children(panel),
            )
            .into_any_element()
    }

    fn render_head(
        &self,
        editor: &ProfileEditor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let automation_button = self.render_automation_button(editor, cx);
        let theme = cx.theme();
        // A narrow window has no room for the hint next to the name; "Discard"
        // and an enabled "Save" still show the changes there.
        let show_hint = window.viewport_size().width >= px(HINT_MIN_WINDOW_WIDTH);
        let name_error = self.state.name_error();
        let problem = self.state.problem();
        let dirty = self.state.is_dirty();
        let save_tooltip = match (&problem, dirty) {
            (Some(problem), true) => problem.clone(),
            (_, false) => tr!("editor.no-changes").to_owned(),
            (None, true) => tr!("editor.save-the-changes").to_owned(),
        };
        let activate_tooltip = if self.state.activation().is_some() {
            tr!("editor.an-activation-is-running").to_owned()
        } else if dirty && let Some(problem) = &problem {
            problem.clone()
        } else {
            tr!("common.activate-profile", name = editor.saved().name)
        };
        h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_3()
            .gap_3()
            .items_start()
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .w(px(320.))
                    .min_w(px(160.))
                    .gap_1()
                    .child(
                        InputGroup::new("profile-name")
                            .input(text_input(&self.name_input))
                            .invalid(name_error.is_some()),
                    )
                    .children(
                        name_error
                            .map(|error| div().text_xs().text_color(theme.danger).child(error)),
                    )
                    .child(text_area(&self.note_input).small())
                    .child(automation_button),
            )
            .children((dirty && show_hint).then(|| {
                div()
                    .flex_none()
                    .pt_2()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(tr!("common.unsaved-changes"))
            }))
            .child(div().flex_1())
            .children(dirty.then(|| {
                Button::new("discard")
                    .ghost()
                    .label(tr!("common.discard"))
                    .tooltip(tr!("editor.drop-the-changes"))
                    .disabled(self.state.is_saving())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.discard();
                        this.flush(cx);
                    }))
            }))
            .child(
                Button::new("save")
                    .icon(IconName::Save)
                    .label(tr!("common.save"))
                    .loading(self.state.is_saving())
                    .disabled(!self.state.can_save())
                    .tooltip(save_tooltip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.save();
                        this.flush(cx);
                    })),
            )
            .child(
                Button::new("activate")
                    .primary()
                    .icon(IconName::Play)
                    .label(tr!("common.activate"))
                    .loading(self.state.activation().is_some())
                    .disabled(!self.state.can_activate())
                    .tooltip(activate_tooltip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.request_activate();
                        this.flush(cx);
                    })),
            )
            .into_any_element()
    }

    fn render_tabs(&self, editor: &ProfileEditor, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let adapters = self.state.adapters();
        let entity = cx.entity();
        let count = editor.tab_count();
        let tabs = editor
            .tab_labels()
            .into_iter()
            .enumerate()
            .map(|(index, label)| {
                let connected = adapter_match(
                    editor.adapter_of(index),
                    adapters.adapters(),
                    adapters.is_loaded(),
                )
                .and_then(|matched| matched.connected);
                let dot = match connected {
                    Some(true) => theme.success,
                    Some(false) => theme.muted_foreground,
                    None => theme.muted_foreground.opacity(0.4),
                };
                let label = SharedString::from(if label.trim().is_empty() {
                    tr!("editor.no-name").to_owned()
                } else {
                    label.to_owned()
                });
                let menu_entity = entity.clone();
                let drop_entity = entity.clone();
                let content = h_flex()
                    .id(("subprofile-tab", index))
                    .gap_2()
                    .items_center()
                    .when(!editor.subprofile_applies_of(index), |content| {
                        content.opacity(0.5)
                    })
                    .child(div().size(px(8.)).rounded_full().bg(dot))
                    .child(label.clone())
                    .context_menu(move |menu, _, _| {
                        let item = |text: &str, action: TabAction| {
                            let entity = menu_entity.clone();
                            PopupMenuItem::new(text.to_owned()).on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| this.tab_action(index, action, cx));
                            })
                        };
                        menu.item(item(tr!("common.rename"), TabAction::Rename))
                            .separator()
                            .item(item(tr!("editor.copy-settings"), TabAction::CopySettings))
                            .item(item(tr!("editor.paste-settings"), TabAction::PasteSettings))
                            .separator()
                            .item(
                                item(tr!("editor.move-left"), TabAction::MoveLeft)
                                    .disabled(index == 0),
                            )
                            .item(
                                item(tr!("editor.move-right"), TabAction::MoveRight)
                                    .disabled(index + 1 >= count),
                            )
                            .separator()
                            .item(item(tr!("common.remove"), TabAction::Remove).danger())
                    });
                Tab::new()
                    .child(content)
                    .on_drag(DraggedTab { index, label }, |drag, _, _, cx| {
                        cx.stop_propagation();
                        let drag = drag.clone();
                        cx.new(|_| drag)
                    })
                    .drag_over::<DraggedTab>(|style, _, _, cx| {
                        style.bg(cx.theme().tokens.drop_target)
                    })
                    .on_drop(move |drag: &DraggedTab, _, cx| {
                        let from = drag.index;
                        drop_entity.update(cx, |this, cx| {
                            this.state.move_subprofile(from, index);
                            this.flush(cx);
                        });
                    })
            })
            .collect::<Vec<_>>();
        TabBar::new("subprofiles")
            .underline()
            .px_2()
            .selected_index(editor.selected_tab())
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.state.select_tab(*index);
                cx.notify();
            }))
            .children(tabs)
            .suffix(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(self.render_add_subprofile(cx))
                    .child(self.render_read_current(cx)),
            )
            .into_any_element()
    }

    /// "+" with an empty subprofile or one per adapter.
    fn render_add_subprofile(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        Button::new("add-subprofile")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .tooltip(tr!("editor.add-a-subprofile"))
            .dropdown_menu(move |menu, _, _| {
                let add = entity.clone();
                let per_adapter = entity.clone();
                menu.item(PopupMenuItem::new(tr!("editor.empty-subprofile")).on_click(
                    move |_, _, cx| {
                        add.update(cx, |this, cx| {
                            this.state.add_subprofile();
                            this.flush(cx);
                        });
                    },
                ))
                .item(
                    PopupMenuItem::new(tr!("editor.one-per-lan-and-wlan")).on_click(
                        move |_, _, cx| {
                            per_adapter.update(cx, |this, cx| {
                                this.state.add_subprofiles_per_adapter();
                                this.flush(cx);
                            });
                        },
                    ),
                )
            })
    }

    /// Name, switch and "Remove" of the subprofile shown.
    fn render_subprofile_row(&self, editor: &ProfileEditor, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let name_error = editor.subprofile_name_error();
        let applies = editor.subprofile_applies();
        let index = editor.selected_tab();
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_2()
                    .items_center()
                    .child(div().w(px(64.)).child(tr!("common.name")))
                    .child(
                        div().w(px(240.)).child(
                            InputGroup::new("subprofile-name")
                                .input(text_input(&self.subprofile_input))
                                .invalid(name_error.is_some()),
                        ),
                    )
                    .child(
                        Switch::new("apply-subprofile")
                            .checked(applies)
                            .accessibility_label(tr!("editor.apply-subprofile"))
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let checked = *checked;
                                this.change_editor(cx, |editor| {
                                    editor.set_subprofile_apply(checked);
                                });
                            })),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(if applies {
                                tr!("editor.subprofile-applied-on-activation")
                            } else {
                                tr!("editor.subprofile-skipped-kept-in-the")
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("remove-subprofile")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .label(tr!("editor.remove-subprofile"))
                            .tooltip(tr!("editor.remove-this-subprofile-discard-brings"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab_action(index, TabAction::Remove, cx);
                            })),
                    ),
            )
            .children(name_error.map(|error| {
                div()
                    .pl(px(76.))
                    .text_xs()
                    .text_color(theme.danger)
                    .child(error.to_string())
            }))
            .into_any_element()
    }

    /// "Read current settings" of the tab shown.
    fn render_read_current(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let capturing = self.state.is_capturing();
        Button::new("read-current")
            .ghost()
            .small()
            .icon(IconName::Download)
            .label(tr!("editor.read-current-settings"))
            .loading(capturing)
            .disabled(capturing)
            .tooltip(tr!("editor.take-the-current-tcp-ip"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.read_current();
                this.flush(cx);
            }))
    }

    fn render_adapter_row(&self, editor: &ProfileEditor, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let adapters = self.state.adapters();
        let (options, selected) =
            adapter_options(adapters.adapters(), adapters.hidden(), editor.adapter());
        let matched = adapter_match(editor.adapter(), adapters.adapters(), adapters.is_loaded());
        let current_label = options[selected].label.clone();
        let entity = cx.entity();
        let choice = Button::new("adapter")
            .outline()
            .label(current_label)
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                options
                    .iter()
                    .enumerate()
                    .fold(menu, |menu, (index, option)| {
                        let AdapterOption { label, reference } = option.clone();
                        let entity = entity.clone();
                        menu.item(
                            PopupMenuItem::new(label)
                                .checked(index == selected)
                                .on_click(move |_, _, cx| {
                                    let reference = reference.clone();
                                    entity.update(cx, |this, cx| {
                                        this.change_editor(cx, |editor| {
                                            editor.set_adapter(reference);
                                        });
                                    });
                                }),
                        )
                    })
            });
        // Wraps instead of running out of a narrow window.
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_x_3()
            .gap_y_2()
            .items_center()
            .child(div().w(px(64.)).child(tr!("common.adapter")))
            .child(choice)
            .children(matched.map(|matched| {
                let color = match matched.kind {
                    MatchKind::Info => theme.muted_foreground,
                    MatchKind::Warning => theme.warning,
                };
                div().text_sm().text_color(color).child(matched.text)
            }))
            .into_any_element()
    }

    /// Switch, title and cards of one family with the errors and warnings of
    /// its setting below.
    fn render_ip(
        &self,
        editor: &ProfileEditor,
        family: IpFamily,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let form = editor.form(family);
        let apply = form.apply();
        let errors: Vec<String> = form
            .issues()
            .into_iter()
            .filter(|issue| issue.is_error())
            .map(|issue| issue.message)
            .collect();
        let warnings = editor.warnings(family);
        let messages = errors
            .into_iter()
            .map(|text| (text, theme.danger))
            .chain(warnings.into_iter().map(|text| (text, theme.warning)))
            .map(|(text, color)| div().text_sm().text_color(color).child(text));

        let header = h_flex()
            .flex_wrap()
            .gap_x_3()
            .gap_y_1()
            .items_center()
            .child(
                Switch::new(("apply-ip", family_id(family)))
                    .checked(apply)
                    .accessibility_label(tr!("editor.apply-and-dns", family))
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        let checked = *checked;
                        this.change_editor(cx, |editor| {
                            editor.form_mut(family).set_apply(checked);
                        });
                    })),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("editor.and-dns", family)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if apply {
                        tr!("editor.applied-on-activation")
                    } else {
                        tr!("editor.not-applied-kept-in-the")
                    }),
            );

        // The cards go below each other in a narrow window.
        let cards = h_flex()
            .w_full()
            .flex_wrap()
            .gap_4()
            .items_start()
            .when(!apply, |cards| cards.opacity(0.5))
            .child(self.render_address_card(form, cx))
            .child(self.render_dns_card(form, cx));

        v_flex()
            .w_full()
            .gap_3()
            .child(header)
            .child(cards)
            .children(messages)
            .into_any_element()
    }

    /// The setting kinds besides IPv4 and IPv6, one row each with switch,
    /// name and content, one below the other over the whole width.
    fn render_further_settings(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let header = h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("editor.further-settings")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!(
                        "editor.of-applied",
                        applied = editor.further_settings_applied(),
                        total = ProfileEditor::FURTHER_SETTINGS
                    )),
            );
        let rows = v_flex()
            .w_full()
            .gap_2()
            .child(self.with_setting_menu(
                "setting-adapter-state",
                "adapter-state",
                tr!("common.adapter-state"),
                self.render_adapter_state_row(editor, cx),
                cx,
            ))
            .children(AdapterSetting::ALL.into_iter().map(|setting| {
                let row = self.render_adapter_setting_row(editor, setting, cx);
                self.with_setting_menu(
                    SharedString::from(format!("setting-{}", setting.kind_name())),
                    setting.kind_name(),
                    setting.label(),
                    row,
                    cx,
                )
            }))
            .children(TcpipSetting::ALL.into_iter().map(|setting| {
                let row = self.render_tcpip_row(editor, setting, cx);
                self.with_setting_menu(
                    SharedString::from(format!("setting-{}", setting.kind_name())),
                    setting.kind_name(),
                    setting.label(),
                    row,
                    cx,
                )
            }));
        v_flex()
            .w_full()
            .gap_3()
            .child(header)
            .child(rows)
            .into_any_element()
    }

    fn render_adapter_state_row(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let apply = editor.adapter_state_applies();
        let action = editor.adapter_action();
        let entity = cx.entity();
        let choice = Button::new("adapter-action")
            .outline()
            .small()
            .label(action.to_string())
            .icon(IconName::ChevronDown)
            .tooltip(tr!("editor.enable-or-disable-the-adapter"))
            .dropdown_menu(move |menu, _, _| {
                AdapterAction::ALL.iter().fold(menu, |menu, &option| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(option.to_string())
                            .checked(option == action)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.change_editor(cx, |editor| {
                                        editor.set_adapter_action(option);
                                    });
                                });
                            }),
                    )
                })
            });
        h_flex()
            .w_full()
            .flex_wrap()
            .px_3()
            .py_2()
            .gap_x_3()
            .gap_y_2()
            .items_center()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(
                Switch::new("apply-adapter-state")
                    .checked(apply)
                    .accessibility_label(tr!("editor.apply-adapter-state"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        let checked = *checked;
                        this.change_editor(cx, |editor| editor.set_adapter_state_apply(checked));
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(FURTHER_LABEL_WIDTH))
                    .child(tr!("common.adapter-state")),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(FURTHER_CONTENT_MIN_WIDTH))
                    .when(!apply, |choice| choice.opacity(0.5))
                    .child(choice),
            )
            .into_any_element()
    }

    /// Row of a further TCP/IP setting: switch, name, a mark for settings of
    /// the whole computer and the content, or a summary that opens the side
    /// panel. Errors and warnings of the setting go below.
    fn render_tcpip_row(
        &self,
        editor: &ProfileEditor,
        setting: TcpipSetting,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let form = editor.tcpip();
        let apply = form.applies(setting);
        let row_id = tcpip_setting_id(setting);
        let content: AnyElement = match setting {
            TcpipSetting::Netbios => self.render_netbios_choice(form.netbios(), cx),
            TcpipSetting::DefaultPrinter => self.render_printer_choice(form.default_printer(), cx),
            TcpipSetting::InterfaceMetric => {
                self.tcpip_field_input(form, TcpipField::InterfaceMetric, Some(110.))
            }
            TcpipSetting::PrimaryDnsSuffix => {
                self.tcpip_field_input(form, TcpipField::PrimaryDnsSuffix, Some(200.))
            }
            TcpipSetting::DnsSearchList => {
                self.tcpip_field_input(form, TcpipField::DnsSearchList, Some(200.))
            }
            TcpipSetting::DnsSuffix
            | TcpipSetting::Routes
            | TcpipSetting::Hosts
            | TcpipSetting::NetworkDrives
            | TcpipSetting::Proxy
            | TcpipSetting::WinhttpProxy
            | TcpipSetting::ScriptBefore
            | TcpipSetting::StopPrograms
            | TcpipSetting::StartPrograms
            | TcpipSetting::ScriptAfter => {
                let open = editor.panel() == Some(Panel::Tcpip(setting));
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(form.summary(setting)),
                    )
                    .child(
                        Button::new(("open-panel", row_id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronRight)
                            .selected(open)
                            .tooltip(if open {
                                tr!("common.close-the-details")
                            } else {
                                tr!("common.edit-the-details")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_editor(cx, |editor| {
                                    editor.toggle_panel(Panel::Tcpip(setting));
                                });
                            })),
                    )
                    .into_any_element()
            }
        };
        let messages = issue_messages(form.issues(setting), &theme);
        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_2()
                    .items_center()
                    .child(
                        Switch::new(("apply-tcpip", row_id))
                            .checked(apply)
                            .accessibility_label(tr!("common.apply", setting))
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                let checked = *checked;
                                this.change_editor(cx, |editor| {
                                    editor.tcpip_mut().set_apply(setting, checked);
                                });
                            })),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .w(px(FURTHER_LABEL_WIDTH))
                            .gap_2()
                            .items_center()
                            .child(setting.label())
                            .children(setting.mark().map(|mark| {
                                div()
                                    .px_1()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(mark)
                            })),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(FURTHER_CONTENT_MIN_WIDTH))
                            .when(!apply, |content| content.opacity(0.5))
                            .child(content),
                    ),
            )
            .children(messages)
            .into_any_element()
    }

    fn render_netbios_choice(&self, mode: NetbiosMode, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        Button::new("netbios-mode")
            .outline()
            .small()
            .label(mode.to_string())
            .icon(IconName::ChevronDown)
            .tooltip(tr!("editor.netbios-over-tcp-ip-of"))
            .dropdown_menu(move |menu, _, _| {
                NetbiosMode::ALL.iter().fold(menu, |menu, &option| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(option.to_string())
                            .checked(option == mode)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.change_editor(cx, |editor| {
                                        editor.tcpip_mut().set_netbios(option);
                                    });
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    /// The input of a text field of the further TCP/IP settings, marked if
    /// its text cannot be read.
    pub(super) fn tcpip_field_input(
        &self,
        form: &TcpipForm,
        field: TcpipField,
        width: Option<f32>,
    ) -> AnyElement {
        let Some(input) = self.tcpip_input(field) else {
            return div().into_any_element();
        };
        let group = InputGroup::new(("tcpip-field", tcpip_field_id(field)))
            .small()
            .input(text_input(input))
            .invalid(form.field_error(field).is_some());
        match width {
            Some(width) => div().flex_none().w(px(width)).child(group),
            None => div().flex_1().min_w_0().child(group),
        }
        .into_any_element()
    }

    /// The side panel of a setting with more than one field, at the right
    /// of the editor. Adapter, tabs and cards stay visible on its left.
    fn render_panel(
        &self,
        editor: &ProfileEditor,
        panel: Panel,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let apply = match panel {
            Panel::Tcpip(setting) => editor.tcpip().applies(setting),
            Panel::Adapter(setting) => editor.adapter_form().applies(setting),
            Panel::Automation => editor.automation().apply(),
        };
        // The automation belongs to the profile, not to the tab shown.
        let several = editor.tab_count() > 1 && panel != Panel::Automation;
        let title = if several {
            format!("{} – {}", panel.label(), editor.subprofile_name().trim())
        } else {
            panel.label().to_owned()
        };
        let (body, messages): (Vec<AnyElement>, Vec<AnyElement>) = match panel {
            Panel::Tcpip(setting) => {
                let form = editor.tcpip();
                let body = match setting {
                    TcpipSetting::DnsSuffix => self.render_dns_suffix_panel(form, cx),
                    TcpipSetting::Routes => self.render_routes_panel(form, cx),
                    TcpipSetting::Hosts => self.render_hosts_panel(form, cx),
                    TcpipSetting::NetworkDrives => self.render_drives_panel(form, cx),
                    TcpipSetting::Proxy => self.render_proxy_panel(form, cx),
                    TcpipSetting::WinhttpProxy => self.render_winhttp_panel(form, cx),
                    TcpipSetting::ScriptBefore => {
                        self.render_script_panel(form, ScriptTime::Before, cx)
                    }
                    TcpipSetting::ScriptAfter => {
                        self.render_script_panel(form, ScriptTime::After, cx)
                    }
                    TcpipSetting::StopPrograms => self.render_stop_programs_panel(form, cx),
                    TcpipSetting::StartPrograms => self.render_start_programs_panel(form, cx),
                    _ => Vec::new(),
                };
                let messages = if form.to_kind(setting).is_ok() {
                    issue_messages(form.issues(setting), &theme)
                } else {
                    // The field that cannot be read is marked at its row.
                    Vec::new()
                };
                (body, messages)
            }
            Panel::Adapter(setting) => {
                let form = editor.adapter_form();
                let body = match setting {
                    AdapterSetting::DriverProperties => self.render_driver_panel(editor, cx),
                    AdapterSetting::Bindings => self.render_bindings_panel(editor, cx),
                    _ => Vec::new(),
                };
                let messages = if form.to_kind(setting).is_ok() {
                    issue_messages(form.issues(setting), &theme)
                } else {
                    Vec::new()
                };
                (body, messages)
            }
            Panel::Automation => (self.render_automation_panel(editor, cx), Vec::new()),
        };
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
                Switch::new("apply-panel")
                    .checked(apply)
                    .accessibility_label(tr!("editor.apply", panel = panel.label()))
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        let checked = *checked;
                        this.change_editor(cx, |editor| match panel {
                            Panel::Tcpip(setting) => {
                                editor.tcpip_mut().set_apply(setting, checked);
                            }
                            Panel::Adapter(setting) => {
                                editor.adapter_form_mut().set_apply(setting, checked);
                            }
                            Panel::Automation => editor.set_automation_apply(checked),
                        });
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                Button::new("close-panel")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(tr!("common.close"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_editor(cx, ProfileEditor::close_panel);
                    })),
            );
        v_flex()
            .id("side-panel")
            .flex_none()
            .h_full()
            .w(px(width))
            .bg(theme.background)
            .border_l_1()
            .border_color(theme.border)
            .child(header)
            .child(
                v_flex()
                    .id("side-panel-content")
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .gap_3()
                    .overflow_y_scroll()
                    .when(!apply, |content| content.opacity(0.5))
                    .children(body)
                    .children(messages),
            )
            .into_any_element()
    }

    fn render_dns_suffix_panel(&self, form: &TcpipForm, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let register = form.register_addresses();
        vec![
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .child(tr!("editor.dns-suffix-of-this-connection")),
                )
                .child(self.tcpip_field_input(form, TcpipField::DnsSuffix, None))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!("editor.empty-removes-the-suffix-one")),
                )
                .into_any_element(),
            Checkbox::new("register-addresses")
                .label(tr!("editor.register-the-addresses-of-this"))
                .checked(register)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    let checked = *checked;
                    this.change_editor(cx, |editor| {
                        editor.tcpip_mut().set_register_addresses(checked);
                    });
                }))
                .into_any_element(),
            div()
                .pl_6()
                .when(!register, |content| content.opacity(0.5))
                .child(
                    Checkbox::new("use-suffix")
                        .label(tr!("editor.use-the-suffix-of-this"))
                        .checked(form.use_suffix_when_registering())
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let checked = *checked;
                            this.change_editor(cx, |editor| {
                                editor.tcpip_mut().set_use_suffix_when_registering(checked);
                            });
                        })),
                )
                .into_any_element(),
        ]
    }

    fn render_routes_panel(&self, form: &TcpipForm, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr!("editor.routes-of-the-adapter-on"))
                .into_any_element(),
        ];
        if !form.routes().is_empty() {
            body.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().flex_1().min_w_0().child(tr!("editor.destination")))
                    .child(div().flex_1().min_w_0().child(tr!("common.gateway")))
                    .child(div().flex_none().w(px(52.)).child(tr!("common.metric")))
                    .child(div().flex_none().w(px(64.)).child(tr!("editor.persistent")))
                    .child(div().flex_none().w(px(24.)))
                    .into_any_element(),
            );
        }
        for row in form.routes() {
            let key = row.key;
            let errors: Vec<String> = [
                TcpipField::RouteDestination(key),
                TcpipField::RouteGateway(key),
                TcpipField::RouteMetric(key),
            ]
            .into_iter()
            .filter_map(|field| form.field_error(field))
            .collect();
            let field_key = usize::try_from(key).unwrap_or_default();
            body.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(self.tcpip_field_input(
                                form,
                                TcpipField::RouteDestination(key),
                                None,
                            ))
                            .child(self.tcpip_field_input(
                                form,
                                TcpipField::RouteGateway(key),
                                None,
                            ))
                            .child(self.tcpip_field_input(
                                form,
                                TcpipField::RouteMetric(key),
                                Some(52.),
                            ))
                            .child(
                                h_flex().flex_none().w(px(64.)).overflow_hidden().child(
                                    Checkbox::new(("route-persistent", field_key))
                                        .checked(row.persistent)
                                        .tooltip(tr!("editor.keep-the-route-after-a"))
                                        .accessibility_label(tr!("editor.persistent"))
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                let checked = *checked;
                                                this.change_editor(cx, |editor| {
                                                    editor
                                                        .tcpip_mut()
                                                        .set_route_persistent(key, checked);
                                                });
                                            },
                                        )),
                                ),
                            )
                            .child(
                                div().flex_none().child(
                                    Button::new(("remove-route", field_key))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .tooltip(tr!("common.remove"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.change_editor(cx, |editor| {
                                                editor.tcpip_mut().remove_route(key);
                                            });
                                        })),
                                ),
                            ),
                    )
                    .children(
                        errors
                            .into_iter()
                            .map(|error| div().text_xs().text_color(theme.danger).child(error)),
                    )
                    .into_any_element(),
            );
        }
        body.push(
            h_flex()
                .child(
                    Button::new("add-route")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label(tr!("editor.route"))
                        .disabled(!form.can_add_route())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_editor(cx, |editor| {
                                editor.tcpip_mut().add_route();
                            });
                        })),
                )
                .into_any_element(),
        );
        body
    }

    fn render_hosts_panel(&self, form: &TcpipForm, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr!("editor.entries-of-the-hosts-file"))
                .into_any_element(),
        ];
        if !form.hosts().is_empty() {
            body.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().flex_none().w(px(130.)).child(tr!("common.address")))
                    .child(div().flex_1().min_w_0().child(tr!("editor.names")))
                    .child(div().flex_none().w(px(100.)).child(tr!("editor.comment")))
                    .child(div().flex_none().w(px(24.)))
                    .into_any_element(),
            );
        }
        for row in form.hosts() {
            let key = row.key;
            let errors: Vec<String> = [
                TcpipField::HostsAddress(key),
                TcpipField::HostsNames(key),
                TcpipField::HostsComment(key),
            ]
            .into_iter()
            .filter_map(|field| form.field_error(field))
            .collect();
            let field_key = usize::try_from(key).unwrap_or_default();
            body.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(self.tcpip_field_input(
                                form,
                                TcpipField::HostsAddress(key),
                                Some(130.),
                            ))
                            .child(self.tcpip_field_input(form, TcpipField::HostsNames(key), None))
                            .child(self.tcpip_field_input(
                                form,
                                TcpipField::HostsComment(key),
                                Some(100.),
                            ))
                            .child(
                                div().flex_none().child(
                                    Button::new(("remove-hosts-entry", field_key))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .tooltip(tr!("common.remove"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.change_editor(cx, |editor| {
                                                editor.tcpip_mut().remove_hosts_entry(key);
                                            });
                                        })),
                                ),
                            ),
                    )
                    .children(
                        errors
                            .into_iter()
                            .map(|error| div().text_xs().text_color(theme.danger).child(error)),
                    )
                    .into_any_element(),
            );
        }
        body.push(
            h_flex()
                .child(
                    Button::new("add-hosts-entry")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label(tr!("editor.entry"))
                        .disabled(!form.can_add_hosts_entry())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_editor(cx, |editor| {
                                editor.tcpip_mut().add_hosts_entry();
                            });
                        })),
                )
                .into_any_element(),
        );
        body
    }

    fn card(&self, title: &'static str, cx: &mut Context<Self>) -> gpui_kit::Div {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_w(px(300.))
            .p_3()
            .gap_2()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
    }

    /// Automatic or static, as a segmented control.
    fn mode_switch(
        &self,
        id: &'static str,
        form: &IpForm,
        labels: [&'static str; 2],
        is_static: bool,
        set: fn(&mut IpForm, bool),
        cx: &mut Context<Self>,
    ) -> TabBar {
        let family = form.family();
        TabBar::new((id, family_id(family)))
            .segmented()
            .small()
            .selected_index(usize::from(is_static))
            .on_click(cx.listener(move |this, index: &usize, _, cx| {
                let is_static = *index == 1;
                this.change_editor(cx, |editor| set(editor.form_mut(family), is_static));
            }))
            .children(labels)
    }

    fn render_address_card(&self, form: &IpForm, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (labels, automatic_text) = match form.family() {
            IpFamily::V4 => (
                ["DHCP", tr!("editor.static")],
                tr!("editor.address-and-gateway-from-a"),
            ),
            IpFamily::V6 => (
                [tr!("common.automatic"), tr!("editor.static")],
                tr!("editor.addresses-and-gateways-from-router"),
            ),
        };
        let card = self
            .card(tr!("common.addresses"), cx)
            .child(self.mode_switch(
                "address-mode",
                form,
                labels,
                form.static_addresses(),
                IpForm::set_static_addresses,
                cx,
            ));
        if !form.static_addresses() {
            return card
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(automatic_text),
                )
                .into_any_element();
        }
        let prefix_width = match form.family() {
            IpFamily::V4 => 150.,
            IpFamily::V6 => 70.,
        };
        let addresses: Vec<AnyElement> = form
            .addresses()
            .iter()
            .map(|row| {
                self.render_row(
                    form,
                    RowList::Addresses,
                    row.key,
                    &[
                        (Field::Address(row.key), None),
                        (Field::Prefix(row.key), Some(prefix_width)),
                    ],
                    cx,
                )
            })
            .collect();
        let gateways: Vec<AnyElement> = form
            .gateways()
            .iter()
            .map(|row| {
                self.render_row(
                    form,
                    RowList::Gateways,
                    row.key,
                    &[
                        (Field::Gateway(row.key), None),
                        (Field::Metric(row.key), Some(110.)),
                    ],
                    cx,
                )
            })
            .collect();
        card.children(addresses)
            .child(self.add_button(
                "add-address",
                tr!("common.address"),
                RowList::Addresses,
                form,
                cx,
            ))
            .child(self.subtitle(tr!("editor.gateways"), cx))
            .children(gateways)
            .child(self.add_button(
                "add-gateway",
                tr!("common.gateway"),
                RowList::Gateways,
                form,
                cx,
            ))
            .into_any_element()
    }

    fn render_dns_card(&self, form: &IpForm, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut card = self
            .card(tr!("editor.dns-servers"), cx)
            .child(self.mode_switch(
                "dns-mode",
                form,
                [tr!("common.automatic"), tr!("common.manual")],
                form.static_dns(),
                IpForm::set_static_dns,
                cx,
            ));
        if form.static_dns() {
            let servers: Vec<AnyElement> = form
                .dns_servers()
                .iter()
                .map(|row| {
                    self.render_row(
                        form,
                        RowList::DnsServers,
                        row.key,
                        &[(Field::DnsServer(row.key), None)],
                        cx,
                    )
                })
                .collect();
            card = card.children(servers).child(self.add_button(
                "add-dns",
                tr!("common.dns-server"),
                RowList::DnsServers,
                form,
                cx,
            ));
        } else {
            card = card.child(div().text_sm().text_color(theme.muted_foreground).child(
                match form.family() {
                    IpFamily::V4 => tr!("editor.dns-servers-from-a-dhcp"),
                    IpFamily::V6 => tr!("editor.dns-servers-from-router-advertisements"),
                },
            ));
        }
        if !form.has_wins() {
            return card.into_any_element();
        }
        let wins: Vec<AnyElement> = form
            .wins_servers()
            .iter()
            .map(|row| {
                self.render_row(
                    form,
                    RowList::WinsServers,
                    row.key,
                    &[(Field::WinsServer(row.key), None)],
                    cx,
                )
            })
            .collect();
        card.child(self.subtitle(tr!("editor.wins-servers"), cx))
            .children(wins)
            .child(self.add_button(
                "add-wins",
                tr!("common.wins-server"),
                RowList::WinsServers,
                form,
                cx,
            ))
            .into_any_element()
    }

    fn subtitle(&self, text: &'static str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .pt_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(text)
            .into_any_element()
    }

    fn add_button(
        &self,
        id: &'static str,
        label: &'static str,
        list: RowList,
        form: &IpForm,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let family = form.family();
        h_flex()
            .child(
                Button::new((id, family_id(family)))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .label(label)
                    .disabled(!form.can_add(list))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_editor(cx, |editor| {
                            editor.form_mut(family).add_row(list);
                        });
                    })),
            )
            .into_any_element()
    }

    /// One row of a list: its fields side by side, a button to remove it and
    /// the errors of its fields below.
    fn render_row(
        &self,
        form: &IpForm,
        list: RowList,
        key: RowKey,
        fields: &[(Field, Option<f32>)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let family = form.family();
        let errors: Vec<String> = fields
            .iter()
            .filter_map(|(field, _)| form.error(*field))
            .map(|error| error.message)
            .collect();
        let inputs = fields.iter().filter_map(|&(field, width)| {
            let input = self.input(family, field)?;
            let group = InputGroup::new(("field", field_id(family, field)))
                .small()
                .input(text_input(input))
                .invalid(form.error(field).is_some());
            Some(match width {
                Some(width) => div().flex_none().w(px(width)).child(group),
                None => div().flex_1().min_w_0().child(group),
            })
        });
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .children(inputs)
                    .child(
                        Button::new(("remove", field_id(family, fields[0].0)))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(tr!("common.remove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_editor(cx, |editor| {
                                    editor.form_mut(family).remove_row(list, key);
                                });
                            })),
                    ),
            )
            .children(
                errors
                    .into_iter()
                    .map(|error| div().text_xs().text_color(theme.danger).child(error)),
            )
            .into_any_element()
    }
}

/// Errors and warnings of a further setting, below its row or in the side
/// panel.
pub(super) fn issue_messages(
    issues: Vec<SettingIssue>,
    theme: &gpui_kit::component::theme::Theme,
) -> Vec<AnyElement> {
    issues
        .into_iter()
        .map(|issue| {
            let color = if issue.is_error() {
                theme.danger
            } else {
                theme.warning
            };
            div()
                .text_xs()
                .text_color(color)
                .child(issue.message)
                .into_any_element()
        })
        .collect()
}

/// A number that tells the fields of both families apart, for the IDs of
/// their elements.
fn field_id(family: IpFamily, field: Field) -> usize {
    let (kind, key) = match field {
        Field::Address(key) => (0, key),
        Field::Prefix(key) => (1, key),
        Field::Gateway(key) => (2, key),
        Field::Metric(key) => (3, key),
        Field::DnsServer(key) => (4, key),
        Field::WinsServer(key) => (5, key),
    };
    usize::try_from(key)
        .unwrap_or_default()
        .wrapping_mul(16)
        .wrapping_add(kind * 2 + family_id(family))
}

/// A number for the IDs of the elements of a further TCP/IP setting.
fn tcpip_setting_id(setting: TcpipSetting) -> usize {
    TcpipSetting::ALL
        .iter()
        .position(|candidate| *candidate == setting)
        .unwrap_or_default()
}

/// A number that tells the text fields of the further TCP/IP settings
/// apart, for the IDs of their elements.
fn tcpip_field_id(field: TcpipField) -> usize {
    let (kind, key) = match field {
        TcpipField::DnsSuffix => (0, 0),
        TcpipField::InterfaceMetric => (1, 0),
        TcpipField::PrimaryDnsSuffix => (2, 0),
        TcpipField::DnsSearchList => (3, 0),
        TcpipField::RouteDestination(key) => (4, key),
        TcpipField::RouteGateway(key) => (5, key),
        TcpipField::RouteMetric(key) => (6, key),
        TcpipField::HostsAddress(key) => (7, key),
        TcpipField::HostsNames(key) => (8, key),
        TcpipField::HostsComment(key) => (9, key),
        TcpipField::DriveLetter(key) => (10, key),
        TcpipField::DrivePath(key) => (11, key),
        TcpipField::DriveUser(key) => (12, key),
        TcpipField::ProxyScript => (13, 0),
        TcpipField::ProxyAddress => (14, 0),
        TcpipField::ProxyPort => (15, 0),
        TcpipField::ProxyExceptions => (16, 0),
        TcpipField::WinhttpAddress => (17, 0),
        TcpipField::WinhttpPort => (18, 0),
        TcpipField::WinhttpExceptions => (19, 0),
        TcpipField::Run(field) => super::run::field_id(field),
    };
    usize::try_from(key)
        .unwrap_or_default()
        .wrapping_mul(32)
        .wrapping_add(kind)
}
