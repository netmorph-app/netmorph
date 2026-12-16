// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Windows implementation.

pub(crate) mod adapter_details;
pub(crate) mod adapter_state;
pub(crate) mod adapters;
pub(crate) mod addresses;
pub(crate) mod autostart;
pub(crate) mod bindings;
mod cim;
pub(crate) mod conditions;
pub(crate) mod connections;
pub(crate) mod console;
pub(crate) mod data_protection;
pub(crate) mod default_printer;
pub(crate) mod dns;
pub(crate) mod driver;
mod driver_key;
pub(crate) mod elevation;
pub(crate) mod hosts;
pub(crate) mod http;
mod icmp;
pub(crate) mod interface_metric;
pub(crate) mod ipv4;
pub(crate) mod ipv6;
pub(crate) mod language;
pub(crate) mod mac_address;
pub(crate) mod netbios;
pub(crate) mod network_category;
pub(crate) mod network_drives;
pub(crate) mod password_prompt;
pub mod pipe;
pub(crate) mod policy;
mod processes;
pub(crate) mod programs;
pub(crate) mod proxy;
mod registry;
pub(crate) mod routes;
pub(crate) mod scanner;
pub mod scm;
pub(crate) mod script;
pub mod security;
pub(crate) mod sessions;
mod tcpip;
mod util;
pub(crate) mod wifi;
pub(crate) mod windows_pages;

use std::io;
use std::path::PathBuf;

use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramData};

use crate::PlatformInfo;

pub(crate) const INFO: PlatformInfo = PlatformInfo {
    name: "Windows",
    supported: true,
};

/// The known folder `ProgramData`, usually `C:\ProgramData`.
///
/// Taken from the shell rather than from the environment variable, which
/// the calling user can change.
pub(crate) fn shared_data_root() -> io::Result<PathBuf> {
    util::known_folder(&FOLDERID_ProgramData)
}

/// The known folder `LocalAppData` of the current user, usually
/// `C:\Users\<name>\AppData\Local`.
pub(crate) fn user_data_root() -> io::Result<PathBuf> {
    util::known_folder(&FOLDERID_LocalAppData)
}

/// Minutes the local time is ahead of UTC now, daylight saving time
/// included. 0 if the time zone cannot be read.
pub(crate) fn utc_offset_minutes() -> i32 {
    // Return values of GetTimeZoneInformation.
    const TIME_ZONE_ID_UNKNOWN: u32 = 0;
    const TIME_ZONE_ID_STANDARD: u32 = 1;
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;

    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: `zone` is a valid, writable TIME_ZONE_INFORMATION.
    let id = unsafe { GetTimeZoneInformation(&raw mut zone) };
    // UTC = local time + bias, in minutes.
    let bias = match id {
        TIME_ZONE_ID_DAYLIGHT => zone.Bias + zone.DaylightBias,
        TIME_ZONE_ID_STANDARD => zone.Bias + zone.StandardBias,
        // The zone has no daylight saving time.
        TIME_ZONE_ID_UNKNOWN => zone.Bias,
        _ => 0,
    };
    -bias
}
