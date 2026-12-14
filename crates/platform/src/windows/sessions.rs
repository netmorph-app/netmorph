// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The users signed in at the computer, from the sessions of the Remote
//! Desktop Services (`WTSEnumerateSessionsW`). Works in the service and in
//! a user process without administrator rights.

use std::io;

use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_INFO_CLASS, WTS_SESSION_INFOW, WTSDomainName,
    WTSEnumerateSessionsW, WTSFreeMemory, WTSQuerySessionInformationW, WTSUserName,
};
use windows::core::PWSTR;

use super::util::io_error;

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
