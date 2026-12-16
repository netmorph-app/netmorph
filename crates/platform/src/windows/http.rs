// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Downloads over HTTPS through WinHTTP, with the proxy settings of
//! Windows, for the vendor list of the network scanner and the updates.

use std::ffi::c_void;
use std::io;
use std::time::Duration;

use netmorph_i18n::tr;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts,
};
use windows::core::PCWSTR;

use super::util::{io_error, wide};

/// HTTP status of a successful request.
const STATUS_OK: u32 = 200;

/// HTTP status of an address that is found at another one for now.
const STATUS_FOUND: u32 = 302;

/// Longest address of a redirection, in UTF-16 units.
const MAX_ADDRESS: usize = 2048;

/// A handle of WinHTTP, closed when dropped.
struct Internet(*mut c_void);

impl Internet {
    fn new(handle: *mut c_void) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        // SAFETY: The handle came from WinHTTP and is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// An answered request. The fields close in this order, the request before
/// the connection and the session it belongs to.
struct Answer {
    request: Internet,
    _connection: Internet,
    _session: Internet,
    status: u32,
}

/// Asks for `https://<host><path>` and waits for the head of the answer.
/// `follow` goes to the address of a redirection.
fn ask(host: &str, path: &str, timeout: Duration, follow: bool) -> io::Result<Answer> {
    let agent = wide(concat!("netmorph/", env!("CARGO_PKG_VERSION")));
    // SAFETY: The agent is NUL-terminated; no proxy names are given, the
    // automatic proxy uses those of Windows.
    let session = Internet::new(unsafe {
        WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })?;
    let milliseconds = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: The session handle is open.
    unsafe {
        WinHttpSetTimeouts(
            session.0,
            milliseconds,
            milliseconds,
            milliseconds,
            milliseconds,
        )
    }
    .map_err(io_error)?;
    let server = wide(host);
    // SAFETY: The session is open, the host is NUL-terminated.
    let connection = Internet::new(unsafe {
        WinHttpConnect(
            session.0,
            PCWSTR(server.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        )
    })?;
    let object = wide(path);
    let verb = wide("GET");
    // SAFETY: The connection is open, verb and path are NUL-terminated; no
    // version, referrer or accepted types are given.
    let request = Internet::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(object.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_OPEN_REQUEST_FLAGS(WINHTTP_FLAG_SECURE.0),
        )
    })?;
    if !follow {
        let feature = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
        // SAFETY: The request is open, the option takes a DWORD.
        unsafe {
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&feature),
            )
        }
        .map_err(io_error)?;
    }
    // SAFETY: The request is open; it has no headers and no body.
    unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }.map_err(io_error)?;
    // SAFETY: As above; the reserved parameter is null.
    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.map_err(io_error)?;
    let mut status = 0u32;
    let mut length = size_of::<u32>() as u32;
    // SAFETY: `status` is writable for `length` bytes; the flag asks for
    // the status as a number.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &raw mut length,
            std::ptr::null_mut(),
        )
    }
    .map_err(io_error)?;
    Ok(Answer {
        request,
        _connection: connection,
        _session: session,
        status,
    })
}

fn unexpected(status: u32) -> io::Error {
    io::Error::other(tr!("http.the-server-answered-with-status", status))
}

/// The address `https://<host><path>` redirects to, without going there.
/// Fails on an answer that is no redirection.
pub(crate) fn redirection(host: &str, path: &str, timeout: Duration) -> io::Result<String> {
    let answer = ask(host, path, timeout, false)?;
    if answer.status != STATUS_FOUND {
        return Err(unexpected(answer.status));
    }
    let mut text = [0u16; MAX_ADDRESS];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: `text` is writable for `bytes` bytes.
    unsafe {
        WinHttpQueryHeaders(
            answer.request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(text.as_mut_ptr().cast()),
            &raw mut bytes,
            std::ptr::null_mut(),
        )
    }
    .map_err(io_error)?;
    // Without the NUL at the end.
    let length = (bytes as usize / size_of::<u16>()).min(text.len());
    Ok(String::from_utf16_lossy(&text[..length]))
}

/// Fetches `https://<host><path>` and returns the body. Fails on another
/// status than 200, after `timeout` without an answer, or beyond `limit`
/// bytes.
pub(crate) fn get(host: &str, path: &str, timeout: Duration, limit: usize) -> io::Result<Vec<u8>> {
    let answer = ask(host, path, timeout, true)?;
    if answer.status != STATUS_OK {
        return Err(unexpected(answer.status));
    }
    let mut body = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: The chunk is writable for its length.
        unsafe {
            WinHttpReadData(
                answer.request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &raw mut read,
            )
        }
        .map_err(io_error)?;
        if read == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&chunk[..read as usize]);
        if body.len() > limit {
            return Err(io::Error::other(tr!(
                "http.the-answer-is-larger-than",
                limit
            )));
        }
    }
}
