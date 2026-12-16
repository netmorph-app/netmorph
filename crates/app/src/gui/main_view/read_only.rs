// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! View of a profile that is provided centrally, in place of the editor:
//! what it does as text, "Duplicate" and "Activate".

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use netmorph_i18n::tr;
use netmorph_ui::{ProfileDetails, SubprofileDetails};

use super::MainView;

impl MainView {
    pub(super) fn render_read_only(
        &self,
        profile: &ProfileDetails,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = |text: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let head = h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_3()
            .gap_3()
            .items_start()
            .border_b_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(profile.name.clone()),
                    )
                    .children(
                        profile
                            .note
                            .lines()
                            .map(|line| muted(line.to_owned()))
                            .collect::<Vec<_>>(),
                    )
                    .children(
                        profile
                            .automation
                            .as_ref()
                            .map(|conditions| muted(tr!("read-only.automatic", conditions))),
                    ),
            )
            .child(
                Button::new("duplicate")
                    .label(tr!("common.duplicate"))
                    .tooltip(tr!("read-only.add-a-copy-that-can"))
                    .disabled(self.state.is_saving() || !self.state.service_connected())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(id) = this.state.profiles().selected_profile() {
                            this.state.request_copy(id);
                        }
                        this.flush(cx);
                    })),
            )
            .child(
                Button::new("activate")
                    .primary()
                    .icon(IconName::Play)
                    .label(tr!("common.activate"))
                    .loading(self.state.activation().is_some())
                    .disabled(!self.state.can_activate())
                    .tooltip(tr!("common.activate-profile", name = profile.name))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.request_activate();
                        this.flush(cx);
                    })),
            );
        let note = h_flex()
            .flex_none()
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .text_sm()
            .border_b_1()
            .border_color(theme.border)
            .text_color(theme.muted_foreground)
            .child(gpui_kit::component::Icon::new(IconName::Lock))
            .child(tr!("read-only.this-profile-is-provided-centrally"));
        let subprofile = |subprofile: &SubprofileDetails| {
            v_flex()
                .w_full()
                .p_3()
                .gap_1()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .when(!subprofile.applies, |card| card.opacity(0.5))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if subprofile.applies {
                            subprofile.title.clone()
                        } else {
                            tr!("read-only.title-not-applied", title = subprofile.title)
                        }),
                )
                .children(
                    subprofile
                        .settings
                        .is_empty()
                        .then(|| muted(tr!("common.sets-nothing").to_owned())),
                )
                .children(subprofile.settings.iter().map(|(text, applies)| {
                    if *applies {
                        div().text_sm().child(text.clone())
                    } else {
                        muted(tr!("read-only.text-not-applied", text))
                    }
                }))
        };
        v_flex()
            .size_full()
            .child(head)
            .child(note)
            .child(
                v_flex()
                    .id("read-only")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .overflow_y_scroll()
                    .children(
                        profile
                            .subprofiles
                            .is_empty()
                            .then(|| muted(tr!("common.sets-nothing").to_owned())),
                    )
                    .children(profile.subprofiles.iter().map(subprofile)),
            )
            .into_any_element()
    }
}
