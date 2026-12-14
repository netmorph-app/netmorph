// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Window of its own for the activation dialog: at the tray icon for an
//! activation from the tray menu while the main window is hidden, at the
//! bottom right of the screen for an activation from the command line. It
//! shows the dialog of its owner and follows it.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, Size, Styled as _, Subscription, Window, div, px, size,
};

/// Size of the window.
pub const SIZE: Size<Pixels> = size(px(520.), px(460.));

/// Builds the dialog of the owner, `None` without activation.
pub type Panel<T> = fn(&Entity<T>, &T, &App) -> Option<AnyElement>;

/// View of the activation window.
pub struct ActivationView<T: 'static> {
    owner: Entity<T>,
    panel: Panel<T>,
    _observe: Subscription,
}

impl<T: 'static> ActivationView<T> {
    pub fn new(owner: Entity<T>, panel: Panel<T>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&owner, |_, _, cx| cx.notify());
        Self {
            owner,
            panel,
            _observe: observe,
        }
    }
}

impl<T: 'static> Render for ActivationView<T> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let panel = (self.panel)(&self.owner, self.owner.read(cx), cx);
        div()
            .id("activation-window")
            .size_full()
            .flex()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .children(panel)
    }
}
