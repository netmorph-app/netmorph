// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! NetBIOS over TCP/IP through the CIM class
//! `Win32_NetworkAdapterConfiguration`: the property `TcpipNetbiosOptions`
//! and the method `SetTcpipNetbios`. Return value 1 of the method means
//! success with a restart needed.

use std::io;

use netmorph_i18n::tr;
use serde::Deserialize;
use wmi::Variant;

use netmorph_core::adapter::AdapterId;
use netmorph_core::netbios::NetbiosMode;

use super::cim::{CIMV2, call, cim_error, connect, context};

const CLASS: &str = "Win32_NetworkAdapterConfiguration";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ConfigurationRow {
    index: Option<u32>,
    tcpip_netbios_options: Option<u32>,
}

/// The configuration of the adapter: its index and its options, None if
/// TCP/IP is not bound to it.
fn configuration(cim: &wmi::WMIConnection, id: AdapterId) -> io::Result<(u32, Option<u32>)> {
    // CIM writes the GUID in braces and upper case.
    let guid = format!("{{{id}}}").to_uppercase();
    let rows: Vec<ConfigurationRow> = cim
        .raw_query(format!(
            "SELECT Index, TcpipNetbiosOptions FROM {CLASS} WHERE SettingID = '{guid}'"
        ))
        .map_err(cim_error)?;
    let row = rows.into_iter().next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            tr!("netbios.the-adapter-has-no-tcp"),
        )
    })?;
    let index = row
        .index
        .ok_or_else(|| io::Error::other(tr!("netbios.the-configuration-of-the-adapter")))?;
    Ok((index, row.tcpip_netbios_options))
}

/// Reads whether the adapter uses NetBIOS over TCP/IP.
pub(crate) fn read(id: AdapterId) -> io::Result<NetbiosMode> {
    let cim = connect(CIMV2)?;
    let (_, options) =
        configuration(&cim, id).map_err(|error| context(tr!("netbios.reading-netbios"), error))?;
    match options {
        Some(0) => Ok(NetbiosMode::Default),
        Some(1) => Ok(NetbiosMode::Enabled),
        Some(2) => Ok(NetbiosMode::Disabled),
        Some(other) => Err(io::Error::other(tr!(
            "netbios.unknown-netbios-setting",
            kind = other
        ))),
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            tr!("netbios.tcp-ip-is-not-bound"),
        )),
    }
}

/// Sets NetBIOS over TCP/IP. Returns whether Windows needs a restart.
pub(crate) fn write(id: AdapterId, mode: NetbiosMode) -> io::Result<bool> {
    let action = tr!("netbios.setting-netbios");
    let cim = connect(CIMV2)?;
    let (index, _) = configuration(&cim, id).map_err(|error| context(action, error))?;
    let options: i32 = match mode {
        NetbiosMode::Default => 0,
        NetbiosMode::Enabled => 1,
        NetbiosMode::Disabled => 2,
    };
    let code = call(
        &cim,
        CLASS,
        &format!("{CLASS}.Index={index}"),
        "SetTcpipNetbios",
        // uint32 travels as VT_I4.
        &[("TcpipNetbiosOptions", Variant::I4(options))],
    )
    .map_err(|error| context(action, error))?;
    match code {
        0 => Ok(false),
        1 => Ok(true),
        84 => Err(io::Error::other(tr!(
            "netbios.ip-is-not-enabled-on",
            action
        ))),
        91 => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        code => Err(io::Error::other(tr!(
            "netbios.settcpipnetbios-returned",
            action,
            class = CLASS,
            code
        ))),
    }
}
