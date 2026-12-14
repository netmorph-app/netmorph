// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Wi-Fi connection under "Further settings": a menu with the WLAN profiles
//! of the adapter of the tab, read when it opens, the entry that
//! disconnects, and the field for the access point.
//! Design: `docs/wifi.md#setting-wifi-connection`.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use netmorph_core::adapter::Resolution;
use netmorph_platform::wifi_profiles;
use netmorph_ui::{AdapterField, ProfileEditor, wifi_choices};

use super::MainView;

/// Label of the entry and the button without a profile.
const DISCONNECT: &str = "Disconnect";

impl MainView {
    /// The button with the chosen profile, its menu and the field for the
    /// access point.
    pub(super) fn render_wifi_connection(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let form = editor.adapter_form();
        let chosen = form.wifi_profile().to_owned();
        // The adapter of the tab on this computer, if it is found.
        let adapter = editor.adapter().and_then(|reference| {
            match reference.resolve(self.state.adapters().adapters()) {
                Resolution::Found { adapter, .. } => Some(adapter.id),
                Resolution::Ambiguous | Resolution::NotFound => None,
            }
        });
        let label = if chosen.is_empty() {
            DISCONNECT.to_owned()
        } else {
            chosen.clone()
        };
        let choice = Button::new("wifi-connection")
            .outline()
            .small()
            .label(label)
            .icon(IconName::ChevronDown)
            .tooltip(
                "The Wi-Fi profile of Windows the adapter connects with when the profile is \
                 activated; profiles are managed under Wi-Fi",
            )
            .dropdown_menu(move |menu, _, _| {
                let item = |label: String, profile: String, checked: bool| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label)
                        .checked(checked)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.change_editor(cx, |editor| {
                                    editor.adapter_form_mut().set_wifi_profile(&profile);
                                });
                            });
                        })
                };
                // A computer on the road collects many profiles.
                let menu = menu
                    .scrollable(true)
                    .item(item(
                        DISCONNECT.to_owned(),
                        String::new(),
                        chosen.is_empty(),
                    ))
                    .separator();
                let read = wifi_profiles::interfaces()
                    .and_then(|interfaces| Ok((interfaces, wifi_profiles::profiles()?)));
                let (interfaces, profiles) = match read {
                    Ok(read) => read,
                    Err(error) => {
                        // The chosen profile stays visible and chosen.
                        let menu = if chosen.is_empty() {
                            menu
                        } else {
                            menu.item(item(chosen.clone(), chosen.clone(), true))
                        };
                        return menu.item(PopupMenuItem::new(error.to_string()).disabled(true));
                    }
                };
                let choices = wifi_choices(&chosen, adapter, &interfaces, &profiles);
                if choices.is_empty() {
                    return menu.item(
                        PopupMenuItem::new("The adapter has no Wi-Fi profile").disabled(true),
                    );
                }
                choices.into_iter().fold(menu, |menu, choice| {
                    menu.item(item(choice.label, choice.profile, choice.chosen))
                })
            });
        h_flex()
            .gap_2()
            .items_center()
            .child(choice)
            .child(self.adapter_field_input(form, AdapterField::WifiBssid, Some(200.)))
            .into_any_element()
    }
}
