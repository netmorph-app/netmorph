// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Side panels of the two proxies under "Further settings": the proxy of
//! Windows for the user with automatic detection, setup script and proxy
//! server, and the proxy server of WinHTTP for the computer.
//! Design: `docs/workplace.md#setting-proxy`.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use netmorph_i18n::tr;
use netmorph_ui::{TcpipField, TcpipForm, TcpipSetting};

use super::MainView;

/// Width of the field of the port, in logical pixels.
const PORT_WIDTH: f32 = 84.;

impl MainView {
    /// Panel of the proxy of the user.
    pub(super) fn render_proxy_panel(
        &self,
        form: &TcpipForm,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr!("proxy.proxy-of-windows-for-the"))
                .into_any_element(),
            Checkbox::new("proxy-auto-detect")
                .label(tr!("proxy.detect-the-settings-automatically"))
                .checked(form.proxy_auto_detect())
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    let checked = *checked;
                    this.change_editor(cx, |editor| {
                        editor.tcpip_mut().set_proxy_auto_detect(checked);
                    });
                }))
                .into_any_element(),
            v_flex()
                .gap_1()
                .child(div().text_sm().child(tr!("proxy.setup-script")))
                .child(self.tcpip_field_input(form, TcpipField::ProxyScript, None))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!("proxy.address-of-a-pac-file")),
                )
                .into_any_element(),
        ];
        body.extend(self.render_server_fields(
            form,
            TcpipSetting::Proxy,
            [
                TcpipField::ProxyAddress,
                TcpipField::ProxyPort,
                TcpipField::ProxyExceptions,
            ],
            cx,
        ));
        body
    }

    /// Panel of the proxy of WinHTTP.
    pub(super) fn render_winhttp_panel(
        &self,
        form: &TcpipForm,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr!("proxy.proxy-of-winhttp-for-the"))
                .into_any_element(),
        ];
        body.extend(self.render_server_fields(
            form,
            TcpipSetting::WinhttpProxy,
            [
                TcpipField::WinhttpAddress,
                TcpipField::WinhttpPort,
                TcpipField::WinhttpExceptions,
            ],
            cx,
        ));
        body
    }

    /// Address, port and exceptions of a proxy server.
    fn render_server_fields(
        &self,
        form: &TcpipForm,
        setting: TcpipSetting,
        [address, port, exceptions]: [TcpipField; 3],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let port_error = form.field_error(port);
        let id = match setting {
            TcpipSetting::WinhttpProxy => "winhttp-bypass-local",
            _ => "proxy-bypass-local",
        };
        vec![
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .text_sm()
                        .child(div().flex_1().min_w_0().child(tr!("proxy.proxy-server")))
                        .child(div().flex_none().w(px(PORT_WIDTH)).child(tr!("proxy.port"))),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(self.tcpip_field_input(form, address, None))
                        .child(self.tcpip_field_input(form, port, Some(PORT_WIDTH))),
                )
                .children(port_error.map(|message| {
                    div()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(tr!("common.port", message))
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!("proxy.empty-for-no-proxy-server")),
                )
                .into_any_element(),
            v_flex()
                .gap_1()
                .child(div().text_sm().child(tr!("proxy.exceptions")))
                .child(self.tcpip_field_input(form, exceptions, None))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!("proxy.addresses-reached-without-the-proxy")),
                )
                .into_any_element(),
            Checkbox::new(id)
                .label(tr!("proxy.reach-names-without-a-dot"))
                .checked(form.bypass_local(setting))
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    let checked = *checked;
                    this.change_editor(cx, |editor| {
                        editor.tcpip_mut().set_bypass_local(setting, checked);
                    });
                }))
                .into_any_element(),
        ]
    }
}
