// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Starts programs through the shell and ends processes of the session of
//! the user.
//!
//! - [`start`] uses `ShellExecuteExW`, which also opens documents and asks
//!   for administrator rights with the verb `runas`.
//! - [`stop`] finds the processes of a file in the session of the caller,
//!   asks their visible windows to close with `WM_CLOSE` and ends what still
//!   runs with `TerminateProcess`.

use std::collections::HashSet;
use std::io;
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_CANCELLED, ERROR_INVALID_PARAMETER, HANDLE, HWND, LPARAM, WAIT_FAILED, WAIT_OBJECT_0,
    WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SW_HIDE,
    SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL, WM_CLOSE,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

use netmorph_core::programs::{Launch, ProcessTarget, ProgramStart, Stopped, WindowState};

use super::util::{io_error, owned, wide};

/// Exit code given to a process that is ended.
const ENDED_EXIT_CODE: u32 = 1;

/// How long an ended process gets to disappear.
const END_WAIT: Duration = Duration::from_secs(5);

/// Replaces environment variables such as `%ProgramFiles%` in a text.
pub(crate) fn expand(text: &str) -> io::Result<String> {
    let source = wide(text);
    let mut buffer = vec![0_u16; 512];
    loop {
        // SAFETY: source is NUL-terminated and buffer writable for its
        // length.
        let length =
            unsafe { ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), Some(&mut buffer)) }
                as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length <= buffer.len() {
            // The length counts the NUL at the end.
            return Ok(String::from_utf16_lossy(&buffer[..length - 1]));
        }
        buffer.resize(length, 0);
    }
}

/// Starts the program and waits for its end if it asks for that.
pub(crate) fn start(program: &ProgramStart) -> io::Result<Launch> {
    let program = program.clone();
    // The shell wants a thread with a single-threaded apartment; the
    // threads of the caller may be set up otherwise.
    thread::spawn(move || {
        // SAFETY: Initializes COM for this thread, which ends with this
        // closure; a failure only leaves the shell without COM.
        let initialized =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .is_ok();
        let launch = execute(&program);
        if initialized {
            // SAFETY: Pairs with the successful CoInitializeEx above on
            // the same thread.
            unsafe { CoUninitialize() };
        }
        launch
    })
    .join()
    .map_err(|_| io::Error::other("starting the program ended unexpectedly"))?
}

fn execute(program: &ProgramStart) -> io::Result<Launch> {
    let file = wide(expand(program.path.trim().trim_matches('"'))?);
    let parameters = wide(expand(program.arguments.trim())?);
    let directory = wide(expand(program.working_directory.trim().trim_matches('"'))?);
    let optional = |text: &[u16]| {
        if text.len() > 1 {
            PCWSTR(text.as_ptr())
        } else {
            PCWSTR::null()
        }
    };
    let show = match program.window {
        WindowState::Normal => SW_SHOWNORMAL,
        WindowState::Minimized => SW_SHOWMINNOACTIVE,
        WindowState::Maximized => SW_SHOWMAXIMIZED,
        WindowState::Hidden => SW_HIDE,
    };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        // Without a verb the shell takes the default one of the file.
        lpVerb: if program.elevated {
            w!("runas")
        } else {
            PCWSTR::null()
        },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: optional(&parameters),
        lpDirectory: optional(&directory),
        nShow: show.0,
        ..Default::default()
    };
    // SAFETY: info is fully initialized and its strings outlive the call.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|error| {
        let error = io_error(error);
        if error.raw_os_error() == Some(ERROR_CANCELLED.0.cast_signed()) {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the administrator rights were declined",
            )
        } else {
            error
        }
    })?;
    let process = (!info.hProcess.is_invalid()).then(|| owned(info.hProcess));
    let Some(wait) = program.wait() else {
        return Ok(Launch::Started);
    };
    let Some(process) = process else {
        return Ok(Launch::NotWaitable);
    };
    if !wait_for(&process, wait)? {
        return Ok(Launch::StillRunning);
    }
    let mut code = 0;
    // SAFETY: process is a valid process handle, code is writable.
    unsafe { GetExitCodeProcess(HANDLE(process.as_raw_handle()), &raw mut code) }
        .map_err(io_error)?;
    Ok(Launch::Exited(code.cast_signed()))
}

/// Waits for the end of a process; false if it still runs after `time`.
fn wait_for(process: &OwnedHandle, time: Duration) -> io::Result<bool> {
    let milliseconds = u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: process is a valid handle with the right to wait for it.
    let waited = unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), milliseconds) };
    if waited == WAIT_OBJECT_0 {
        Ok(true)
    } else if waited == WAIT_TIMEOUT {
        Ok(false)
    } else {
        debug_assert_eq!(waited, WAIT_FAILED);
        Err(io::Error::last_os_error())
    }
}

/// Ends the processes of the program in the session of the caller.
pub(crate) fn stop(process: &str, grace: Duration) -> io::Result<Stopped> {
    let target = ProcessTarget::parse(&expand(process)?);
    let mut stopped = Stopped::default();
    let mut first_error = None;
    let mut running = Vec::new();
    for id in find(&target)? {
        let rights = PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: Opens a process by ID; the handle is owned below.
        match unsafe { OpenProcess(rights, false, id) } {
            Ok(handle) => {
                let handle = owned(handle);
                // A process that has ended stays listed as long as another
                // process holds a handle to it.
                if !wait_for(&handle, Duration::ZERO)? {
                    running.push((id, handle));
                }
            }
            // The process ended since it was listed.
            Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => {}
            Err(error) => {
                first_error.get_or_insert(io::Error::new(
                    io_error(error.clone()).kind(),
                    format!("cannot end process {id}: {}", io_error(error)),
                ));
            }
        }
    }

    // Processes with a visible window get the time to close by themselves.
    let asked = if grace.is_zero() {
        HashSet::new()
    } else {
        ask_to_close(&running.iter().map(|(id, _)| *id).collect())
    };
    let deadline = Instant::now() + grace;
    for (id, handle) in running {
        if asked.contains(&id) {
            let left = deadline.saturating_duration_since(Instant::now());
            if wait_for(&handle, left)? {
                stopped.closed += 1;
                continue;
            }
        }
        // SAFETY: handle is valid and has the right to end the process.
        match unsafe { TerminateProcess(HANDLE(handle.as_raw_handle()), ENDED_EXIT_CODE) } {
            Ok(()) => {
                wait_for(&handle, END_WAIT)?;
                stopped.ended += 1;
            }
            // Ending fails with "access denied" for a process that ended
            // by itself in the meantime.
            Err(_) if wait_for(&handle, Duration::ZERO)? => stopped.closed += 1,
            Err(error) => {
                first_error.get_or_insert(io::Error::new(
                    io_error(error.clone()).kind(),
                    format!("cannot end process {id}: {}", io_error(error)),
                ));
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(stopped),
    }
}

/// IDs of the processes the target means, in the session of the caller and
/// without the caller itself.
fn find(target: &ProcessTarget) -> io::Result<Vec<u32>> {
    // SAFETY: Returns the ID of this process.
    let own = unsafe { GetCurrentProcessId() };
    let session = session_of(own).ok_or_else(io::Error::last_os_error)?;
    // SAFETY: Takes a snapshot of all processes; the handle is owned.
    let snapshot =
        owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(io_error)?);
    let snapshot_handle = HANDLE(snapshot.as_raw_handle());
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: snapshot is valid and entry has its size set.
    let mut more = unsafe { Process32FirstW(snapshot_handle, &raw mut entry) }.is_ok();
    while more {
        let id = entry.th32ProcessID;
        let length = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
        if id != own && id != 0 && session_of(id) == Some(session) {
            let path = matches!(target, ProcessTarget::Path(_))
                .then(|| image_path(id))
                .flatten();
            if target.matches(&name, path.as_deref()) {
                found.push(id);
            }
        }
        // SAFETY: As above.
        more = unsafe { Process32NextW(snapshot_handle, &raw mut entry) }.is_ok();
    }
    Ok(found)
}

/// The session a process runs in.
fn session_of(process: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: session is writable.
    unsafe { ProcessIdToSessionId(process, &raw mut session) }
        .ok()
        .map(|()| session)
}

/// Path of the file of a process, if it can be asked.
fn image_path(process: u32) -> Option<String> {
    // SAFETY: Opens a process by ID; the handle is owned below.
    let handle =
        owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) }.ok()?);
    let mut buffer = vec![0_u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: handle is valid, buffer is writable for length units.
    unsafe {
        QueryFullProcessImageNameW(
            HANDLE(handle.as_raw_handle()),
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut length,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]))
}

/// What [`close_window`] gets through `EnumWindows`.
struct CloseRequest<'a> {
    processes: &'a HashSet<u32>,
    asked: HashSet<u32>,
}

/// Posts `WM_CLOSE` to the visible top-level windows of the processes and
/// returns the processes that had one.
fn ask_to_close(processes: &HashSet<u32>) -> HashSet<u32> {
    let mut request = CloseRequest {
        processes,
        asked: HashSet::new(),
    };
    // SAFETY: The callback gets the pointer to request, which lives until
    // EnumWindows returns; the callback runs on this thread only.
    let _ = unsafe { EnumWindows(Some(close_window), LPARAM(&raw mut request as isize)) };
    request.asked
}

unsafe extern "system" fn close_window(window: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: parameter is the pointer ask_to_close passed, valid and not
    // shared while EnumWindows runs.
    let request = unsafe { &mut *(parameter.0 as *mut CloseRequest<'_>) };
    let mut process = 0;
    // SAFETY: window is a valid handle given by EnumWindows; process is
    // writable.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut process)) };
    if !request.processes.contains(&process) {
        return BOOL::from(true);
    }
    // SAFETY: window is a valid handle; the call only reads.
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    // SAFETY: window is a valid handle; the message has no parameters.
    if visible && unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok() {
        request.asked.insert(process);
    }
    BOOL::from(true)
}
