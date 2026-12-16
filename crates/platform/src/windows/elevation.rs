// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Starting the service from a program without administrator rights.

use std::io;
use std::os::windows::io::AsRawHandle as _;

use netmorph_i18n::tr;
use windows::Win32::Foundation::{HANDLE, WAIT_FAILED};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{PCWSTR, w};

use super::util::{io_error, owned, wide};

/// Exit code of `netmorph-service` without administrator rights. This
/// happens when the caller has no administrator account to elevate to, for
/// example in a process started with `runas /trustlevel`.
const NOT_ADMIN: u32 = 5;

/// Runs `<service program> start` elevated after a UAC prompt and waits for
/// it.
///
/// The program comes from the configuration of the installed service, which
/// only administrators can change, not from the folder of the caller.
pub(crate) fn start_service(name: &str) -> io::Result<()> {
    let program = super::scm::executable(name)?;
    let file = wide(&program);
    let parameters = wide("start");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: info is fully initialized, its strings outlive the call. A
    // declined UAC prompt returns ERROR_CANCELLED.
    unsafe { ShellExecuteExW(&mut info) }.map_err(io_error)?;
    if info.hProcess.is_invalid() {
        return Err(io::Error::other(tr!("elevation.no-process-was-started")));
    }
    let process = owned(info.hProcess);
    let process = HANDLE(process.as_raw_handle());
    // SAFETY: process is a valid process handle owned above.
    if unsafe { WaitForSingleObject(process, INFINITE) } == WAIT_FAILED {
        return Err(io::Error::last_os_error());
    }
    let mut code = 0;
    // SAFETY: process is valid, code is writable.
    unsafe { GetExitCodeProcess(process, &mut code) }.map_err(io_error)?;
    match code {
        0 => Ok(()),
        NOT_ADMIN => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            tr!("elevation.the-start-did-not-get"),
        )),
        _ => Err(io::Error::other(tr!(
            "elevation.netmorph-service-start-ended-with",
            code
        ))),
    }
}
