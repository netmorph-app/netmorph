// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Overview right of the tree when a group or several items are selected:
//! a row per profile with what it sets and how often it was activated. A
//! click on a row selects the profile, "Activate" activates it.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use netmorph_core::profile::ItemId;
use netmorph_i18n::tr;
use netmorph_ui::OverviewRow;

use super::MainView;

impl MainView {
    pub(super) fn render_group_overview(
        &self,
        group: ItemId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self
            .state
            .profiles()
            .find_group(group)
            .map(|group| group.name.clone())
            .unwrap_or_default();
        let rows = self.state.group_overview(group);
        if self.state.profiles().is_central(group) {
            let note = div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr!("common.provided-centrally-read-only"))
                .into_any_element();
            let empty = tr!("overview.the-group-has-no-profiles");
            return self.render_overview(name, Some(note), rows, empty, cx);
        }
        let rename = Button::new("rename-group")
            .ghost()
            .label(tr!("common.rename"))
            .tooltip(tr!("overview.rename-the-group-f2"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.request_rename(group);
                this.flush(cx);
            }))
            .into_any_element();
        let empty = tr!("overview.the-group-has-no-profiles-drag");
        self.render_overview(name, Some(rename), rows, empty, cx)
    }

    pub(super) fn render_selection_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.state.profiles().selection().len();
        let rows = self.state.selection_overview();
        self.render_overview(
            tr!("overview.items-selected", count),
            None,
            rows,
            tr!("overview.the-selected-groups-have-no"),
            cx,
        )
    }

    fn render_overview(
        &self,
        title: String,
        action: Option<AnyElement>,
        rows: Vec<OverviewRow>,
        empty: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let can_activate = self.state.activation().is_none() && self.state.service_connected();
        let active = self.state.active_profile();
        let count = rows.len();
        let items: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let id = row.id;
                let activations = match (row.activations, &row.last_activated) {
                    (0, _) => tr!("overview.never-activated").to_owned(),
                    (1, Some(last)) => tr!("overview.1-activation", last),
                    (count, Some(last)) => tr!("overview.activations-last", count, last),
                    (count, None) => tr!("overview.activations", count),
                };
                h_flex()
                    .id(("overview-row", index))
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .items_start()
                    .rounded(px(6.))
                    .hover(|row| row.bg(theme.accent))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.request_select(id);
                        this.flush(cx);
                    }))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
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
                                    }))
                                    .children((active == Some(id)).then(|| {
                                        div()
                                            .text_xs()
                                            .text_color(theme.success)
                                            .child(tr!("common.active"))
                                    })),
                            )
                            .child(div().text_sm().text_color(theme.muted_foreground).child(
                                if row.summary.is_empty() {
                                    tr!("common.sets-nothing").to_owned()
                                } else {
                                    row.summary.clone()
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(activations),
                            ),
                    )
                    .child(
                        Button::new(("overview-activate", index))
                            .small()
                            .icon(IconName::Play)
                            .tooltip(tr!("common.activate-profile", name = row.name))
                            .disabled(!can_activate)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.state.activate_profile(id);
                                this.flush(cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        v_flex()
            .size_full()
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
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(match count {
                                1 => tr!("common.1-profile").to_owned(),
                                count => tr!("common.count-profiles", count),
                            }),
                    )
                    .child(div().flex_1())
                    .children(action),
            )
            .child(
                v_flex()
                    .id("overview")
                    .flex_1()
                    .min_h_0()
                    .p_2()
                    .gap_1()
                    .overflow_y_scroll()
                    .children(items)
                    .children((count == 0).then(|| {
                        div()
                            .p_2()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(empty)
                    })),
            )
            .into_any_element()
    }
}
