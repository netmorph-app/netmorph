// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Downloads over HTTPS through WinHTTP, with the proxy settings of
//! Windows, for the vendor list of the network scanner.

use std::ffi::c_void;
use std::io;
use std::time::Duration;

use netmorph_i18n::tr;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::core::PCWSTR;

use super::util::{io_error, wide};

/// HTTP status of a successful request.
const STATUS_OK: u32 = 200;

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

/// Fetches `https://<host><path>` and returns the body. Fails on another
/// status than 200, after `timeout` without an answer, or beyond `limit`
/// bytes.
pub(crate) fn get(host: &str, path: &str, timeout: Duration, limit: usize) -> io::Result<Vec<u8>> {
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
    if status != STATUS_OK {
        return Err(io::Error::other(tr!(
            "http.the-server-answered-with-status",
            status
        )));
    }
    let mut body = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: The chunk is writable for its length.
        unsafe {
            WinHttpReadData(
                request.0,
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
