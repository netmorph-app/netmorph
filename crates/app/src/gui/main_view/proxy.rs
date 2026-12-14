// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Side panels of the two proxies under "Further settings": the proxy of
//! Windows for the user with automatic detection, setup script and proxy
//! server, and the proxy server of WinHTTP for the computer.
//! Design: `docs/workplace.md#setting-proxy`.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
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
                .child(
                    "Proxy of Windows for the user who activates. Every part is switched on or \
                     off as set here; with nothing set the connection is direct. Programs take \
                     the change over without signing in again.",
                )
                .into_any_element(),
            Checkbox::new("proxy-auto-detect")
                .label("Detect the settings automatically")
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
                .child(div().text_sm().child("Setup script"))
                .child(self.tcpip_field_input(form, TcpipField::ProxyScript, None))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Address of a PAC file. Empty for no script."),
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
                .child(
                    "Proxy of WinHTTP for the whole computer, as \"netsh winhttp show proxy\" \
                     shows it. Services use it; browsers use the proxy of the user. Without a \
                     server the connection is direct.",
                )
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
                        .child(div().flex_1().min_w_0().child("Proxy server"))
                        .child(div().flex_none().w(px(PORT_WIDTH)).child("Port")),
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
                        .child(format!("Port: {message}"))
                }))
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    "Empty for no proxy server. One server per protocol goes whole into the \
                     first field, e.g. http=proxy:8080;https=proxy:8443.",
                ))
                .into_any_element(),
            v_flex()
                .gap_1()
                .child(div().text_sm().child("Exceptions"))
                .child(self.tcpip_field_input(form, exceptions, None))
                .child(
                    div().text_xs().text_color(theme.muted_foreground).child(
                        "Addresses reached without the proxy server, separated by semicolons.",
                    ),
                )
                .into_any_element(),
            Checkbox::new(id)
                .label("Reach names without a dot without the proxy server")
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
