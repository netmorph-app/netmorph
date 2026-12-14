// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Printers and default printer of the user session through the print
//! spooler, and the option of Windows to manage the default printer.
//!
//! The option is the value `LegacyDefaultPrinterMode` of the user under
//! `Software\Microsoft\Windows NT\CurrentVersion\Windows`: 1 leaves the
//! default printer to the user, 0 or no value lets Windows make the printer
//! used last the default. The policy "Turn off Windows default printer
//! management" writes the same value.

use std::io;

use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, NO_ERROR, WIN32_ERROR,
};
use windows::Win32::Graphics::Printing::{
    EnumPrintersW, GetDefaultPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL,
    PRINTER_INFO_4W, SetDefaultPrinterW,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, PWSTR};

use netmorph_core::default_printer::PrinterState;

use super::util::{io_error, wide};

/// Key of the user with the option of Windows.
const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Windows";
/// Value of the option: 1 if the user manages the default printer.
const VALUE: &str = "LegacyDefaultPrinterMode";

/// The printers of the user, the default printer and who manages it.
pub(crate) fn read() -> io::Result<PrinterState> {
    Ok(PrinterState {
        printers: printers()?,
        default: default_printer()?,
        managed_by_windows: managed_by_windows()?,
    })
}

/// Names of the local printers and of the connections of the user to
/// printers of other computers, sorted. Level 4 reads them from the
/// registry without asking the other computers.
fn printers() -> io::Result<Vec<String>> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    // u64 elements align the buffer for PRINTER_INFO_4W.
    let mut buffer: Vec<u64> = Vec::new();
    loop {
        let (mut needed, mut count) = (0_u32, 0_u32);
        // SAFETY: The elements of buffer are plain integers, so the same
        // memory may be written as bytes; the slice covers exactly the
        // buffer and is not used after the call.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                buffer.as_mut_ptr().cast::<u8>(),
                buffer.len() * size_of::<u64>(),
            )
        };
        // SAFETY: bytes is writable for its length; needed and count are
        // writable. Without a name the printers of this computer are
        // listed.
        let listed = unsafe {
            EnumPrintersW(
                flags,
                PCWSTR::null(),
                4,
                Some(bytes),
                &raw mut needed,
                &raw mut count,
            )
        };
        match listed {
            Ok(()) => {
                // SAFETY: The call filled count entries at the start of
                // the buffer, which is aligned for them.
                let entries = unsafe {
                    std::slice::from_raw_parts(
                        buffer.as_ptr().cast::<PRINTER_INFO_4W>(),
                        count as usize,
                    )
                };
                let mut names: Vec<String> = entries
                    .iter()
                    .filter(|entry| !entry.pPrinterName.is_null())
                    // SAFETY: The name is a NUL-terminated string inside
                    // the buffer, which lives until the names are copied.
                    .map(|entry| unsafe { String::from_utf16_lossy(entry.pPrinterName.as_wide()) })
                    .collect();
                names.sort_by_key(|name| name.to_lowercase());
                names.dedup();
                return Ok(names);
            }
            Err(error)
                if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult()
                    && needed as usize > buffer.len() * size_of::<u64>() =>
            {
                buffer.resize((needed as usize).div_ceil(size_of::<u64>()), 0);
            }
            Err(error) => return Err(io_error(error)),
        }
    }
}

/// The default printer of the user; None if there is none.
fn default_printer() -> io::Result<Option<String>> {
    let mut buffer: Vec<u16> = Vec::new();
    loop {
        let mut size = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        let pointer = (!buffer.is_empty()).then_some(PWSTR(buffer.as_mut_ptr()));
        // SAFETY: The buffer, if given, is writable for size characters;
        // size is writable and receives the length needed with NUL.
        let read = unsafe { GetDefaultPrinterW(pointer, &raw mut size) };
        match read.ok() {
            Ok(()) => {
                let end = buffer
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(buffer.len());
                return Ok(Some(String::from_utf16_lossy(&buffer[..end])));
            }
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(None),
            Err(error)
                if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult()
                    && size as usize > buffer.len() =>
            {
                buffer.resize(size as usize, 0);
            }
            Err(error) => return Err(io_error(error)),
        }
    }
}

/// Makes an installed printer the default of the user.
pub(crate) fn set_default(printer: &str) -> io::Result<()> {
    let name = wide(printer);
    // SAFETY: name is NUL-terminated and lives for the whole call.
    unsafe { SetDefaultPrinterW(PCWSTR(name.as_ptr())) }
        .ok()
        .map_err(io_error)
}

/// Whether Windows manages the default printer of the user: unless the
/// value is 1.
fn managed_by_windows() -> io::Result<bool> {
    let key = wide(KEY);
    let value = wide(VALUE);
    let mut mode = 0_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: key and value are NUL-terminated; mode is writable for size
    // bytes, and only a DWORD is accepted.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut mode).cast()),
            Some(&raw mut size),
        )
    };
    match read {
        ERROR_FILE_NOT_FOUND => Ok(true),
        error => check(error).map(|()| mode != 1),
    }
}

/// Lets Windows manage the default printer of the user or stops it.
pub(crate) fn set_managed_by_windows(managed: bool) -> io::Result<()> {
    let key = wide(KEY);
    let value = wide(VALUE);
    let mode = u32::from(!managed);
    // SAFETY: key and value are NUL-terminated; mode is readable for the
    // size given.
    check(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            REG_DWORD.0,
            Some((&raw const mode).cast()),
            size_of::<u32>() as u32,
        )
    })
}

fn check(error: WIN32_ERROR) -> io::Result<()> {
    if error == NO_ERROR {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(error.0.cast_signed()))
    }
}
