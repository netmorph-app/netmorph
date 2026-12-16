// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reading single values of the registry.

use std::io;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, NO_ERROR, WIN32_ERROR};
use windows::Win32::System::Registry::{HKEY, REG_ROUTINE_FLAGS, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::PCWSTR;

use super::util::wide;

/// The text of a value, `None` if the key or the value does not exist.
/// Variables of the environment in a `REG_EXPAND_SZ` are replaced.
pub(super) fn read_text(root: HKEY, key: &str, value: &str) -> io::Result<Option<String>> {
    Ok(read_value(root, key, value, RRF_RT_REG_SZ)?.map(|data| {
        let text = String::from_utf16_lossy(&to_u16(&data));
        text.trim_end_matches('\0').to_owned()
    }))
}

/// The data of a value, `None` if the key or the value does not exist.
/// `kind` restricts the types that are read.
pub(super) fn read_value(
    root: HKEY,
    key: &str,
    value: &str,
    kind: REG_ROUTINE_FLAGS,
) -> io::Result<Option<Vec<u8>>> {
    let key = wide(key);
    let value = wide(value);
    let read = |data: Option<&mut Vec<u8>>, size: &mut u32| {
        let pointer = data.map(|data| data.as_mut_ptr().cast());
        // SAFETY: key and value are NUL-terminated; pointer, if given, has
        // room for size bytes.
        unsafe {
            RegGetValueW(
                root,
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

/// The error of a registry function as `io::Result`.
pub(super) fn check(error: WIN32_ERROR) -> io::Result<()> {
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
