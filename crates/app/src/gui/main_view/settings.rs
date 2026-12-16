// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Settings": the language, what clicks on the tray icon do, the start
//! with Windows, the main switch of the automatic activation with what it tells
//! the user, the switch for the automatic activation before sign-in, which
//! the service keeps, the options for the Wi-Fi adapters, the updates of
//! netmorph and the administration mode. Every change is saved at once.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use netmorph_core::administration::Protection;
use netmorph_core::preferences::{AutomationNotice, TrayAction};
use netmorph_core::wifi_options::WifiOptions;
use netmorph_i18n::{Language, tr};
use netmorph_ui::{
    AutostartState, LANGUAGES, action_label, automation_label, before_sign_in_hint,
    before_sign_in_label, encryption_hint, encryption_label, language_label, notice_hint,
    notice_label, update_check_hint, update_check_label,
};

use super::{MainView, MainViewEvent};
use crate::gui::service::Job;

/// Arguments of the program when Windows starts it at logon.
const AUTOSTART_ARGUMENTS: &str = "--tray";

/// An option for the Wi-Fi adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WifiOption {
    OffWithLan,
    RoamToStrongest,
    Log,
}

impl WifiOption {
    const ALL: [Self; 3] = [Self::OffWithLan, Self::RoamToStrongest, Self::Log];

    fn id(self) -> &'static str {
        match self {
            Self::OffWithLan => "wifi-off-with-lan",
            Self::RoamToStrongest => "wifi-roam",
            Self::Log => "wifi-log",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::OffWithLan => tr!("settings.off-with-lan"),
            Self::RoamToStrongest => tr!("settings.strongest-access-point"),
            Self::Log => tr!("common.log"),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::OffWithLan => {
                tr!("settings.switches-wi-fi-off-while")
            }
            Self::RoamToStrongest => {
                tr!("settings.scans-every-minute-and-moves")
            }
            Self::Log => {
                tr!("settings.writes-connections-access-points-and")
            }
        }
    }

    fn get(self, options: WifiOptions) -> bool {
        match self {
            Self::OffWithLan => options.off_with_lan,
            Self::RoamToStrongest => options.roam_to_strongest,
            Self::Log => options.log,
        }
    }

    fn set(self, options: &mut WifiOptions, on: bool) {
        match self {
            Self::OffWithLan => options.off_with_lan = on,
            Self::RoamToStrongest => options.roam_to_strongest = on,
            Self::Log => options.log = on,
        }
    }
}

/// Which of the two tray actions a dropdown changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Click,
    DoubleClick,
}

impl MainView {
    /// Command line the start with Windows runs, `None` if the path of the
    /// program is unknown.
    pub(super) fn autostart_command() -> Option<String> {
        std::env::current_exe()
            .ok()
            .map(|path| netmorph_platform::autostart::command_line(&path, AUTOSTART_ARGUMENTS))
    }

    /// Reads the start with Windows again; it can also change in Windows.
    pub(super) fn read_autostart(&mut self) {
        let Some(expected) = &self.autostart_command else {
            self.autostart = AutostartState::Failed(tr!("settings.the-path-of-the-program").into());
            return;
        };
        // Without rights to read it there is none for this user either.
        if let Ok(Some(entry)) = netmorph_platform::autostart::read_all_users()
            && entry.is_active()
        {
            self.autostart = AutostartState::ForAllUsers;
            return;
        }
        self.autostart = match netmorph_platform::autostart::read() {
            Ok(entry) => AutostartState::from_entry(
                entry
                    .as_ref()
                    .map(|entry| (entry.command.as_str(), entry.disabled_in_windows)),
                expected,
            ),
            Err(error) => AutostartState::Failed(error.to_string()),
        };
    }

    fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        let result = match (&self.autostart_command, on) {
            (Some(command), true) => netmorph_platform::autostart::enable(command),
            (_, false) => netmorph_platform::autostart::disable(),
            (None, true) => Ok(()),
        };
        self.read_autostart();
        if let Err(error) = result {
            self.autostart = AutostartState::Failed(error.to_string());
        }
        cx.notify();
    }

    fn set_wifi_option(&mut self, option: WifiOption, on: bool, cx: &mut Context<Self>) {
        option.set(&mut self.wifi_options, on);
        let options = self.wifi_options;
        self.settings_error = self
            .change_preferences(|preferences| preferences.wifi = options)
            .err()
            .map(|error| tr!("common.the-setting-was-not-saved", error));
        // The option works for this run of the app even if it is not saved.
        cx.emit(MainViewEvent::WifiOptions(options));
        cx.notify();
    }

    fn set_tray_action(&mut self, trigger: Trigger, action: TrayAction, cx: &mut Context<Self>) {
        match trigger {
            Trigger::Click => self.tray_click = action,
            Trigger::DoubleClick => self.tray_double_click = action,
        }
        if let Err(error) = self.change_preferences(|preferences| match trigger {
            Trigger::Click => preferences.tray_click = action,
            Trigger::DoubleClick => preferences.tray_double_click = action,
        }) {
            self.settings_error = Some(tr!("common.the-setting-was-not-saved", error));
        } else {
            self.settings_error = None;
        }
        cx.emit(MainViewEvent::TrayActions {
            click: self.tray_click,
            double_click: self.tray_double_click,
        });
        cx.notify();
    }

    /// Asks the service to activate profiles before sign-in or not. The
    /// switch shows the new value at once and goes back if the service
    /// refuses.
    fn set_before_sign_in(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.before_sign_in.switch(on) {
            self.workers.service.send(Job::SaveBeforeSignIn(on));
        }
        cx.notify();
    }

    /// Asks the service to encrypt the profile file or to decrypt it.
    fn set_encryption(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.encryption.switch(on) {
            self.workers.service.send(Job::SaveEncryption(on));
        }
        cx.notify();
    }

    /// Chooses the language and shows it at once. What other threads have
    /// read is asked for again; the rest follows with its next reading.
    fn set_language(
        &mut self,
        language: Option<Language>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.language = language;
        netmorph_platform::language::set_chosen(language);
        self.settings_error = self
            .change_preferences(|preferences| preferences.set_language(language))
            .err()
            .map(|error| tr!("common.the-setting-was-not-saved", error));
        self.refresh_placeholders(window, cx);
        self.read_autostart();
        self.read_adapters();
        self.reload_profiles(cx);
    }

    fn language_choice(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.language;
        let entity = cx.entity();
        Button::new("language")
            .outline()
            .disabled(self.state.is_locked_for(Protection::Settings))
            .label(language_label(current))
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                LANGUAGES.iter().fold(menu, |menu, &language| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(language_label(language))
                            .checked(language == current)
                            .on_click(move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.set_language(language, window, cx);
                                });
                            }),
                    )
                })
            })
    }

    fn set_automation_notice(&mut self, notice: AutomationNotice, cx: &mut Context<Self>) {
        self.automation_notice = notice;
        self.settings_error = self
            .change_preferences(|preferences| preferences.automation_notice = notice)
            .err()
            .map(|error| tr!("common.the-setting-was-not-saved", error));
        // The choice works for this run of the app even if it is not saved.
        cx.emit(MainViewEvent::AutomationNotice(notice));
        cx.notify();
    }

    fn notice_choice(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.automation_notice;
        let entity = cx.entity();
        Button::new("automation-notice")
            .outline()
            .disabled(self.state.is_locked_for(Protection::Settings))
            .label(notice_label(current))
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                AutomationNotice::ALL.iter().fold(menu, |menu, &notice| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(notice_label(notice))
                            .checked(notice == current)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.set_automation_notice(notice, cx);
                                });
                            }),
                    )
                })
            })
    }

    fn action_choice(&self, trigger: Trigger, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = match trigger {
            Trigger::Click => self.tray_click,
            Trigger::DoubleClick => self.tray_double_click,
        };
        let entity = cx.entity();
        let id = match trigger {
            Trigger::Click => "tray-click",
            Trigger::DoubleClick => "tray-double-click",
        };
        Button::new(id)
            .outline()
            .disabled(self.state.is_locked_for(Protection::Settings))
            .label(action_label(current))
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                TrayAction::ALL.iter().fold(menu, |menu, &action| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(action_label(action))
                            .checked(action == current)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.set_tray_action(trigger, action, cx);
                                });
                            }),
                    )
                })
            })
    }

    /// Where updates come from, what the last check found and the switch for
    /// the daily check.
    fn render_updates(&self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let updates = self.state.updates();
        let check = updates.check_switch();
        let on = check.is_on() && !updates.is_off();
        v_flex()
            .gap_3()
            .children(updates.source_text().map(|text| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text)
            }))
            .when(!updates.is_off(), |part| {
                part.child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            Button::new("check-for-updates")
                                .outline()
                                .label(tr!("update.check-now"))
                                .loading(updates.is_checking())
                                .disabled(!updates.can_check())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.check_for_updates();
                                    this.flush(cx);
                                })),
                        )
                        .children(updates.status_text().map(|text| div().child(text)))
                        .when(updates.can_install(), |row| {
                            row.children(self.release_page_button("update-page"))
                                .child(self.install_button("update-install", cx))
                        }),
                )
            })
            .children(updates.problem().map(|problem| {
                div()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(problem.to_owned())
            }))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().w(px(200.)).child(update_check_label()))
                    .child(
                        Switch::new("update-check")
                            .checked(on)
                            .disabled(locked || updates.is_off() || !check.is_ready())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.state.set_update_check(*checked);
                                this.flush(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(update_check_hint()),
            )
            .children(check.note().map(|note| {
                div()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(note.to_owned())
            }))
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let row = |label: &'static str, control: AnyElement| {
            h_flex()
                .gap_3()
                .items_center()
                .child(div().w(px(200.)).child(label))
                .child(control)
        };
        let heading =
            |text: &'static str| div().pt_2().font_weight(FontWeight::SEMIBOLD).child(text);
        let autostart_on = self.autostart.is_on();
        let locked = self.state.is_locked_for(Protection::Settings);
        v_flex()
            .id("settings")
            .flex_1()
            .size_full()
            .min_w_0()
            .p_5()
            .gap_3()
            .overflow_y_scroll()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("common.settings")),
            )
            .children(self.render_settings_note(cx))
            .child(heading(tr!("settings.display")))
            .child(row(
                tr!("settings.language"),
                self.language_choice(cx).into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("settings.language-hint")),
            )
            .child(heading(tr!("settings.tray-icon")))
            .child(row(
                tr!("settings.click"),
                self.action_choice(Trigger::Click, cx).into_any_element(),
            ))
            .child(row(
                tr!("settings.double-click"),
                self.action_choice(Trigger::DoubleClick, cx)
                    .into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("settings.a-right-click-always-opens")),
            )
            .child(heading(tr!("settings.start")))
            .child(row(
                tr!("settings.start-with-windows"),
                Switch::new("autostart")
                    .checked(autostart_on)
                    .disabled(locked || !self.autostart.can_change())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_autostart(*checked, cx);
                    }))
                    .into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("settings.starts-netmorph-with-the-tray")),
            )
            .children(self.autostart.note().map(|note| {
                let color = match self.autostart {
                    AutostartState::Failed(_) => theme.danger,
                    AutostartState::ForAllUsers => theme.muted_foreground,
                    _ => theme.warning,
                };
                div().text_sm().text_color(color).child(note)
            }))
            .child(heading(tr!("common.automation")))
            .child(row(
                automation_label(),
                Switch::new("automation")
                    .checked(self.automation_on)
                    .disabled(locked)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_automation(*checked, cx);
                    }))
                    .into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("settings.activates-the-first-profile-whose")),
            )
            .child(row(
                tr!("settings.announcement"),
                self.notice_choice(cx).into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(notice_hint(self.automation_notice)),
            )
            .child(row(
                before_sign_in_label(),
                Switch::new("before-sign-in")
                    .checked(self.before_sign_in.is_on())
                    .disabled(locked || !self.before_sign_in.is_ready())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_before_sign_in(*checked, cx);
                    }))
                    .into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(before_sign_in_hint()),
            )
            .children(self.before_sign_in.note().map(|note| {
                div()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(note.to_owned())
            }))
            .child(heading(tr!("common.wi-fi")))
            .children(WifiOption::ALL.into_iter().flat_map(|option| {
                [
                    row(
                        option.label(),
                        Switch::new(option.id())
                            .checked(option.get(self.wifi_options))
                            .disabled(locked)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.set_wifi_option(option, *checked, cx);
                            }))
                            .into_any_element(),
                    )
                    .into_any_element(),
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(option.hint())
                        .into_any_element(),
                ]
            }))
            .children(
                self.settings_error
                    .clone()
                    .map(|error| div().text_sm().text_color(theme.danger).child(error)),
            )
            .child(heading(tr!("common.profiles")))
            .child(row(
                encryption_label(),
                Switch::new("encryption")
                    .checked(self.encryption.is_on())
                    .disabled(locked || !self.encryption.is_ready())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_encryption(*checked, cx);
                    }))
                    .into_any_element(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(encryption_hint()),
            )
            .children(self.encryption.note().map(|note| {
                div()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(note.to_owned())
            }))
            .child(heading(tr!("update.updates")))
            .child(self.render_updates(locked, cx))
            .child(heading(tr!("settings.administration")))
            .children(self.render_administration(cx))
            .into_any_element()
    }
}
