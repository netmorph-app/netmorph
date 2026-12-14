// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Area "Automation": the main switch, what the automation does right now,
//! every profile with conditions in the order of its precedence with a mark
//! per profile and condition, and the newest lines of the log. A click on a
//! profile opens it in the area "Profiles".

use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use netmorph_core::log::Level;
use netmorph_ui::{AUTOMATION_LABEL, AutomationRow, Light};

use super::MainView;

/// Width of the word beside the mark of a condition.
const STATE_WIDTH: f32 = 62.;

/// Height of the log below the profiles.
const LOG_HEIGHT: f32 = 170.;

fn light_color(light: Light, theme: &Theme) -> Hsla {
    match light {
        Light::Met => theme.success,
        Light::NotMet => theme.danger,
        Light::Unknown => theme.warning,
        Light::Irrelevant => theme.muted_foreground.opacity(0.6),
    }
}

/// What a mark means, for its tooltip and for readers who cannot tell the
/// colors apart.
fn light_text(light: Light) -> &'static str {
    match light {
        Light::Met => "met",
        Light::NotMet => "not met",
        Light::Unknown => "unknown",
        Light::Irrelevant => "irrelevant",
    }
}

fn dot(light: Light, size: f32, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .bg(light_color(light, theme))
}

impl MainView {
    fn render_automation_row(
        &self,
        index: usize,
        row: &AutomationRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = row.id;
        let state = match &row.note {
            Some(note) => format!("{}. {note}", row.state),
            None => row.state.clone(),
        };
        let conditions = row.conditions.iter().map(|condition| {
            h_flex()
                .gap_2()
                .items_center()
                .text_sm()
                .child(dot(condition.light, 7., &theme))
                .child(
                    div()
                        .flex_none()
                        .w(px(STATE_WIDTH))
                        .text_xs()
                        .text_color(light_color(condition.light, &theme))
                        .child(light_text(condition.light)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(condition.light == Light::Irrelevant, |text| {
                            text.text_color(theme.muted_foreground)
                        })
                        .child(condition.text.clone()),
                )
        });
        h_flex()
            .id(("automation-row", index))
            .w_full()
            .px_3()
            .py_2()
            .gap_3()
            .items_start()
            .rounded(px(6.))
            .hover(|row| row.bg(theme.accent))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.show_profile(id);
                this.flush(cx);
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(22.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("{}.", index + 1)),
            )
            .child(div().pt(px(5.)).child(dot(row.light, 11., &theme)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_baseline()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(row.name.clone()),
                            )
                            .children((!row.path.is_empty()).then(|| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(row.path.clone())
                            })),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(light_color(row.light, &theme))
                            .child(state),
                    )
                    .children(row.combined.map(|combined| {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{combined}:"))
                    }))
                    .children(conditions),
            )
            .into_any_element()
    }

    fn render_automation_log(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let log = self.state.automation().log();
        let empty = log.len() == 0;
        let rows: Vec<_> = log
            .enumerate()
            .map(|(index, row)| {
                let color = match row.level {
                    Level::Error => theme.danger,
                    Level::Warning => theme.warning,
                    Level::Info | Level::Debug => theme.foreground,
                };
                h_flex()
                    .id(("automation-log-row", index))
                    .w_full()
                    .gap_3()
                    .px_3()
                    .py(px(2.))
                    .text_sm()
                    .items_start()
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child(row.time.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(color)
                            .child(row.text.clone()),
                    )
            })
            .collect();
        v_flex()
            .flex_none()
            .w_full()
            .h(px(LOG_HEIGHT))
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Log of the automation, newest first"),
            )
            .child(
                v_flex()
                    .id("automation-log")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .px_3()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Nothing in the log yet."),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn render_automation_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let overview = self.state.automation().overview().clone();
        let rows: Vec<AnyElement> = overview
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_automation_row(index, row, cx))
            .collect();
        let without = match overview.without {
            0 => None,
            1 => Some("1 profile has no conditions.".to_owned()),
            count => Some(format!("{count} profiles have no conditions.")),
        };
        let empty = rows.is_empty();
        v_flex()
            .flex_1()
            .size_full()
            .min_w_0()
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .px_4()
                    .py_3()
                    .gap_3()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Automation"),
                    )
                    .child(div().flex_1())
                    .child(div().text_sm().child(AUTOMATION_LABEL))
                    .child(
                        Switch::new("automation-area-switch")
                            .checked(self.automation_on)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.set_automation(*checked, cx);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_none()
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .when(!overview.on, |text| text.text_color(theme.muted_foreground))
                            .child(overview.headline.clone()),
                    )
                    .children(overview.problems.iter().map(|problem| {
                        div()
                            .text_sm()
                            .text_color(theme.warning)
                            .child(problem.clone())
                    }))
                    .children(
                        self.settings_error
                            .clone()
                            .map(|error| div().text_sm().text_color(theme.danger).child(error)),
                    ),
            )
            .child(
                v_flex()
                    .id("automation-profiles")
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .gap_1()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .p_2()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(
                                    "No profile has conditions. Open a profile and choose \
                                     \"Automation\" below its note to add some.",
                                ),
                        )
                    })
                    .when(!empty, |list| {
                        list.child(
                            div()
                                .px_3()
                                .pt_2()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "The first profile whose conditions are met is activated. \
                                     The order is the one of the profile tree without sorting.{}",
                                    without.map(|text| format!(" {text}")).unwrap_or_default()
                                )),
                        )
                    }),
            )
            .child(self.render_automation_log(cx))
            .into_any_element()
    }
}
