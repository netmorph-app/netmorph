// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Start with Windows through the `Run` key of the current user.

use std::io;

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_BINARY, RegDeleteKeyValueW,
    RegSetKeyValueW,
};
use windows::core::PCWSTR;

use super::registry::{check, read_text, read_value};
use super::util::wide;
use crate::autostart::{AutostartEntry, VALUE_NAME};

/// Keys below `HKEY_CURRENT_USER` and the name of the value. The tests use
/// keys of their own.
#[derive(Debug, Clone)]
pub(crate) struct Keys {
    pub(crate) run: String,
    pub(crate) approved: String,
    pub(crate) value: String,
}

impl Keys {
    /// The keys Windows reads at logon.
    pub(crate) fn current_user() -> Self {
        Self {
            run: r"Software\Microsoft\Windows\CurrentVersion\Run".to_owned(),
            approved: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
                .to_owned(),
            value: VALUE_NAME.to_owned(),
        }
    }
}

pub(crate) fn read(keys: &Keys) -> io::Result<Option<AutostartEntry>> {
    read_below(HKEY_CURRENT_USER, keys)
}

/// The entry for all users, in the keys of the same names below
/// `HKEY_LOCAL_MACHINE`.
pub(crate) fn read_all_users(keys: &Keys) -> io::Result<Option<AutostartEntry>> {
    read_below(HKEY_LOCAL_MACHINE, keys)
}

fn read_below(root: HKEY, keys: &Keys) -> io::Result<Option<AutostartEntry>> {
    let Some(command) = read_text(root, &keys.run, &keys.value)? else {
        return Ok(None);
    };
    // The first byte of the approval is even when the entry may run, odd
    // when the user switched it off.
    let disabled_in_windows = read_value(root, &keys.approved, &keys.value, RRF_RT_REG_BINARY)?
        .and_then(|data| data.first().copied())
        .is_some_and(|flags| flags % 2 == 1);
    Ok(Some(AutostartEntry {
        command,
        disabled_in_windows,
    }))
}

pub(crate) fn enable(keys: &Keys, command: &str) -> io::Result<()> {
    let data: Vec<u8> = wide(command)
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    set_value(&keys.run, &keys.value, REG_SZ.0, &data)?;
    delete_value(&keys.approved, &keys.value)
}

pub(crate) fn disable(keys: &Keys) -> io::Result<()> {
    delete_value(&keys.run, &keys.value)?;
    delete_value(&keys.approved, &keys.value)
}

/// Sets the approval as the startup apps of Windows do, for the tests.
#[cfg(test)]
pub(crate) fn set_approved(keys: &Keys, approved: bool) -> io::Result<()> {
    use windows::Win32::System::Registry::REG_BINARY;
    let mut data = [0_u8; 12];
    data[0] = if approved { 2 } else { 3 };
    set_value(&keys.approved, &keys.value, REG_BINARY.0, &data)
}

/// Removes a key of the tests with everything below it.
#[cfg(test)]
pub(crate) fn delete_tree(key: &str) -> io::Result<()> {
    use windows::Win32::System::Registry::RegDeleteTreeW;
    let key = wide(key);
    // SAFETY: The key name is NUL-terminated. RegDeleteTreeW leaves the key
    // itself, which is deleted afterwards.
    check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) })?;
    let name = String::from_utf16_lossy(&key[..key.len() - 1]);
    delete_key(&name)
}

#[cfg(test)]
fn delete_key(key: &str) -> io::Result<()> {
    use windows::Win32::System::Registry::RegDeleteKeyW;
    let key = wide(key);
    // SAFETY: The key name is NUL-terminated.
    match unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr())) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        error => check(error),
    }
}

fn set_value(key: &str, value: &str, kind: u32, data: &[u8]) -> io::Result<()> {
    let key = wide(key);
    let value = wide(value);
    let size = u32::try_from(data.len()).map_err(io::Error::other)?;
    // SAFETY: key and value are NUL-terminated, data has size bytes. The
    // key is created if it does not exist.
    check(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            kind,
            Some(data.as_ptr().cast()),
            size,
        )
    })
}

/// Deletes a value; a missing value or key is no error.
fn delete_value(key: &str, value: &str) -> io::Result<()> {
    let key = wide(key);
    let value = wide(value);
    // SAFETY: key and value are NUL-terminated.
    match unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
        )
    } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        error => check(error),
    }
}
