// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Choice of the default printer under "Further settings": a menu with the
//! printers installed for the user, read when it opens, and the entry that
//! leaves the default printer to Windows.
//! Design: `docs/workplace.md#setting-default-printer`.

use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::{AnyElement, Context, IntoElement as _};
use netmorph_core::default_printer::same_printer;
use netmorph_platform::default_printer;

use super::MainView;

/// Label of the entry and the button without a printer.
const MANAGED_BY_WINDOWS: &str = "Managed by Windows";

impl MainView {
    /// The button with the chosen printer and its menu.
    pub(super) fn render_printer_choice(&self, chosen: &str, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let chosen = chosen.to_owned();
        let label = if chosen.is_empty() {
            MANAGED_BY_WINDOWS.to_owned()
        } else {
            chosen.clone()
        };
        Button::new("default-printer")
            .outline()
            .small()
            .label(label)
            .icon(IconName::ChevronDown)
            .tooltip(
                "The printer that becomes the default for the user who activates; \
                 Windows then no longer makes the printer used last the default",
            )
            .dropdown_menu(move |menu, _, _| {
                let item = |label: String, printer: String, checked: bool| {
                    let entity = entity.clone();
                    PopupMenuItem::new(label)
                        .checked(checked)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.change_editor(cx, |editor| {
                                    editor.tcpip_mut().set_default_printer(&printer);
                                });
                            });
                        })
                };
                let menu = menu
                    .item(item(
                        MANAGED_BY_WINDOWS.to_owned(),
                        String::new(),
                        chosen.is_empty(),
                    ))
                    .separator();
                let state = match default_printer::read() {
                    Ok(state) => state,
                    Err(error) => {
                        return menu.item(
                            PopupMenuItem::new(format!("Cannot read the printers: {error}"))
                                .disabled(true),
                        );
                    }
                };
                let installed = state
                    .printers
                    .iter()
                    .any(|printer| same_printer(printer, &chosen));
                let menu = if chosen.is_empty() || installed {
                    menu
                } else {
                    menu.item(item(
                        format!("{chosen} (not installed)"),
                        chosen.clone(),
                        true,
                    ))
                };
                if state.printers.is_empty() {
                    return menu.item(PopupMenuItem::new("No printer is installed").disabled(true));
                }
                state.printers.iter().fold(menu, |menu, printer| {
                    let label = if state.is_default(printer) {
                        format!("{printer} (current default)")
                    } else {
                        printer.clone()
                    };
                    menu.item(item(label, printer.clone(), same_printer(printer, &chosen)))
                })
            })
            .into_any_element()
    }
}
