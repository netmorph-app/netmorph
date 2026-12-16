// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Conditions for the automatic activation of a profile: the button below
//! the note that opens the side panel "Automation", and the panel with the
//! choice how the conditions are combined and a box per condition with its
//! kind and what the kind asks for. Kinds: `docs/automation.md#condition-types`.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputGroup;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div, px};
use netmorph_core::automation::{ConditionKind, MatchMode};
use netmorph_core::condition::Weekday;
use netmorph_i18n::tr;
use netmorph_ui::{
    AutomationForm, ConditionAdapter, ConditionField, ConditionRow, Panel, ProfileEditor, RowKey,
    category_choices, condition_adapters,
};

use super::{InputKey, MainView};
use crate::gui::text_input::text_input;

/// Width of the fields for a time and a signal strength.
const SHORT_WIDTH: f32 = 70.;

/// Every text field of the conditions with its text and placeholder.
pub(super) fn condition_fields(form: &AutomationForm) -> Vec<(InputKey, String, &'static str)> {
    form.text_fields()
        .into_iter()
        .map(|(field, text)| {
            (
                InputKey::Condition(field),
                text.to_owned(),
                field.placeholder(),
            )
        })
        .collect()
}

/// Text of the button: whether and with how many conditions the profile is
/// activated automatically.
fn button_label(automation: &AutomationForm) -> String {
    match (automation.rows().len(), automation.apply()) {
        (0, _) => tr!("automation.automation-no-conditions").to_owned(),
        (1, true) => tr!("automation.automation-1-condition").to_owned(),
        (count, true) => tr!("automation.automation-conditions", count),
        (_, false) => tr!("automation.automation-off").to_owned(),
    }
}

/// A number that tells the fields and rows of the conditions apart, for
/// the IDs of their elements.
fn field_id(field: ConditionField) -> usize {
    let kind = match field {
        ConditionField::Ssid(_) => 0,
        ConditionField::Bssid(_) => 1,
        ConditionField::Dbm(_) => 2,
        ConditionField::NetworkName(_) => 3,
        ConditionField::Mac(_) => 4,
        ConditionField::Host(_) => 5,
        ConditionField::VpnName(_) => 6,
        ConditionField::From(_) => 7,
        ConditionField::To(_) => 8,
        ConditionField::UserName(_) => 9,
    };
    row_id(field.key()).wrapping_mul(16).wrapping_add(kind)
}

fn row_id(key: RowKey) -> usize {
    usize::try_from(key).unwrap_or_default()
}

impl MainView {
    /// The button below the note that opens the side panel.
    pub(super) fn render_automation_button(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .child(
                Button::new("automation")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronRight)
                    .label(button_label(editor.automation()))
                    .tooltip(tr!("automation.conditions-that-activate-the-profile"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_editor(cx, |editor| editor.toggle_panel(Panel::Automation));
                    })),
            )
            .into_any_element()
    }

    /// The input of a text field of a condition, marked if its text cannot
    /// be read.
    fn condition_input(
        &self,
        form: &AutomationForm,
        field: ConditionField,
        width: Option<f32>,
    ) -> AnyElement {
        let Some((input, _)) = self.fields.inputs.get(&InputKey::Condition(field)) else {
            return div().into_any_element();
        };
        let group = InputGroup::new(("condition-field", field_id(field)))
            .small()
            .input(text_input(input))
            .invalid(form.field_error(field).is_some());
        match width {
            Some(width) => div().flex_none().w(px(width)).child(group),
            None => div().flex_1().min_w(px(120.)).child(group),
        }
        .into_any_element()
    }

    /// A button that opens a menu of choices and tells the editor the place
    /// of the one picked.
    fn condition_choice(
        id: (&'static str, usize),
        options: Vec<String>,
        selected: usize,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut ProfileEditor, usize) + Clone + 'static,
    ) -> AnyElement {
        let entity = cx.entity();
        Button::new(id)
            .outline()
            .small()
            .label(options.get(selected).cloned().unwrap_or_default())
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                options
                    .iter()
                    .enumerate()
                    .fold(menu, |menu, (position, option)| {
                        let entity = entity.clone();
                        let pick = pick.clone();
                        menu.item(
                            PopupMenuItem::new(option.clone())
                                .checked(position == selected)
                                .on_click(move |_, _, cx| {
                                    let pick = pick.clone();
                                    entity.update(cx, |this, cx| {
                                        this.change_editor(cx, |editor| pick(editor, position));
                                    });
                                }),
                        )
                    })
            })
            .into_any_element()
    }

    /// The choice of the state of a condition.
    fn condition_state(row: &ConditionRow, cx: &mut Context<Self>) -> AnyElement {
        let key = row.key;
        let (states, selected) = row.states();
        Self::condition_choice(
            ("condition-state", row_id(key)),
            states.into_iter().map(str::to_owned).collect(),
            selected,
            cx,
            move |editor, index| editor.automation_mut().set_state(key, index),
        )
    }

    /// What the kind of a condition asks for, in one or two lines.
    fn render_condition_content(
        &self,
        form: &AutomationForm,
        row: &ConditionRow,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let key = row.key;
        let line = || h_flex().w_full().flex_wrap().gap_2().items_center();
        let word = |text: &'static str| div().flex_none().text_sm().child(text);
        match row.kind {
            ConditionKind::Adapter => {
                let adapters = self.state.adapters();
                let (options, selected) =
                    condition_adapters(adapters.adapters(), adapters.hidden(), &row.adapter);
                let labels = options.iter().map(|option| option.label.clone()).collect();
                let adapter = Self::condition_choice(
                    ("condition-adapter", row_id(key)),
                    labels,
                    selected,
                    cx,
                    move |editor, index| {
                        if let Some(ConditionAdapter { reference, .. }) = options.get(index) {
                            editor.automation_mut().set_adapter(key, reference.clone());
                        }
                    },
                );
                vec![
                    line()
                        .child(adapter)
                        .child(word(tr!("automation.is")))
                        .child(Self::condition_state(row, cx))
                        .into_any_element(),
                ]
            }
            ConditionKind::Wifi => {
                let mut test = line()
                    .child(word(tr!("automation.is")))
                    .child(Self::condition_state(row, cx));
                if row.wifi.needs_dbm() {
                    test = test
                        .child(self.condition_input(
                            form,
                            ConditionField::Dbm(key),
                            Some(SHORT_WIDTH),
                        ))
                        .child(word("dBm"));
                }
                vec![
                    line()
                        .child(self.condition_input(form, ConditionField::Ssid(key), None))
                        .child(self.condition_input(form, ConditionField::Bssid(key), None))
                        .into_any_element(),
                    test.into_any_element(),
                ]
            }
            ConditionKind::Network => {
                let choices = category_choices();
                let selected = choices
                    .iter()
                    .position(|(category, _)| *category == row.category)
                    .unwrap_or(0);
                let category = Self::condition_choice(
                    ("condition-category", row_id(key)),
                    choices
                        .iter()
                        .map(|(_, label)| (*label).to_owned())
                        .collect(),
                    selected,
                    cx,
                    move |editor, index| {
                        if let Some((category, _)) = choices.get(index) {
                            editor.automation_mut().set_category(key, *category);
                        }
                    },
                );
                vec![
                    line()
                        .child(self.condition_input(form, ConditionField::NetworkName(key), None))
                        .child(category)
                        .into_any_element(),
                    line()
                        .child(word(tr!("automation.is")))
                        .child(Self::condition_state(row, cx))
                        .into_any_element(),
                ]
            }
            ConditionKind::Gateway | ConditionKind::Vpn => {
                let field = if row.kind == ConditionKind::Gateway {
                    ConditionField::Mac(key)
                } else {
                    ConditionField::VpnName(key)
                };
                vec![
                    line()
                        .child(self.condition_input(form, field, None))
                        .child(word(tr!("automation.is")))
                        .child(Self::condition_state(row, cx))
                        .into_any_element(),
                ]
            }
            ConditionKind::Ping => vec![
                line()
                    .child(self.condition_input(form, ConditionField::Host(key), None))
                    .child(Self::condition_state(row, cx))
                    .into_any_element(),
            ],
            ConditionKind::Time => {
                let days = Weekday::ALL.into_iter().map(|day| {
                    let button = Button::new(("condition-day", row_id(key) * 8 + day as usize))
                        .xsmall()
                        .label(day.label());
                    // A chosen day is filled, the others only outlined.
                    if row.days.contains(&day) {
                        button.primary()
                    } else {
                        button.outline()
                    }
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_editor(cx, |editor| {
                            editor.automation_mut().toggle_day(key, day);
                        });
                    }))
                });
                vec![
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_1()
                        .children(days)
                        .into_any_element(),
                    line()
                        .child(word(tr!("automation.from")))
                        .child(self.condition_input(
                            form,
                            ConditionField::From(key),
                            Some(SHORT_WIDTH),
                        ))
                        .child(word(tr!("automation.to")))
                        .child(self.condition_input(
                            form,
                            ConditionField::To(key),
                            Some(SHORT_WIDTH),
                        ))
                        .into_any_element(),
                ]
            }
            ConditionKind::User => vec![
                line()
                    .child(self.condition_input(form, ConditionField::UserName(key), None))
                    .child(word(tr!("automation.is-signed-in")))
                    .into_any_element(),
            ],
        }
    }

    /// The content of the side panel "Automation".
    pub(super) fn render_automation_panel(
        &self,
        editor: &ProfileEditor,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let form = editor.automation();
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr!("automation.while-activate-automatically-is-on"))
                .into_any_element(),
        ];
        let mode = form.match_mode();
        body.push(
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(div().child(tr!("automation.met-with")))
                .child(Self::condition_choice(
                    ("match-mode", 0),
                    MatchMode::ALL
                        .iter()
                        .map(|mode| mode.label().to_owned())
                        .collect(),
                    MatchMode::ALL
                        .iter()
                        .position(|&choice| choice == mode)
                        .unwrap_or(0),
                    cx,
                    |editor, index| {
                        if let Some(&mode) = MatchMode::ALL.get(index) {
                            editor.set_match_mode(mode);
                        }
                    },
                ))
                .into_any_element(),
        );
        for row in form.rows() {
            let key = row.key;
            let kind = Self::condition_choice(
                ("condition-kind", row_id(key)),
                ConditionKind::ALL
                    .iter()
                    .map(|kind| kind.label().to_owned())
                    .collect(),
                ConditionKind::ALL
                    .iter()
                    .position(|&kind| kind == row.kind)
                    .unwrap_or(0),
                cx,
                move |editor, index| {
                    if let Some(&kind) = ConditionKind::ALL.get(index) {
                        editor.automation_mut().set_kind(key, kind);
                    }
                },
            );
            body.push(
                v_flex()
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
                            .child(kind)
                            .child(div().flex_1())
                            .child(
                                Button::new(("remove-condition", row_id(key)))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip(tr!("common.remove"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.change_editor(cx, |editor| {
                                            editor.automation_mut().remove(key);
                                        });
                                    })),
                            ),
                    )
                    .children(self.render_condition_content(form, row, cx))
                    .children(
                        form.row_error(key)
                            .map(|error| div().text_xs().text_color(theme.danger).child(error)),
                    )
                    .into_any_element(),
            );
        }
        let entity = cx.entity();
        body.push(
            h_flex()
                .child(
                    Button::new("add-condition")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label(tr!("automation.condition"))
                        .disabled(!form.can_add())
                        .dropdown_menu(move |menu, _, _| {
                            ConditionKind::ALL.iter().fold(menu, |menu, &kind| {
                                let entity = entity.clone();
                                menu.item(PopupMenuItem::new(kind.label()).on_click(
                                    move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.change_editor(cx, |editor| {
                                                editor.add_condition(kind);
                                            });
                                        });
                                    },
                                ))
                            })
                        }),
                )
                .into_any_element(),
        );
        if form.rows().is_empty() {
            body.push(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr!("automation.without-a-condition-the-profile"))
                    .into_any_element(),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_counts_the_conditions() {
        let mut automation = AutomationForm::default();
        assert_eq!(button_label(&automation), "Automation: no conditions");
        automation.add(ConditionKind::Adapter);
        assert_eq!(button_label(&automation), "Automation: 1 condition");
        automation.add(ConditionKind::Time);
        assert_eq!(button_label(&automation), "Automation: 2 conditions");
        automation.set_apply(false);
        assert_eq!(button_label(&automation), "Automation: off");
    }

    #[test]
    fn fields_of_different_rows_and_kinds_have_different_ids() {
        let mut form = AutomationForm::default();
        let wifi = form.add(ConditionKind::Wifi).unwrap();
        let time = form.add(ConditionKind::Time).unwrap();
        let fields = condition_fields(&form);
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].2, "name (SSID)");
        assert_eq!(fields[2].1, "08:00");
        let mut ids: Vec<usize> = [
            ConditionField::Ssid(wifi),
            ConditionField::Bssid(wifi),
            ConditionField::From(time),
            ConditionField::To(time),
            ConditionField::Ssid(time),
        ]
        .into_iter()
        .map(field_id)
        .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 5);
    }
}
