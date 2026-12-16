// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Text fields whose context menu is in the language of the program. The
//! component library has texts of its own, but none in German.

use gpui_kit::component::input::{
    Copy, Cut, Input, InputState, Paste, SelectAll, Textarea, TextareaState,
};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::{App, Entity};
use netmorph_i18n::tr;

/// A field with one line.
pub fn text_input(state: &Entity<InputState>) -> Input {
    let field = state.clone();
    Input::new(state).context_menu(move |menu, _, cx: &mut App| {
        let capabilities = field.read(cx).context_menu_capabilities();
        edit_menu(
            menu,
            capabilities.is_copyable(),
            !capabilities.is_disabled() && !capabilities.is_readonly(),
        )
    })
}

/// A field with several lines.
pub fn text_area(state: &Entity<TextareaState>) -> Textarea {
    let field = state.clone();
    Textarea::new(state).context_menu(move |menu, _, cx: &mut App| {
        let capabilities = field.read(cx).context_menu_capabilities();
        edit_menu(
            menu,
            capabilities.is_copyable(),
            !capabilities.is_disabled() && !capabilities.is_readonly(),
        )
    })
}

fn edit_menu(menu: NativeMenu, copyable: bool, editable: bool) -> NativeMenu {
    menu.menu_with_disabled(
        tr!("text-input.cut"),
        !(editable && copyable),
        Box::new(Cut),
    )
    .menu_with_disabled(tr!("common.copy"), !copyable, Box::new(Copy))
    .menu_with_disabled(tr!("profiles.paste"), !editable, Box::new(Paste))
    .separator()
    .menu(tr!("text-input.select-all"), Box::new(SelectAll))
}
