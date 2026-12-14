// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The activation dialog of the main window: over its content, or in the
//! window at the tray icon.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Context, Entity};

use super::MainView;
use crate::gui::activation_panel::{self, DialogAction, OnAction, PanelOptions};

impl MainView {
    /// The dialog over the content of the main window.
    pub(super) fn render_activation(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = main_activation_panel(&cx.entity(), self, cx)?;
        Some(activation_panel::modal(panel, cx))
    }

    fn dialog_action(&mut self, action: DialogAction, cx: &mut Context<Self>) {
        match action {
            DialogAction::Cancel => self.state.cancel_activation(),
            DialogAction::Retry => self.state.retry_activation(),
            DialogAction::Close => self.state.close_activation(),
            DialogAction::ToggleDetails => self.state.toggle_activation_details(),
            DialogAction::CloseOnSuccess(close) => self.state.set_close_on_success(close),
        }
        self.flush(cx);
    }
}

/// The activation dialog of the main view, `None` without activation.
pub fn main_activation_panel(
    view: &Entity<MainView>,
    main: &MainView,
    cx: &App,
) -> Option<AnyElement> {
    let state = &main.state;
    let dialog = state.activation()?;
    let options = PanelOptions {
        close_on_success: state.close_on_success(),
        can_retry: state.service_connected(),
        subtitle: None,
    };
    let view = view.clone();
    let handler: OnAction = Rc::new(move |action, cx| {
        view.update(cx, |this, cx| this.dialog_action(action, cx));
    });
    Some(activation_panel::activation_panel(
        dialog, options, &handler, cx,
    ))
}
