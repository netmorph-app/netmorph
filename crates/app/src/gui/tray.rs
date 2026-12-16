// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Tray icon with profile menu, tooltip and problem marker.
//!
//! The icon and the menu come from `tray-icon` and `muda`. The menu shows on
//! a right click from the message procedure of the icon; for a left click
//! with the action "profile menu" the application opens it with
//! [`TrayIcon::show_menu`]. Entries, tooltip and icon are set from the state
//! of the main window whenever it changes.

use std::sync::Arc;

use async_channel::Sender;
use netmorph_i18n::tr;
use netmorph_ui::{AppCommand, ScreenRect, TrayEvent, TrayIconState, TrayItem};
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::SM_CXSMICON;

use super::Input;

/// Resource IDs of the icons that `build.rs` embeds: the program icon and
/// the same with a red dot for a problem.
const ICON_NORMAL: u16 = 1;
const ICON_PROBLEM: u16 = 2;

/// The tray icon and what it shows.
pub struct Tray {
    icon: TrayIcon,
    menu: Menu,
    items: Vec<TrayItem>,
    tooltip: String,
    state: TrayIconState,
}

impl Tray {
    /// Creates the tray icon on the current thread, which must run a message
    /// loop (GPUI's main thread). Menu entries and events at the icon go to
    /// `sender`. The icon disappears when the value is dropped.
    pub fn create(sender: Sender<Input>) -> Result<Self, Box<dyn std::error::Error>> {
        let menu_sender = sender.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(command) = AppCommand::from_id(&event.id().0) {
                let _ = menu_sender.try_send(Input::Command(command));
            }
        })));
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let Some(input) = input_of(&event) {
                let _ = sender.try_send(input);
            }
        }));

        let menu = Menu::new();
        let icon = TrayIconBuilder::new()
            .with_tooltip(netmorph_core::PRODUCT_NAME)
            .with_icon(icon(TrayIconState::Normal)?)
            .with_menu(Box::new(menu.clone()))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()?;
        super::menu_theme::allow_dark_menus(icon.window_handle());
        Ok(Self {
            icon,
            menu,
            items: Vec::new(),
            tooltip: netmorph_core::PRODUCT_NAME.to_owned(),
            state: TrayIconState::Normal,
        })
    }

    /// A handle to open the menu outside of a GPUI update: the menu runs a
    /// message loop of its own until it closes.
    pub fn handle(&self) -> TrayIcon {
        self.icon.clone()
    }

    /// Where the icon is on the screen, in physical pixels.
    pub fn rect(&self) -> Option<ScreenRect> {
        let rect = self.icon.rect()?;
        let (x, y) = (rect.position.x as i32, rect.position.y as i32);
        Some(ScreenRect {
            left: x,
            top: y,
            right: x + rect.size.width as i32,
            bottom: y + rect.size.height as i32,
        })
    }

    /// Shows these menu entries; nothing happens if they did not change.
    pub fn set_menu(&mut self, items: Vec<TrayItem>) {
        if items == self.items {
            return;
        }
        while self.menu.remove_at(0).is_some() {}
        for (index, item) in items.iter().enumerate() {
            let result = menu_entry(item, &index.to_string())
                .and_then(|entry| self.menu.append(entry.as_ref()));
            if let Err(error) = result {
                eprintln!(
                    "netmorph-app: {}",
                    tr!("tray.cannot-build-the-tray-menu", error)
                );
            }
        }
        self.items = items;
    }

    /// Shows this tooltip; Windows shows at most 127 characters.
    pub fn set_tooltip(&mut self, tooltip: String) {
        if tooltip != self.tooltip {
            if let Err(error) = self.icon.set_tooltip(Some(&tooltip)) {
                eprintln!(
                    "netmorph-app: {}",
                    tr!("tray.cannot-set-the-tooltip", error)
                );
            }
            self.tooltip = tooltip;
        }
    }

    /// Shows the icon for this state.
    pub fn set_state(&mut self, state: TrayIconState) {
        if state != self.state {
            match icon(state) {
                Ok(image) => {
                    if let Err(error) = self.icon.set_icon(Some(image)) {
                        eprintln!(
                            "netmorph-app: {}",
                            tr!("tray.cannot-set-the-tray-icon", error)
                        );
                    }
                }
                Err(error) => eprintln!(
                    "netmorph-app: {}",
                    tr!("tray.cannot-load-the-tray-icon", error)
                ),
            }
            self.state = state;
        }
    }
}

/// Text of a menu entry: `&` would mark a mnemonic and a tab start the
/// text of an accelerator.
/// The menu entry of an item; `key` tells notes apart.
fn menu_entry(item: &TrayItem, key: &str) -> tray_icon::menu::Result<Box<dyn IsMenuItem>> {
    Ok(match item {
        TrayItem::Note(text) => Box::new(MenuItem::with_id(
            format!("note-{key}"),
            menu_text(text),
            false,
            None,
        )),
        TrayItem::Profile {
            command,
            name,
            active,
            enabled,
        } => Box::new(CheckMenuItem::with_id(
            command.id(),
            menu_text(name),
            *enabled,
            *active,
            None,
        )),
        TrayItem::Command {
            command,
            label,
            enabled,
        } => Box::new(MenuItem::with_id(command.id(), *label, *enabled, None)),
        TrayItem::Check {
            command,
            label,
            checked,
        } => Box::new(CheckMenuItem::with_id(
            command.id(),
            *label,
            true,
            *checked,
            None,
        )),
        TrayItem::Group { name, items } => {
            let submenu = Submenu::new(menu_text(name), true);
            for (index, item) in items.iter().enumerate() {
                submenu.append(menu_entry(item, &format!("{key}-{index}"))?.as_ref())?;
            }
            Box::new(submenu)
        }
        TrayItem::Separator => Box::new(PredefinedMenuItem::separator()),
    })
}

fn menu_text(text: &str) -> String {
    text.replace('&', "&&").replace('\t', " ")
}

/// What the application gets from an event at the icon. The pointer
/// entering the icon and the right button going down read the profiles
/// again, so that the menu shows profiles changed elsewhere.
fn input_of(event: &TrayIconEvent) -> Option<Input> {
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state,
            ..
        } => Some(Input::Tray(match button_state {
            MouseButtonState::Down => TrayEvent::Down,
            MouseButtonState::Up => TrayEvent::Click,
        })),
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => Some(Input::Tray(TrayEvent::DoubleClick)),
        TrayIconEvent::Enter { .. }
        | TrayIconEvent::Click {
            button: MouseButton::Right,
            button_state: MouseButtonState::Down,
            ..
        } => Some(Input::Hover),
        _ => None,
    }
}

/// The icon for this state from the resources of the program (`build.rs`).
/// It is loaded in the size of a small icon at the scaling of the system, so
/// that Windows takes the image drawn for that size from the icon file
/// instead of scaling a larger one down.
fn icon(state: TrayIconState) -> Result<Icon, tray_icon::BadIcon> {
    let id = match state {
        TrayIconState::Normal => ICON_NORMAL,
        TrayIconState::Problem => ICON_PROBLEM,
    };
    let size = small_icon_size();
    Icon::from_resource(id, Some((size, size)))
}

/// Edge length of a small icon in pixels, 16 at 100 % scaling.
fn small_icon_size() -> u32 {
    // SAFETY: Both functions only read system settings and take no pointers.
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
    u32::try_from(size)
        .ok()
        .filter(|&size| size > 0)
        .unwrap_or(16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_icon_is_at_least_16_pixels() {
        assert!(small_icon_size() >= 16);
    }

    #[test]
    fn menu_text_masks_mnemonics_and_tabs() {
        assert_eq!(menu_text("R&D\tlab"), "R&&D lab");
    }
}
