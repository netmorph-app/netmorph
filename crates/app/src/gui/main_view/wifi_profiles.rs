// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Wi-Fi", view "Profiles": the WLAN profiles of Windows with the
//! form for a profile, and what both views of the area share: the switch
//! between them and the bar with questions and results.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputGroup;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use netmorph_core::wifi_profile::{ProfileField, ProfileSecurity};
use netmorph_i18n::tr;
use netmorph_ui::{AccessPointKey, DoneKind, ProfileRow, WifiRequest, WifiTab};

use super::MainView;
use crate::gui::text_input::text_input;
use crate::gui::wifi_profiles::ProfilesReply;

/// How long the list of access points waits after a connection before it is
/// read again.
const RESCAN_DELAY: Duration = Duration::from_secs(3);

/// Width of the form for a profile.
const FORM_WIDTH: f32 = 320.;

impl MainView {
    /// Hands a request to the thread that talks to Windows.
    pub(super) fn send_wifi(&mut self, request: Option<WifiRequest>, cx: &mut Context<Self>) {
        if let Some(request) = request {
            let _ = self.workers.wifi_profiles.try_send(request);
        }
        cx.notify();
    }

    /// Reads adapters and profiles again.
    pub(super) fn load_wifi_profiles(&mut self, cx: &mut Context<Self>) {
        self.send_wifi(Some(WifiRequest::Load), cx);
    }

    /// Takes what the thread reports.
    pub fn set_wifi_profiles(&mut self, reply: ProfilesReply, cx: &mut Context<Self>) {
        match reply {
            ProfilesReply::Loaded(loaded) => self.state.wifi_profiles_mut().set_loaded(loaded),
            ProfilesReply::Done(done) => {
                // The list of access points marks the one connected to.
                let connected = done.kind == DoneKind::Connected;
                self.state.wifi_profiles_mut().done(done);
                if connected {
                    // Right after connecting the adapter knows no access
                    // points; the reading waits until it does. A scan at this
                    // moment comes back empty.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(RESCAN_DELAY).await;
                        let _ = this.update(cx, |view, cx| view.read_wifi(cx));
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    /// A double click on an access point.
    pub(super) fn connect_access_point(&mut self, key: AccessPointKey, cx: &mut Context<Self>) {
        let access_point = self
            .state
            .wifi()
            .access_points()
            .iter()
            .find(|access_point| (access_point.interface, access_point.bssid) == key)
            .cloned();
        if let Some(access_point) = access_point {
            let request = self.state.wifi_profiles_mut().connect_to(&access_point);
            self.send_wifi(request, cx);
        }
    }

    pub(super) fn submit_wifi_form(&mut self, cx: &mut Context<Self>) {
        let request = self.state.wifi_profiles_mut().submit_form();
        self.send_wifi(request, cx);
    }

    /// Fills the fields of the form when another form opens.
    pub(super) fn sync_wifi_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.state.wifi_profiles().form();
        let serial = form.map(netmorph_ui::ProfileForm::serial);
        if serial == self.wifi_form_filled {
            return;
        }
        self.wifi_form_filled = serial;
        let (name, ssid) = form.map_or_else(Default::default, |form| {
            (form.settings().name.clone(), form.settings().ssid.clone())
        });
        let focus_key = form.is_some_and(|form| form.needs_key() && !ssid.is_empty());
        self.wifi_profile_name_input
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.wifi_profile_ssid_input
            .update(cx, |input, cx| input.set_value(ssid, window, cx));
        self.wifi_profile_key_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            if focus_key {
                input.focus(window, cx);
            }
        });
    }

    fn export_wifi_profiles(&mut self, cx: &mut Context<Self>) {
        if self.state.wifi_profiles().export_names().is_empty() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr!("common.export").into()),
        });
        cx.spawn(async move |this, cx| {
            // Without a folder the user chose none.
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let request = view.state.wifi_profiles_mut().export_to(folder);
                view.send_wifi(request, cx);
            });
        })
        .detach();
    }

    fn import_wifi_profiles(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("common.import").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = chosen.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let request = view.state.wifi_profiles_mut().import_files(files);
                view.send_wifi(request, cx);
            });
        })
        .detach();
    }

    /// The switch between access points and profiles.
    pub(super) fn render_wifi_tabs(&self, cx: &Context<Self>) -> TabBar {
        let selected = WifiTab::ALL
            .iter()
            .position(|tab| *tab == self.state.wifi_profiles().tab())
            .unwrap_or_default();
        TabBar::new("wifi-tabs")
            .segmented()
            .small()
            .selected_index(selected)
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if let Some(tab) = WifiTab::ALL.get(*index) {
                    this.state.wifi_profiles_mut().set_tab(*tab);
                    // Windows and other programs change profiles too.
                    if *tab == WifiTab::Profiles {
                        this.load_wifi_profiles(cx);
                    }
                    cx.notify();
                }
            }))
            .children(WifiTab::ALL.map(WifiTab::label))
    }

    pub(super) fn render_profiles_toolbar(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let profiles = self.state.wifi_profiles();
        let idle = profiles.busy().is_none();
        let entity = cx.entity();
        let interfaces: Vec<_> = profiles
            .interfaces()
            .iter()
            .map(|interface| (interface.id, interface.description.clone()))
            .collect();
        let adapter = (interfaces.len() > 1).then(|| {
            let current = profiles
                .interface()
                .map(|interface| interface.description.clone())
                .unwrap_or_default();
            Button::new("wifi-adapter")
                .small()
                .label(current)
                .icon(IconName::ChevronDown)
                .dropdown_menu(move |menu, _, _| {
                    interfaces.iter().fold(menu, |menu, (id, description)| {
                        let (entity, id) = (entity.clone(), *id);
                        menu.item(PopupMenuItem::new(description.clone()).on_click(
                            move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.state.wifi_profiles_mut().set_interface(id);
                                    cx.notify();
                                });
                            },
                        ))
                    })
                })
        });
        let export_tooltip = if profiles.selected_count() == 0 {
            tr!("wifi-profiles.export-all-profiles-as-xml")
        } else {
            tr!("wifi-profiles.export-the-selected-profiles-as")
        };
        h_flex()
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("common.wi-fi")),
            )
            .child(self.render_wifi_tabs(cx))
            .children(adapter)
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(profiles.count_label()),
            )
            .child(div().flex_1())
            .child(
                Button::new("wifi-profile-new")
                    .small()
                    .label(tr!("wifi-profiles.new"))
                    .disabled(!profiles.can_create())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.wifi_profiles_mut().new_profile();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("wifi-profile-edit")
                    .small()
                    .label(tr!("wifi-profiles.edit"))
                    .disabled(!profiles.can_edit())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.wifi_profiles_mut().edit_selected();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("wifi-profile-delete")
                    .small()
                    .label(tr!("common.delete"))
                    .disabled(!profiles.can_delete() || !idle)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.wifi_profiles_mut().request_delete();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("wifi-profile-up")
                    .small()
                    .icon(IconName::ChevronUp)
                    .tooltip(tr!("wifi-profiles.prefer-the-profile-one-place"))
                    .disabled(!profiles.can_move(true) || !idle)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let request = this.state.wifi_profiles_mut().move_selected(true);
                        this.send_wifi(request, cx);
                    })),
            )
            .child(
                Button::new("wifi-profile-down")
                    .small()
                    .icon(IconName::ChevronDown)
                    .tooltip(tr!("wifi-profiles.one-place-down"))
                    .disabled(!profiles.can_move(false) || !idle)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let request = this.state.wifi_profiles_mut().move_selected(false);
                        this.send_wifi(request, cx);
                    })),
            )
            .child(
                Button::new("wifi-profile-import")
                    .small()
                    .label(tr!("common.import-dialog"))
                    .tooltip(tr!("wifi-profiles.add-profiles-from-xml-files"))
                    .disabled(!profiles.can_create() || !idle)
                    .on_click(cx.listener(|this, _, _, cx| this.import_wifi_profiles(cx))),
            )
            .child(
                Button::new("wifi-profile-export")
                    .small()
                    .label(tr!("common.export-dialog"))
                    .tooltip(export_tooltip)
                    .disabled(profiles.export_names().is_empty() || !idle)
                    .on_click(cx.listener(|this, _, _, cx| this.export_wifi_profiles(cx))),
            )
            .child(
                Button::new("wifi-profile-connect")
                    .small()
                    .primary()
                    .label(tr!("wifi-profiles.connect"))
                    .disabled(!profiles.can_connect() || !idle)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let request = this.state.wifi_profiles_mut().connect_selected();
                        this.send_wifi(request, cx);
                    })),
            )
    }

    fn render_profile_headings(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let heading = |label: &'static str, width: Option<f32>| {
            let heading = div().child(label);
            match width {
                Some(width) => heading.flex_none().w(px(width)),
                None => heading.flex_1().min_w_0(),
            }
        };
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
            .child(heading("#", Some(48.)))
            .child(heading(tr!("common.profile"), None))
            .child(heading("SSID", None))
            .child(heading(tr!("common.security"), Some(190.)))
            .child(heading(tr!("wifi-profiles.connects"), Some(90.)))
            .child(heading(tr!("wifi-profiles.for"), Some(110.)))
    }

    fn render_profile_row(
        &self,
        index: usize,
        row: ProfileRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let cell = |text: String, width: Option<f32>| {
            let cell = div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text);
            match width {
                Some(width) => cell.flex_none().w(px(width)),
                None => cell.flex_1().min_w_0(),
            }
        };
        let name = row.name.clone();
        let connected = row.connected;
        let position = h_flex()
            .flex_none()
            .w(px(48.))
            .gap_2()
            .items_center()
            .child(
                div()
                    .id(("wifi-profile-connected", index))
                    .flex_none()
                    .size(px(8.))
                    .rounded_full()
                    .when(connected, |dot| {
                        dot.bg(theme.success).tooltip(|window, cx| {
                            Tooltip::new(tr!("wifi-profiles.connected-with-this-profile"))
                                .build(window, cx)
                        })
                    }),
            )
            .child(row.position.to_string());
        h_flex()
            .id(("wifi-profile-row", index))
            .w_full()
            .px_4()
            .py_1()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .cursor_pointer()
            .when(row.selected, |line| line.bg(theme.accent))
            .when(!row.selected, |line| {
                line.hover(|line| line.bg(theme.accent.opacity(0.5)))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    // The first click may have removed the selection.
                    this.state.wifi_profiles_mut().select_only(&name);
                    let request = this.state.wifi_profiles_mut().connect_selected();
                    this.send_wifi(request, cx);
                } else {
                    let extend = event.modifiers().control;
                    this.state.wifi_profiles_mut().select(&name, extend);
                    cx.notify();
                }
            }))
            .child(position)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(row.name),
            )
            .child(cell(row.ssid, None))
            .child(cell(row.security, Some(190.)))
            .child(cell(row.mode.to_owned(), Some(90.)))
            .child(cell(row.scope.to_owned(), Some(110.)))
    }

    /// The form for a new or an existing profile, right of the list.
    pub(super) fn render_wifi_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let profiles = self.state.wifi_profiles();
        let form = profiles.form()?;
        let theme = cx.theme().clone();
        let busy = profiles.busy().is_some();
        let label = |text: &'static str| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let problem = |field: ProfileField| {
            form.problem(field)
                .map(|text| div().text_xs().text_color(theme.danger).child(text))
        };
        let fixed = |text: String| div().child(text);
        let settings = form.settings();
        let entity = cx.entity();

        let security = if form.security_is_fixed() {
            fixed(tr!("wifi-profiles.set-by-the-profile-802").to_owned()).into_any_element()
        } else {
            Button::new("wifi-form-security")
                .label(settings.security.label())
                .icon(IconName::ChevronDown)
                .dropdown_menu(move |menu, _, _| {
                    ProfileSecurity::ALL.iter().fold(menu, |menu, &security| {
                        let entity = entity.clone();
                        menu.item(
                            PopupMenuItem::new(security.label()).on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    if let Some(form) = this.state.wifi_profiles_mut().form_mut() {
                                        form.set_security(security);
                                    }
                                    cx.notify();
                                });
                            }),
                        )
                    })
                })
                .into_any_element()
        };
        let key = form.needs_key().then(|| {
            v_flex()
                .gap_1()
                .child(label(if settings.security == ProfileSecurity::Wep {
                    tr!("wifi-profiles.key")
                } else {
                    tr!("common.password")
                }))
                .child(
                    InputGroup::new("wifi-form-key")
                        .input(text_input(&self.wifi_profile_key_input))
                        .invalid(form.problem(ProfileField::Key).is_some()),
                )
                .when(form.key_placeholder() == tr!("common.unchanged"), |key| {
                    key.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("wifi-profiles.leave-empty-to-keep-the")),
                    )
                })
                .children(problem(ProfileField::Key))
        });
        let name = if form.is_new() {
            v_flex()
                .gap_1()
                .child(label(tr!("wifi-profiles.network-name-ssid")))
                .child(
                    InputGroup::new("wifi-form-ssid")
                        .input(text_input(&self.wifi_profile_ssid_input))
                        .invalid(form.problem(ProfileField::Ssid).is_some()),
                )
                .children(problem(ProfileField::Ssid))
                .child(label(tr!("common.profile-name")))
                .child(
                    InputGroup::new("wifi-form-name")
                        .input(text_input(&self.wifi_profile_name_input))
                        .invalid(form.problem(ProfileField::Name).is_some()),
                )
                .children(problem(ProfileField::Name))
        } else {
            v_flex()
                .gap_1()
                .child(label(tr!("wifi-profiles.network-name-ssid")))
                .child(fixed(settings.ssid.clone()))
        };
        let check = |id: &'static str,
                     text: &'static str,
                     checked: bool,
                     set: fn(&mut netmorph_ui::ProfileForm, bool),
                     cx: &mut Context<Self>| {
            Checkbox::new(id)
                .label(text)
                .checked(checked)
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    if let Some(form) = this.state.wifi_profiles_mut().form_mut() {
                        set(form, *checked);
                    }
                    cx.notify();
                }))
        };
        Some(
            v_flex()
                .id("wifi-form")
                .flex_none()
                .w(px(FORM_WIDTH))
                .h_full()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .gap_3()
                .border_l_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(form.title()))
                .child(name)
                .child(
                    v_flex()
                        .gap_1()
                        .child(label(tr!("common.security")))
                        .child(security),
                )
                .children(key)
                .child(check(
                    "wifi-form-auto",
                    tr!("wifi-profiles.connect-automatically-when-in-range"),
                    settings.auto_connect,
                    netmorph_ui::ProfileForm::set_auto_connect,
                    cx,
                ))
                .child(check(
                    "wifi-form-hidden",
                    tr!("wifi-profiles.connect-even-if-the-network"),
                    settings.hidden,
                    netmorph_ui::ProfileForm::set_hidden,
                    cx,
                ))
                .when(form.is_new(), |panel| {
                    panel.child(check(
                        "wifi-form-all-users",
                        tr!("wifi-profiles.for-all-users-of-this"),
                        form.all_users(),
                        netmorph_ui::ProfileForm::set_all_users,
                        cx,
                    ))
                })
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("wifi-form-cancel")
                                .label(tr!("common.cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.wifi_profiles_mut().close_form();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("wifi-form-save")
                                .primary()
                                .label(form.submit_label())
                                .loading(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.submit_wifi_form(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Bar below both views: a question, what is running or the result of
    /// the last action.
    pub(super) fn render_wifi_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let profiles = self.state.wifi_profiles();
        let theme = cx.theme().clone();
        let bar = || {
            h_flex()
                .flex_none()
                .w_full()
                .px_4()
                .py_2()
                .gap_3()
                .items_center()
                .border_t_1()
                .border_color(theme.border)
        };
        if let Some(question) = profiles.question() {
            return Some(
                bar()
                    .child(div().flex_1().min_w_0().child(question.text()))
                    .child(
                        Button::new("wifi-question-no")
                            .small()
                            .label(tr!("common.cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.wifi_profiles_mut().answer(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("wifi-question-yes")
                            .small()
                            .primary()
                            .label(question.confirm_label())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let request = this.state.wifi_profiles_mut().answer(true);
                                this.send_wifi(request, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        if let Some(busy) = profiles.busy() {
            return Some(
                bar()
                    .text_color(theme.muted_foreground)
                    .child(busy.to_owned())
                    .into_any_element(),
            );
        }
        let (text, error) = profiles.notice()?;
        Some(
            bar()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if error { theme.danger } else { theme.success })
                        .child(text.to_owned()),
                )
                .child(
                    Button::new("wifi-notice-close")
                        .small()
                        .ghost()
                        .label("OK")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.wifi_profiles_mut().dismiss_notice();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// Headings and list of the profiles.
    pub(super) fn render_wifi_profiles(&self, cx: &mut Context<Self>) -> AnyElement {
        let profiles = self.state.wifi_profiles();
        let rows: Vec<_> = profiles
            .rows()
            .into_iter()
            .enumerate()
            .map(|(index, row)| self.render_profile_row(index, row, cx))
            .collect();
        let theme = cx.theme();
        let message = profiles.message().map(|text| {
            div()
                .px_4()
                .py_3()
                .text_color(if profiles.has_error() {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(text)
        });
        v_flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(self.render_profile_headings(cx))
            .child(
                v_flex()
                    .id("wifi-profiles")
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .children(message),
            )
            .into_any_element()
    }
}
