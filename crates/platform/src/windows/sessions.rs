// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The users signed in at the computer, from the sessions of the Remote
//! Desktop Services (`WTSEnumerateSessionsW`). Works in the service and in
//! a user process without administrator rights. Starting a program in a
//! session (`CreateProcessAsUserW`) needs the rights of LocalSystem.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTS_CURRENT_SERVER_HANDLE, WTS_INFO_CLASS, WTS_SESSION_INFOW,
    WTSDomainName, WTSEnumerateSessionsW, WTSFreeMemory, WTSQuerySessionInformationW,
    WTSQueryUserToken, WTSUserName,
};
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::core::{PCWSTR, PWSTR};

use super::processes;
use super::util::{io_error, owned, wide};

/// Memory of the Remote Desktop Services, freed when dropped.
struct WtsMemory<T>(*mut T);

impl<T> Drop for WtsMemory<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: The pointer came from a WTS function and is freed
            // once.
            unsafe { WTSFreeMemory(self.0.cast()) };
        }
    }
}

/// A text about a session, `None` if the session ended meanwhile.
fn session_text(session: u32, class: WTS_INFO_CLASS) -> Option<String> {
    let mut text = PWSTR::null();
    let mut bytes = 0u32;
    // SAFETY: Both pointers are valid for writing; the buffer is freed by
    // `WtsMemory`.
    unsafe {
        WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            session,
            class,
            &raw mut text,
            &raw mut bytes,
        )
    }
    .ok()?;
    let memory = WtsMemory(text.0);
    if memory.0.is_null() {
        return None;
    }
    // SAFETY: The function returned a string that ends with a zero.
    Some(String::from_utf16_lossy(unsafe { text.as_wide() }))
}

/// The users of all sessions with a user, written `DOMAIN\name`. The
/// sessions of services and the one of the sign-in screen have none.
pub(crate) fn signed_in_users() -> io::Result<Vec<String>> {
    let mut sessions: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: Both pointers are valid for writing; the list is freed by
    // `WtsMemory`.
    unsafe {
        WTSEnumerateSessionsW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            0,
            1,
            &raw mut sessions,
            &raw mut count,
        )
    }
    .map_err(io_error)?;
    let memory = WtsMemory(sessions);
    if memory.0.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: The function returned `count` entries at the pointer.
    let sessions = unsafe { std::slice::from_raw_parts(memory.0, count as usize) };
    Ok(sessions
        .iter()
        .filter_map(|session| {
            let name = session_text(session.SessionId, WTSUserName)?;
            if name.is_empty() {
                return None;
            }
            let domain = session_text(session.SessionId, WTSDomainName).unwrap_or_default();
            Some(if domain.is_empty() {
                name
            } else {
                format!(r"{domain}\{name}")
            })
        })
        .collect())
}

/// The sessions in which a program with this file name runs, without that
/// of the services.
pub(crate) fn running_in(program: &str) -> io::Result<Vec<u32>> {
    let sessions: BTreeSet<u32> = processes::list()?
        .into_iter()
        .filter(|(_, name)| name.eq_ignore_ascii_case(program))
        .filter_map(|(process, _)| {
            let mut session = 0;
            // SAFETY: `session` is writable. A process that has ended
            // meanwhile is an error and left out.
            unsafe { ProcessIdToSessionId(process, &raw mut session) }.ok()?;
            (session != 0).then_some(session)
        })
        .collect();
    Ok(sessions.into_iter().collect())
}

/// The environment of a user, freed when dropped.
struct Environment(*mut c_void);

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: The block came from CreateEnvironmentBlock and is freed
        // once.
        let _ = unsafe { DestroyEnvironmentBlock(self.0) };
    }
}

/// Starts a program with the token of the user of a session.
pub(crate) fn start_in(session: u32, program: &Path, arguments: &str) -> io::Result<()> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is writable.
    unsafe { WTSQueryUserToken(session, &raw mut token) }.map_err(io_error)?;
    let token = owned(token);
    let token = HANDLE(token.as_raw_handle());
    let mut block = std::ptr::null_mut();
    // SAFETY: `block` is writable, the token is valid.
    unsafe { CreateEnvironmentBlock(&raw mut block, Some(token), false) }.map_err(io_error)?;
    let environment = Environment(block);
    let file = wide(program);
    let mut command_line = wide(format!("\"{}\" {arguments}", program.display()));
    let mut desktop = wide(r"winsta0\default");
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: The texts end with NUL and outlive the call, the command line
    // is writable, the environment is a Unicode block as the flag says.
    unsafe {
        CreateProcessAsUserW(
            Some(token),
            PCWSTR(file.as_ptr()),
            Some(PWSTR(command_line.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            Some(environment.0),
            PCWSTR::null(),
            &raw const startup,
            &raw mut process,
        )
    }
    .map_err(io_error)?;
    drop((owned(process.hProcess), owned(process.hThread)));
    Ok(())
}
