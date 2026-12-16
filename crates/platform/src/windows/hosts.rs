// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The hosts file and the DNS cache.
//!
//! The folder of the hosts file is the registry value `DataBasePath` of the
//! TCP/IP parameters, usually `%SystemRoot%\System32\drivers\etc`. A new
//! content goes to a file next to it first, which then replaces the hosts
//! file with `ReplaceFileW`; that keeps the permissions and attributes of
//! the hosts file. While another process keeps the file open, the content
//! is written into the file itself after a few attempts. The DNS cache is cleared with the method `Clear` of the
//! CIM class `MSFT_DnsClientCache`, which `Clear-DnsClientCache` uses as
//! well.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use netmorph_i18n::tr;
use windows::Win32::Foundation::{ERROR_SHARING_VIOLATION, ERROR_UNABLE_TO_REMOVE_REPLACED};
use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::core::PCWSTR;
use wmi::Variant;

use super::cim::{STANDARD_CIMV2, cim_error, connect, context};
use super::driver_key::read_string;
use super::util::{io_error, wide};

/// Key of the TCP/IP parameters below `HKEY_LOCAL_MACHINE`.
const TCPIP_PARAMETERS: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters";

/// Path of the hosts file.
pub(crate) fn path() -> io::Result<PathBuf> {
    // RegGetValueW expands the environment variables of the value.
    let folder = match read_string(TCPIP_PARAMETERS, "DataBasePath")? {
        Some(folder) if !folder.trim().is_empty() => PathBuf::from(folder.trim()),
        _ => system_directory()?.join(r"drivers\etc"),
    };
    Ok(folder.join("hosts"))
}

/// The system folder, usually `C:\Windows\System32`.
fn system_directory() -> io::Result<PathBuf> {
    let mut buffer = [0_u16; 260];
    // SAFETY: buffer is writable for its length.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 || length > buffer.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// The content of the file; empty if it does not exist.
pub(crate) fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        result => result,
    }
}

/// How often replacing the file is tried while another process has it open.
const REPLACE_ATTEMPTS: u32 = 5;

/// Pause between two attempts.
const REPLACE_PAUSE: Duration = Duration::from_millis(100);

/// Replaces the content of the file through a file next to it, keeping the
/// permissions and attributes of the file. A missing file is created.
///
/// The DNS client opens the hosts file for a moment after it changed, so
/// that it cannot be replaced. After [`REPLACE_ATTEMPTS`] attempts the
/// content is written into the file itself.
pub(crate) fn write_file(path: &Path, content: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, tr!("hosts.no-file-name")))?;
    let mut temporary_name = name.to_owned();
    temporary_name.push(".netmorph-new");
    let temporary = path.with_file_name(temporary_name);
    fs::write(&temporary, content)?;
    if !path.exists() {
        let result = fs::rename(&temporary, path);
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        return result;
    }
    let mut attempt = 1;
    let result = loop {
        match replace(path, &temporary) {
            Err(error) if in_use(&error) && attempt < REPLACE_ATTEMPTS => {
                attempt += 1;
                thread::sleep(REPLACE_PAUSE);
            }
            Err(error) if in_use(&error) => break write_in_place(path, content),
            result => break result,
        }
    };
    // Gone after a successful replace; left after a failure.
    let _ = fs::remove_file(&temporary);
    result
}

fn replace(path: &Path, replacement: &Path) -> io::Result<()> {
    let replaced = wide(path);
    let replacement = wide(replacement);
    // SAFETY: both paths are NUL-terminated and outlive the call.
    unsafe {
        ReplaceFileW(
            PCWSTR(replaced.as_ptr()),
            PCWSTR(replacement.as_ptr()),
            PCWSTR::null(),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(io_error)
}

/// Whether the file could not be replaced because another process has it
/// open: `ERROR_SHARING_VIOLATION` or `ERROR_UNABLE_TO_REMOVE_REPLACED`.
fn in_use(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error().and_then(|code| u32::try_from(code).ok()),
        Some(code) if code == ERROR_SHARING_VIOLATION.0 || code == ERROR_UNABLE_TO_REMOVE_REPLACED.0
    )
}

/// Writes the content into the file itself, as an editor does.
fn write_in_place(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).truncate(true).open(path)?;
    file.write_all(content)?;
    file.sync_all()
}

/// Clears the DNS cache of the computer.
pub(crate) fn clear_dns_cache() -> io::Result<()> {
    let doing = tr!("hosts.clearing-the-dns-cache");
    let cim = connect(STANDARD_CIMV2)?;
    let output = cim
        .exec_method("MSFT_DnsClientCache", "Clear", None)
        .map_err(|error| context(doing, cim_error(error)))?;
    match output.map(|output| output.get_property("ReturnValue")) {
        Some(Ok(Variant::UI4(0) | Variant::I4(0) | Variant::Empty | Variant::Null)) | None => {
            Ok(())
        }
        Some(Ok(code)) => Err(io::Error::other(tr!(
            "hosts.msft-dnsclientcache-clear-returned",
            doing,
            code = format_args!("{:?}", code)
        ))),
        Some(Err(error)) => Err(context(doing, cim_error(error))),
    }
}
