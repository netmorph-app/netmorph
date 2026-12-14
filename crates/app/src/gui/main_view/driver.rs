// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Rows and side panels of the settings of the driver and the network of
//! the adapter under "Further settings": driver properties, MAC address,
//! protocol bindings and network category. The side panels offer what the
//! driver of the adapter of the tab knows, read when they open. Design:
//! `docs/network.md#setting-driver-properties`.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputGroup};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use netmorph_core::bindings::Binding;
use netmorph_core::driver::{DriverProperty, ValueRange};
use netmorph_core::network_category::NetworkCategory;
use netmorph_ui::{AdapterField, AdapterForm, AdapterSetting, Panel, ProfileEditor, PropertyRow};

use super::editor::{FURTHER_CONTENT_MIN_WIDTH, FURTHER_LABEL_WIDTH, issue_messages};
use super::{InputKey, MainView};

/// Hint below the row of an own MAC address.
const MAC_HINT: &str = "Restarts the adapter. Port security of the switch, DHCP reservations and \
                        licenses bound to the address may stop working.";

/// Every text field of the settings of the driver with its text and
/// placeholder.
pub(super) fn adapter_fields(form: &AdapterForm) -> Vec<(InputKey, String, &'static str)> {
    form.text_fields()
        .into_iter()
        .map(|(field, text)| {
            let placeholder = match field {
                AdapterField::MacAddress => "hardware address",
                AdapterField::WifiBssid => "any access point",
                AdapterField::PropertyValue(_) => "value",
            };
            (InputKey::Adapter(field), text.to_owned(), placeholder)
        })
        .collect()
}

/// A number for the IDs of the elements of a setting of the driver.
fn setting_id(setting: AdapterSetting) -> usize {
    AdapterSetting::ALL
        .iter()
        .position(|candidate| *candidate == setting)
        .unwrap_or_default()
}

/// A number for the IDs of the elements of a row.
fn key_id(key: u64) -> usize {
    usize::try_from(key).unwrap_or_default()
}

impl MainView {
    /// Row of a setting of the driver or the network: switch, name and the
    /// content, or a summary that opens the side panel. Errors, warnings
    /// and the hint of the MAC address go below.
    pub(super) fn render_adapter_setting_row(
        &self,
        editor: &ProfileEditor,
        setting: AdapterSetting,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let form = editor.adapter_form();
        let apply = form.applies(setting);
        let row_id = setting_id(setting);
        let content: AnyElement = match setting {
            AdapterSetting::MacAddress => {
                self.adapter_field_input(form, AdapterField::MacAddress, Some(200.))
            }
            AdapterSetting::NetworkCategory => self.render_category_choice(form.category(), cx),
            AdapterSetting::WifiConnection => self.render_wifi_connection(editor, cx),
            AdapterSetting::DriverProperties | AdapterSetting::Bindings => {
                let panel = Panel::Adapter(setting);
                let open = editor.panel() == Some(panel);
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
                        Button::new(("open-adapter-panel", row_id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronRight)
                            .selected(open)
                            .tooltip(if open {
                                "Close the details"
                            } else {
                                "Edit the details"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_editor(cx, |editor| editor.toggle_panel(panel));
                            })),
                    )
                    .into_any_element()
            }
        };
        let mut messages = issue_messages(form.issues(setting), &theme);
        if setting == AdapterSetting::MacAddress && form.has_own_mac_address() {
            messages.push(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(MAC_HINT)
                    .into_any_element(),
            );
        }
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
                        Switch::new(("apply-adapter-setting", row_id))
                            .checked(apply)
                            .accessibility_label(format!("Apply {setting}"))
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                let checked = *checked;
                                this.change_editor(cx, |editor| {
                                    editor.adapter_form_mut().set_apply(setting, checked);
                                });
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(FURTHER_LABEL_WIDTH))
                            .child(setting.label()),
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

    fn render_category_choice(
        &self,
        category: NetworkCategory,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        Button::new("network-category")
            .outline()
            .small()
            .label(category.to_string())
            .icon(IconName::ChevronDown)
            .tooltip("Category of the network Windows identified at the adapter; decides the firewall profile")
            .dropdown_menu(move |menu, _, _| {
                NetworkCategory::ALL.iter().fold(menu, |menu, &option| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(option.to_string())
                            .checked(option == category)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.change_editor(cx, |editor| {
                                        editor.adapter_form_mut().set_category(option);
                                    });
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    /// The input of a text field of the settings of the driver, marked if
    /// its text cannot be stored.
    pub(super) fn adapter_field_input(
        &self,
        form: &AdapterForm,
        field: AdapterField,
        width: Option<f32>,
    ) -> AnyElement {
        let Some(input) = self.adapter_input(field) else {
            return div().into_any_element();
        };
        let id = match field {
            AdapterField::MacAddress => 0,
            AdapterField::WifiBssid => 2,
            AdapterField::PropertyValue(key) => key_id(key).wrapping_mul(2).wrapping_add(1),
        };
        let group = InputGroup::new(("adapter-field", id))
            .small()
            .input(Input::new(input))
            .invalid(form.field_error(field).is_some());
        match width {
            Some(width) => div().flex_none().w(px(width)).child(group),
            None => div().flex_1().min_w_0().child(group),
        }
        .into_any_element()
    }

    /// A line of the side panel about the state of the reading, or None
    /// once the driver is read.
    fn driver_state_line(
        &self,
        editor: &ProfileEditor,
        what: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        let (text, color) = if editor.adapter().is_none() {
            (
                format!("The subprofile has no adapter. Choose one to see its {what}."),
                theme.muted_foreground,
            )
        } else if self.state.is_reading_driver() {
            (format!("Reading the {what} …"), theme.muted_foreground)
        } else {
            match self.state.driver() {
                Some(Err(error)) => (format!("Cannot read the {what}: {error}"), theme.warning),
                Some(Ok(_)) => return None,
                None => (format!("Reading the {what} …"), theme.muted_foreground),
            }
        };
        Some(
            div()
                .text_sm()
                .text_color(color)
                .child(text)
                .into_any_element(),
        )
    }

    /// Side panel of the driver properties: the properties of the driver,
    /// those to set ticked, and below them the stored ones the driver does
    /// not offer.
    pub(super) fn render_driver_panel(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let form = editor.adapter_form();
        let mut body = Vec::new();
        let info = self.state.driver().and_then(|result| result.as_ref().ok());
        let offered: Option<&[DriverProperty]> = match info.map(|info| &info.properties) {
            Some(Ok(properties)) => Some(properties),
            Some(Err(error)) => {
                body.push(
                    div()
                        .text_sm()
                        .text_color(theme.warning)
                        .child(format!("Cannot read the properties of the driver: {error}"))
                        .into_any_element(),
                );
                None
            }
            None => None,
        };
        body.push(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(match info {
                    Some(info) => format!(
                        "Properties of the driver of {}. Ticked ones are set on activation; the \
                         adapter restarts if one changes.",
                        info.adapter
                    ),
                    None => "Ticked properties are set on activation; the adapter restarts if \
                             one changes."
                        .to_owned(),
                })
                .into_any_element(),
        );
        body.extend(self.driver_state_line(editor, "properties of the driver", cx));
        let issues = offered
            .map(|offered| form.property_issues(offered))
            .unwrap_or_default();
        let issue_of = |key: u64| {
            issues
                .iter()
                .find(|(row, _)| *row == key)
                .map(|(_, message)| message.clone())
        };
        if let Some(offered) = offered {
            if offered.is_empty() {
                body.push(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("The driver offers no properties.")
                        .into_any_element(),
                );
            }
            for (index, property) in offered.iter().enumerate() {
                let row = form.property(&property.keyword);
                body.push(self.render_property_row(
                    index,
                    property,
                    row,
                    row.and_then(|row| issue_of(row.key)),
                    cx,
                ));
            }
        }
        let missing: Vec<&PropertyRow> = form
            .properties()
            .iter()
            .filter(|row| {
                offered.is_none_or(|offered| {
                    netmorph_core::driver::find(offered, &row.keyword).is_none()
                })
            })
            .collect();
        if !missing.is_empty() && offered.is_some() {
            body.push(
                div()
                    .pt_2()
                    .text_sm()
                    .child("Not offered by this driver")
                    .into_any_element(),
            );
        }
        for row in missing {
            body.push(self.render_stored_property(form, row, issue_of(row.key), cx));
        }
        body
    }

    /// A property of the driver: tick, name and value.
    fn render_property_row(
        &self,
        index: usize,
        property: &DriverProperty,
        row: Option<&PropertyRow>,
        issue: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let checked = row.is_some();
        let tick = {
            let property = property.clone();
            Checkbox::new(("driver-property", index))
                .checked(checked)
                .label(property.name.clone())
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    let checked = *checked;
                    this.change_editor(cx, |editor| {
                        editor
                            .adapter_form_mut()
                            .set_property_checked(&property, checked);
                    });
                }))
        };
        let value: AnyElement = match row {
            None => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(
                    property
                        .current()
                        .map(|value| property.show(value))
                        .unwrap_or_default(),
                )
                .into_any_element(),
            Some(row) => match &property.range {
                ValueRange::Choice(choices) => {
                    let entity = cx.entity();
                    let current = row.value.trim().to_owned();
                    let choices = choices.clone();
                    let property = property.clone();
                    Button::new(("driver-property-value", index))
                        .outline()
                        .small()
                        .label(property.show(&current))
                        .icon(IconName::ChevronDown)
                        .dropdown_menu(move |menu, _, _| {
                            choices.iter().fold(menu, |menu, choice| {
                                let entity = entity.clone();
                                let property = property.clone();
                                let value = choice.value.clone();
                                menu.item(
                                    PopupMenuItem::new(SharedString::from(choice.name.clone()))
                                        .checked(choice.value == current)
                                        .on_click(move |_, _, cx| {
                                            entity.update(cx, |this, cx| {
                                                this.change_editor(cx, |editor| {
                                                    editor
                                                        .adapter_form_mut()
                                                        .choose_property_value(&property, &value);
                                                });
                                            });
                                        }),
                                )
                            })
                        })
                        .into_any_element()
                }
                ValueRange::Number { min, max, step, .. } => {
                    let range = if *step > 1 {
                        format!("{min} – {max}, step {step}")
                    } else {
                        format!("{min} – {max}")
                    };
                    let form = self.state.editor().map(ProfileEditor::adapter_form);
                    h_flex()
                        .gap_2()
                        .items_center()
                        .children(form.map(|form| {
                            self.adapter_field_input(
                                form,
                                AdapterField::PropertyValue(row.key),
                                Some(100.),
                            )
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(range),
                        )
                        .into_any_element()
                }
                ValueRange::Text => {
                    let form = self.state.editor().map(ProfileEditor::adapter_form);
                    div()
                        .flex_1()
                        .children(form.map(|form| {
                            self.adapter_field_input(
                                form,
                                AdapterField::PropertyValue(row.key),
                                None,
                            )
                        }))
                        .into_any_element()
                }
            },
        };
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(tick))
                    .child(div().flex_none().max_w(px(240.)).child(value)),
            )
            .children(issue.map(|issue| div().text_xs().text_color(theme.warning).child(issue)))
            .into_any_element()
    }

    /// A stored property without the driver to offer it: name, value and
    /// "×".
    fn render_stored_property(
        &self,
        form: &AdapterForm,
        row: &PropertyRow,
        issue: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = row.key;
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(row.label().to_owned()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(row.keyword.clone()),
                            ),
                    )
                    .child(self.adapter_field_input(
                        form,
                        AdapterField::PropertyValue(key),
                        Some(140.),
                    ))
                    .child(
                        Button::new(("remove-driver-property", key_id(key)))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_editor(cx, |editor| {
                                    editor.adapter_form_mut().remove_property(key);
                                });
                            })),
                    ),
            )
            .children(issue.map(|issue| div().text_xs().text_color(theme.warning).child(issue)))
            .into_any_element()
    }

    /// Side panel of the protocol bindings: the bindings of the adapter,
    /// each unchanged, on or off, and below them the stored ones the
    /// adapter does not have.
    pub(super) fn render_bindings_panel(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let form = editor.adapter_form();
        let mut body = Vec::new();
        let info = self.state.driver().and_then(|result| result.as_ref().ok());
        let offered: Option<&[Binding]> = match info.map(|info| &info.bindings) {
            Some(Ok(bindings)) => Some(bindings),
            Some(Err(error)) => {
                body.push(
                    div()
                        .text_sm()
                        .text_color(theme.warning)
                        .child(format!("Cannot read the bindings: {error}"))
                        .into_any_element(),
                );
                None
            }
            None => None,
        };
        body.push(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(match info {
                    Some(info) => format!(
                        "Protocols and services bound to {}. Only those set to On or Off are \
                         switched on activation.",
                        info.adapter
                    ),
                    None => "Only the components set to On or Off are switched on activation."
                        .to_owned(),
                })
                .into_any_element(),
        );
        body.extend(self.driver_state_line(editor, "bindings of the adapter", cx));
        if let Some(offered) = offered {
            for (index, binding) in offered.iter().enumerate() {
                body.push(self.render_binding_row(index, binding, form, cx));
            }
        }
        let missing: Vec<_> = form
            .bindings()
            .iter()
            .filter(|value| {
                offered.is_none_or(|offered| {
                    netmorph_core::bindings::find(offered, &value.component).is_none()
                })
            })
            .cloned()
            .collect();
        if !missing.is_empty() && offered.is_some() {
            body.push(
                div()
                    .pt_2()
                    .text_sm()
                    .child("Not bound to this adapter")
                    .into_any_element(),
            );
        }
        for (index, value) in missing.into_iter().enumerate() {
            let binding = Binding {
                name: value
                    .name
                    .clone()
                    .unwrap_or_else(|| value.component.clone()),
                component: value.component.clone(),
                enabled: value.enabled,
            };
            let component = value.component.clone();
            body.push(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(self.binding_label(&binding, false, cx))
                    .child(self.binding_choice(
                        offered.map_or(index, |offered| offered.len() + index),
                        &binding,
                        Some(value.enabled),
                        false,
                        cx,
                    ))
                    .child(
                        Button::new(("remove-binding", index))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let component = component.clone();
                                this.change_editor(cx, move |editor| {
                                    editor.adapter_form_mut().remove_binding(&component);
                                });
                            })),
                    )
                    .into_any_element(),
            );
        }
        body
    }

    fn render_binding_row(
        &self,
        index: usize,
        binding: &Binding,
        form: &AdapterForm,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(self.binding_label(binding, true, cx))
            .child(self.binding_choice(index, binding, form.binding(&binding.component), true, cx))
            .into_any_element()
    }

    /// Name and component of a binding, with its state now if it is known.
    fn binding_label(&self, binding: &Binding, known: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let detail = if known {
            format!(
                "{}, {} now",
                binding.component,
                if binding.enabled { "on" } else { "off" }
            )
        } else {
            binding.component.clone()
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .child(div().text_sm().child(binding.name.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(detail),
            )
            .into_any_element()
    }

    /// The choice "Unchanged", "On" or "Off" of a binding; without
    /// "Unchanged" for one the adapter does not have.
    fn binding_choice(
        &self,
        index: usize,
        binding: &Binding,
        state: Option<bool>,
        unchanged: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let label = match state {
            None => "Unchanged",
            Some(true) => "On",
            Some(false) => "Off",
        };
        let binding = binding.clone();
        let options: Vec<(Option<bool>, &'static str)> = if unchanged {
            vec![
                (None, "Unchanged"),
                (Some(true), "On"),
                (Some(false), "Off"),
            ]
        } else {
            vec![(Some(true), "On"), (Some(false), "Off")]
        };
        div()
            .flex_none()
            .w(px(120.))
            .child(
                Button::new(("binding-state", index))
                    .outline()
                    .small()
                    .w_full()
                    .label(label)
                    .icon(IconName::ChevronDown)
                    .dropdown_menu(move |menu, _, _| {
                        options.iter().fold(menu, |menu, &(option, name)| {
                            let entity = entity.clone();
                            let binding = binding.clone();
                            menu.item(PopupMenuItem::new(name).checked(option == state).on_click(
                                move |_, _, cx| {
                                    let binding = binding.clone();
                                    entity.update(cx, |this, cx| {
                                        this.change_editor(cx, move |editor| {
                                            editor.adapter_form_mut().set_binding(&binding, option);
                                        });
                                    });
                                },
                            ))
                        })
                    }),
            )
            .into_any_element()
    }
}
