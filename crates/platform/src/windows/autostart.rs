// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Start with Windows through the `Run` key of the current user.

use std::io;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, NO_ERROR, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::PCWSTR;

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
    let Some(command) = read_value(&keys.run, &keys.value, RRF_RT_REG_SZ)? else {
        return Ok(None);
    };
    let command = String::from_utf16_lossy(&to_u16(&command));
    let command = command.trim_end_matches('\0').to_owned();
    // The first byte of the approval is even when the entry may run, odd
    // when the user switched it off.
    let disabled_in_windows = read_value(&keys.approved, &keys.value, RRF_RT_REG_BINARY)?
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

fn read_value(
    key: &str,
    value: &str,
    kind: windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
) -> io::Result<Option<Vec<u8>>> {
    let key = wide(key);
    let value = wide(value);
    let read = |data: Option<&mut Vec<u8>>, size: &mut u32| {
        let pointer = data.map(|data| data.as_mut_ptr().cast());
        // SAFETY: key and value are NUL-terminated; pointer, if given, has
        // room for size bytes.
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(value.as_ptr()),
                kind,
                None,
                pointer,
                Some(size),
            )
        }
    };
    loop {
        let mut size = 0;
        match read(None, &mut size) {
            ERROR_FILE_NOT_FOUND => return Ok(None),
            error => check(error)?,
        }
        let mut data = vec![0_u8; size as usize];
        match read(Some(&mut data), &mut size) {
            // The value grew in between.
            ERROR_MORE_DATA => continue,
            ERROR_FILE_NOT_FOUND => return Ok(None),
            error => check(error)?,
        }
        data.truncate(size as usize);
        return Ok(Some(data));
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

fn check(error: WIN32_ERROR) -> io::Result<()> {
    if error == NO_ERROR {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(error.0.cast_signed()))
    }
}

fn to_u16(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect()
}
