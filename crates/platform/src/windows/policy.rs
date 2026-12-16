// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Policies in the registry.

use std::io;

use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

use super::registry;

/// Key of the policies, writable for administrators only.
const KEY: &str = r"SOFTWARE\Policies\netmorph";

pub(crate) fn read_text(name: &str) -> io::Result<Option<String>> {
    registry::read_text(HKEY_LOCAL_MACHINE, KEY, name)
}

pub(crate) fn read_number(name: &str) -> io::Result<Option<u32>> {
    let data = registry::read_value(HKEY_LOCAL_MACHINE, KEY, name, RRF_RT_REG_DWORD)?;
    Ok(data
        .and_then(|data| data.try_into().ok())
        .map(u32::from_le_bytes))
}
