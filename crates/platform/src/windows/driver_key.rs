// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The driver key of an adapter: the subkey of the network class key below
//! `HKLM\SYSTEM\CurrentControlSet\Control\Class` whose value
//! `NetCfgInstanceId` is the GUID of the adapter. It holds the values of
//! the advanced properties, `NetworkAddress` among them. Reading needs no
//! administrator rights, writing does.

use std::io;

use netmorph_i18n::tr;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, NO_ERROR, WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_ANY,
    RRF_RT_REG_SZ, RegCloseKey, RegDeleteKeyValueW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
    RegSetKeyValueW,
};
use windows::core::{PCWSTR, PWSTR};

use netmorph_core::adapter::AdapterId;

use super::util::wide;

/// The class key of network adapters.
const NET_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";

/// Path of the driver key of the adapter below `HKEY_LOCAL_MACHINE`.
pub(super) fn find(id: AdapterId) -> io::Result<String> {
    let guid = format!("{{{id}}}");
    let class = ClassKey::open()?;
    let mut index = 0;
    loop {
        let Some(name) = class.subkey(index)? else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                tr!("driver-key.the-driver-key-of-the"),
            ));
        };
        index += 1;
        let path = format!(r"{NET_CLASS}\{name}");
        // Subkeys such as "Properties" deny reading or lack the value.
        if read_string(&path, "NetCfgInstanceId")
            .ok()
            .flatten()
            .is_some_and(|instance| instance.eq_ignore_ascii_case(&guid))
        {
            return Ok(path);
        }
    }
}

/// The open class key, closed on drop.
struct ClassKey(HKEY);

impl ClassKey {
    fn open() -> io::Result<Self> {
        let path = wide(NET_CLASS);
        let mut key = HKEY::default();
        // SAFETY: path is NUL-terminated, key is writable.
        check(unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(path.as_ptr()),
                None,
                KEY_READ,
                &raw mut key,
            )
        })?;
        Ok(Self(key))
    }

    /// Name of subkey `index`, None after the last.
    fn subkey(&self, index: u32) -> io::Result<Option<String>> {
        // Key names have at most 255 characters.
        let mut name = [0_u16; 256];
        let mut length = u32::try_from(name.len()).unwrap_or(u32::MAX);
        // SAFETY: name has room for length characters, length is writable.
        match unsafe {
            RegEnumKeyExW(
                self.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &raw mut length,
                None,
                None,
                None,
                None,
            )
        } {
            ERROR_NO_MORE_ITEMS => Ok(None),
            error => {
                check(error)?;
                let length = usize::try_from(length)
                    .unwrap_or(name.len())
                    .min(name.len());
                Ok(Some(String::from_utf16_lossy(&name[..length])))
            }
        }
    }
}

impl Drop for ClassKey {
    fn drop(&mut self) {
        // SAFETY: The key was opened by RegOpenKeyExW and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// A string value of a key below `HKEY_LOCAL_MACHINE`; None if the value
/// does not exist.
pub(super) fn read_string(key: &str, value: &str) -> io::Result<Option<String>> {
    let key = wide(key);
    let value = wide(value);
    let read = |data: Option<&mut Vec<u16>>, size: &mut u32| {
        let pointer = data.map(|data| data.as_mut_ptr().cast());
        // SAFETY: key and value are NUL-terminated; pointer, if given, has
        // room for size bytes.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_REG_SZ,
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
        let mut data = vec![0_u16; (size as usize).div_ceil(2)];
        match read(Some(&mut data), &mut size) {
            // The value grew in between.
            ERROR_MORE_DATA => continue,
            ERROR_FILE_NOT_FOUND => return Ok(None),
            error => check(error)?,
        }
        data.truncate((size as usize) / 2);
        // RegGetValueW ends the string with a NUL. After expanding the
        // environment variables of a REG_EXPAND_SZ value, the size it reports
        // can include bytes behind the NUL.
        if let Some(end) = data.iter().position(|&unit| unit == 0) {
            data.truncate(end);
        }
        return Ok(Some(String::from_utf16_lossy(&data)));
    }
}

/// Writes a string value (`REG_SZ`) of a key below `HKEY_LOCAL_MACHINE`.
pub(super) fn write_string(key: &str, value: &str, text: &str) -> io::Result<()> {
    let key = wide(key);
    let value = wide(value);
    let data = wide(text);
    let size = u32::try_from(data.len() * 2).map_err(io::Error::other)?;
    // SAFETY: key, value and data are NUL-terminated; data has size bytes.
    check(unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            size,
        )
    })
}

/// Writes a value of a key below `HKEY_LOCAL_MACHINE` from text: as a
/// `REG_DWORD` if it exists as one and the text is a number, else as a
/// string.
pub(super) fn write_keeping_type(key: &str, value: &str, text: &str) -> io::Result<()> {
    let key_wide = wide(key);
    let value_wide = wide(value);
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: key and value are NUL-terminated, kind is writable; no data
    // is read.
    let found = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key_wide.as_ptr()),
            PCWSTR(value_wide.as_ptr()),
            RRF_RT_ANY,
            Some(&raw mut kind),
            None,
            None,
        )
    };
    if found == NO_ERROR
        && kind == REG_DWORD
        && let Ok(number) = text.trim().parse::<u32>()
    {
        let data = number.to_le_bytes();
        // SAFETY: key and value are NUL-terminated, data has 4 bytes.
        return check(unsafe {
            RegSetKeyValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key_wide.as_ptr()),
                PCWSTR(value_wide.as_ptr()),
                REG_DWORD.0,
                Some(data.as_ptr().cast()),
                4,
            )
        });
    }
    write_string(key, value, text)
}

/// Deletes a value of a key below `HKEY_LOCAL_MACHINE`; a missing value is
/// no error.
pub(super) fn delete_value(key: &str, value: &str) -> io::Result<()> {
    let key = wide(key);
    let value = wide(value);
    // SAFETY: key and value are NUL-terminated.
    match unsafe {
        RegDeleteKeyValueW(
            HKEY_LOCAL_MACHINE,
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
