// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Side panel of the network drives under "Further settings": letter,
//! shared folder, user name and reconnecting per drive, and the password of
//! a drive with a user name. The password never reaches the profile: it
//! goes from its field straight into the credential store of the user.
//! Design: `docs/workplace.md#setting-network-drives`.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputGroup, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Styled as _,
    Window, div, px,
};
use netmorph_core::network_drives::check_path;
use netmorph_platform::network_drives;
use netmorph_ui::{DriveRow, RowKey, TcpipField, TcpipForm};

use super::MainView;

/// The password fields of the drives of the tab shown and what is known
/// about the stored passwords.
#[derive(Default)]
pub(super) struct DrivePasswords {
    /// One field per drive, by the key of its row.
    inputs: HashMap<RowKey, Entity<InputState>>,
    /// Whether a password is stored, by shared folder and user name in
    /// lower case. Asked once and kept until a password is stored or
    /// removed here or another profile is shown.
    stored: RefCell<HashMap<(String, String), bool>>,
    /// Why the last password could not be stored or removed.
    error: Option<(RowKey, String)>,
}

impl DrivePasswords {
    /// Forgets the fields and what is known, for another profile.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn is_stored(&self, path: &str, user_name: &str) -> bool {
        *self
            .stored
            .borrow_mut()
            .entry((path.to_lowercase(), user_name.to_lowercase()))
            .or_insert_with(|| network_drives::has_password(path, user_name).unwrap_or(false))
    }
}

/// Shared folder and user name of a row, if a password can be stored for
/// them: the path is valid and there is a user name.
fn credential_of(row: &DriveRow) -> Option<(&str, &str)> {
    let (path, user_name) = (row.path.trim(), row.user_name.trim());
    (!user_name.is_empty() && check_path(path).is_ok()).then_some((path, user_name))
}

impl MainView {
    /// Keeps one password field per drive of the tab shown.
    pub(super) fn sync_drive_passwords(
        &mut self,
        keys: &[RowKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drive_passwords
            .inputs
            .retain(|key, _| keys.contains(key));
        for key in keys {
            self.drive_passwords.inputs.entry(*key).or_insert_with(|| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .placeholder("Password")
                })
            });
        }
    }

    fn store_drive_password(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.drive_passwords.inputs.get(&key).cloned() else {
            return;
        };
        let credential = self.state.editor().and_then(|editor| {
            let row = editor.tcpip().drives().iter().find(|row| row.key == key)?;
            credential_of(row).map(|(path, user_name)| (path.to_owned(), user_name.to_owned()))
        });
        let Some((path, user_name)) = credential else {
            return;
        };
        let password = input.read(cx).unmask_value();
        self.drive_passwords.error = network_drives::store_password(&path, &user_name, &password)
            .err()
            .map(|error| (key, format!("The password was not stored: {error}")));
        if self.drive_passwords.error.is_none() {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.drive_passwords.stored.borrow_mut().clear();
        cx.notify();
    }

    fn remove_drive_password(&mut self, key: RowKey, cx: &mut Context<Self>) {
        let credential = self.state.editor().and_then(|editor| {
            let row = editor.tcpip().drives().iter().find(|row| row.key == key)?;
            credential_of(row).map(|(path, user_name)| (path.to_owned(), user_name.to_owned()))
        });
        let Some((path, user_name)) = credential else {
            return;
        };
        self.drive_passwords.error = network_drives::remove_password(&path, &user_name)
            .err()
            .map(|error| (key, format!("The password was not removed: {error}")));
        self.drive_passwords.stored.borrow_mut().clear();
        cx.notify();
    }

    pub(super) fn render_drives_panel(
        &self,
        form: &TcpipForm,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    "Network drives of the user who activates. A drive that is connected as \
                     listed stays, a letter that leads elsewhere is connected anew. Drives \
                     netmorph connected before that are no longer listed are disconnected; other \
                     drives stay.",
                )
                .into_any_element(),
        ];
        for row in form.drives() {
            let key = row.key;
            let errors: Vec<String> = [TcpipField::DriveLetter(key), TcpipField::DrivePath(key)]
                .into_iter()
                .filter_map(|field| form.field_error(field))
                .collect();
            let field_key = usize::try_from(key).unwrap_or_default();
            let mut lines = v_flex()
                .w_full()
                .p_2()
                .gap_2()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(self.tcpip_field_input(
                            form,
                            TcpipField::DriveLetter(key),
                            Some(44.),
                        ))
                        .child(self.tcpip_field_input(form, TcpipField::DrivePath(key), None))
                        .child(
                            div().flex_none().child(
                                Button::new(("remove-drive", field_key))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip("Remove")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.change_editor(cx, |editor| {
                                            editor.tcpip_mut().remove_drive(key);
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
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(self.tcpip_field_input(form, TcpipField::DriveUser(key), None))
                        .child(
                            div().flex_none().child(
                                Checkbox::new(("drive-reconnect", field_key))
                                    .checked(row.reconnect)
                                    .label("Reconnect at sign-in")
                                    .tooltip(
                                        "Windows connects the drive again at every sign-in, \
                                         also without netmorph",
                                    )
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        let checked = *checked;
                                        this.change_editor(cx, |editor| {
                                            editor.tcpip_mut().set_drive_reconnect(key, checked);
                                        });
                                    })),
                            ),
                        ),
                );
            if !row.user_name.trim().is_empty() {
                lines = lines.child(self.render_drive_password(row, cx));
            }
            body.push(lines.into_any_element());
        }
        body.push(
            h_flex()
                .child(
                    Button::new("add-drive")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label("Drive")
                        .disabled(!form.can_add_drive())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_editor(cx, |editor| {
                                editor.tcpip_mut().add_drive();
                            });
                        })),
                )
                .into_any_element(),
        );
        body
    }

    /// Password field of a drive with a user name, "Store", and whether a
    /// password is stored for its shared folder and user name.
    fn render_drive_password(&self, row: &DriveRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let key = row.key;
        let field_key = usize::try_from(key).unwrap_or_default();
        let credential = credential_of(row);
        let stored = credential
            .is_some_and(|(path, user_name)| self.drive_passwords.is_stored(path, user_name));
        let input = self.drive_passwords.inputs.get(&key).map(|input| {
            div().flex_1().min_w_0().child(
                InputGroup::new(("drive-password", field_key))
                    .small()
                    .input(Input::new(input)),
            )
        });
        let status = match (credential, stored) {
            (None, _) => "Enter the shared folder first; the password is stored for it and the \
                          user name."
                .to_owned(),
            (Some(_), true) => "A password is stored in the Windows credential store. \"Store\" \
                                replaces it."
                .to_owned(),
            (Some(_), false) => "No password stored. It goes to the Windows credential store of \
                                 your account, not into the profile."
                .to_owned(),
        };
        let error = self
            .drive_passwords
            .error
            .as_ref()
            .filter(|(failed, _)| *failed == key)
            .map(|(_, message)| message.clone());
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .children(input)
                    .child(
                        Button::new(("store-drive-password", field_key))
                            .outline()
                            .small()
                            .label("Store")
                            .disabled(credential.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.store_drive_password(key, window, cx);
                            })),
                    )
                    .children(stored.then(|| {
                        Button::new(("remove-drive-password", field_key))
                            .ghost()
                            .small()
                            .label("Remove")
                            .tooltip("Remove the stored password")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_drive_password(key, cx);
                            }))
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status),
            )
            .children(error.map(|error| div().text_xs().text_color(theme.danger).child(error)))
            .into_any_element()
    }
}
