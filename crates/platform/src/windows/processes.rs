// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The running processes from a snapshot of the Tool Help library. Needs no
//! administrator rights, also for the processes of other users.

use std::io;
use std::os::windows::io::AsRawHandle as _;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use super::util::{io_error, owned};

/// ID and file name of every process.
pub(crate) fn list() -> io::Result<Vec<(u32, String)>> {
    // SAFETY: Takes a snapshot of all processes; the handle is owned.
    let snapshot =
        owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(io_error)?);
    let snapshot_handle = HANDLE(snapshot.as_raw_handle());
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    // SAFETY: snapshot is valid and entry has its size set.
    let mut more = unsafe { Process32FirstW(snapshot_handle, &raw mut entry) }.is_ok();
    while more {
        let length = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        processes.push((
            entry.th32ProcessID,
            String::from_utf16_lossy(&entry.szExeFile[..length]),
        ));
        // SAFETY: As above.
        more = unsafe { Process32NextW(snapshot_handle, &raw mut entry) }.is_ok();
    }
    Ok(processes)
}
