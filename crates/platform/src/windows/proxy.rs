// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Proxy of the user through WinINet and proxy of WinHTTP for the computer.
//!
//! WinINet keeps the proxy of the user per connection; netmorph reads and
//! sets the one of the local network (no connection name), which is what
//! the settings of Windows show. After a change the running programs are
//! told, so that it works without signing in again.
//!
//! WinHTTP keeps one proxy for the computer, the one `netsh winhttp` shows.
//! Setting it needs administrator rights.

use std::ffi::c_void;
use std::io;

use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_PROXY_INFO,
    WinHttpGetDefaultProxyConfiguration, WinHttpSetDefaultProxyConfiguration,
};
use windows::Win32::Networking::WinInet::{
    INTERNET_OPTION_PER_CONNECTION_OPTION, INTERNET_OPTION_REFRESH,
    INTERNET_OPTION_SETTINGS_CHANGED, INTERNET_PER_CONN, INTERNET_PER_CONN_AUTOCONFIG_URL,
    INTERNET_PER_CONN_FLAGS, INTERNET_PER_CONN_FLAGS_UI, INTERNET_PER_CONN_OPTION_LISTW,
    INTERNET_PER_CONN_OPTIONW, INTERNET_PER_CONN_OPTIONW_0, INTERNET_PER_CONN_PROXY_BYPASS,
    INTERNET_PER_CONN_PROXY_SERVER, InternetQueryOptionW, InternetSetOptionW,
    PROXY_TYPE_AUTO_DETECT, PROXY_TYPE_AUTO_PROXY_URL, PROXY_TYPE_DIRECT, PROXY_TYPE_PROXY,
};
use windows::core::PWSTR;

use netmorph_core::proxy::{ProxySetting, WinhttpProxySetting, bypass_list, parse_bypass_list};

use super::util::{io_error, wide};

/// The proxy of the user as WinINet keeps it, with the texts of the parts
/// that are off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    /// `PROXY_TYPE_*` of the parts that are on.
    pub(crate) flags: u32,
    pub(crate) server: String,
    pub(crate) bypass: String,
    pub(crate) script: String,
}

/// The proxy of the user; parts that are off are empty.
pub(crate) fn read() -> io::Result<ProxySetting> {
    let stored = query()?;
    let mut proxy = ProxySetting {
        auto_detect: stored.flags & PROXY_TYPE_AUTO_DETECT != 0,
        ..ProxySetting::default()
    };
    if stored.flags & PROXY_TYPE_AUTO_PROXY_URL != 0 {
        proxy.script = stored.script;
    }
    if stored.flags & PROXY_TYPE_PROXY != 0 {
        proxy.server = stored.server;
        (proxy.exceptions, proxy.bypass_local) = parse_bypass_list(&stored.bypass);
    }
    Ok(proxy.normalized())
}

/// Sets the proxy of the user and tells the running programs. Texts of
/// parts that are off stay as Windows remembers them.
pub(crate) fn write(proxy: &ProxySetting) -> io::Result<()> {
    let proxy = proxy.normalized();
    let mut flags = PROXY_TYPE_DIRECT;
    let (mut server, mut bypass, mut script) = (None, None, None);
    if proxy.auto_detect {
        flags |= PROXY_TYPE_AUTO_DETECT;
    }
    if !proxy.script.is_empty() {
        flags |= PROXY_TYPE_AUTO_PROXY_URL;
        script = Some(proxy.script.as_str());
    }
    let list = bypass_list(&proxy.exceptions, proxy.bypass_local);
    if !proxy.server.is_empty() {
        flags |= PROXY_TYPE_PROXY;
        server = Some(proxy.server.as_str());
        bypass = Some(list.as_str());
    }
    set(flags, server, bypass, script)
}

/// Reads the options of the connection of the local network.
pub(crate) fn query() -> io::Result<Stored> {
    // The flags as the settings of Windows show them; the plain flags can
    // lack the automatic detection after it found nothing.
    query_with(INTERNET_PER_CONN(INTERNET_PER_CONN_FLAGS_UI))
        .or_else(|_| query_with(INTERNET_PER_CONN_FLAGS))
}

fn query_with(flags: INTERNET_PER_CONN) -> io::Result<Stored> {
    let mut options = [
        flags,
        INTERNET_PER_CONN_PROXY_SERVER,
        INTERNET_PER_CONN_PROXY_BYPASS,
        INTERNET_PER_CONN_AUTOCONFIG_URL,
    ]
    .map(|option| INTERNET_PER_CONN_OPTIONW {
        dwOption: option,
        ..INTERNET_PER_CONN_OPTIONW::default()
    });
    let mut list = option_list(&mut options);
    let mut size = size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32;
    // SAFETY: list is writable for size bytes and points to the options,
    // which live until the values are taken below. Without a handle the
    // options of the user are read.
    unsafe {
        InternetQueryOptionW(
            None,
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            Some((&raw mut list).cast::<c_void>()),
            &raw mut size,
        )
    }
    .map_err(io_error)?;
    // SAFETY: The call succeeded: the first option holds a number, the
    // others hold a string allocated for the caller or null.
    unsafe {
        Ok(Stored {
            flags: options[0].Value.dwValue,
            server: take_string(options[1].Value.pszValue),
            bypass: take_string(options[2].Value.pszValue),
            script: take_string(options[3].Value.pszValue),
        })
    }
}

/// Sets the flags and the given texts of the connection of the local
/// network and tells the running programs.
pub(crate) fn set(
    flags: u32,
    server: Option<&str>,
    bypass: Option<&str>,
    script: Option<&str>,
) -> io::Result<()> {
    let mut texts: Vec<(INTERNET_PER_CONN, Vec<u16>)> = [
        (INTERNET_PER_CONN_PROXY_SERVER, server),
        (INTERNET_PER_CONN_PROXY_BYPASS, bypass),
        (INTERNET_PER_CONN_AUTOCONFIG_URL, script),
    ]
    .into_iter()
    .filter_map(|(option, text)| text.map(|text| (option, wide(text))))
    .collect();
    let mut options = vec![INTERNET_PER_CONN_OPTIONW {
        dwOption: INTERNET_PER_CONN_FLAGS,
        Value: INTERNET_PER_CONN_OPTIONW_0 { dwValue: flags },
    }];
    for (option, text) in &mut texts {
        options.push(INTERNET_PER_CONN_OPTIONW {
            dwOption: *option,
            Value: INTERNET_PER_CONN_OPTIONW_0 {
                pszValue: PWSTR(text.as_mut_ptr()),
            },
        });
    }
    let list = option_list(&mut options);
    // SAFETY: list is readable for the size given and points to the
    // options, whose strings are NUL-terminated and live in texts until
    // the call returns.
    unsafe {
        InternetSetOptionW(
            None,
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            Some((&raw const list).cast::<c_void>()),
            size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        )
    }
    .map_err(io_error)?;
    for option in [INTERNET_OPTION_SETTINGS_CHANGED, INTERNET_OPTION_REFRESH] {
        // SAFETY: These options take no handle and no buffer.
        unsafe { InternetSetOptionW(None, option, None, 0) }.map_err(io_error)?;
    }
    Ok(())
}

/// A list of options for the connection of the local network.
fn option_list(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        pszConnection: PWSTR::null(),
        dwOptionCount: u32::try_from(options.len()).unwrap_or(u32::MAX),
        dwOptionError: 0,
        pOptions: options.as_mut_ptr(),
    }
}

/// Copies a string Windows allocated for the caller and frees it; empty
/// for null.
///
/// # Safety
///
/// The pointer is null or a NUL-terminated string allocated with
/// `GlobalAlloc` that nothing else uses or frees.
unsafe fn take_string(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: The caller passes a NUL-terminated string.
    let copy = String::from_utf16_lossy(unsafe { text.as_wide() });
    // SAFETY: The caller passes memory from GlobalAlloc it owns. The
    // result only says that the memory is gone.
    let _ = unsafe { GlobalFree(Some(HGLOBAL(text.0.cast()))) };
    copy
}

/// The proxy of WinHTTP for the computer.
pub(crate) fn read_winhttp() -> io::Result<WinhttpProxySetting> {
    let mut info = WINHTTP_PROXY_INFO::default();
    // SAFETY: info is writable; the strings it receives are freed below.
    unsafe { WinHttpGetDefaultProxyConfiguration(&raw mut info) }.map_err(io_error)?;
    // SAFETY: The call succeeded: both strings are null or allocated for
    // the caller.
    let (server, bypass) = unsafe {
        (
            take_string(info.lpszProxy),
            take_string(info.lpszProxyBypass),
        )
    };
    if info.dwAccessType != WINHTTP_ACCESS_TYPE_NAMED_PROXY {
        return Ok(WinhttpProxySetting::default());
    }
    let (exceptions, bypass_local) = parse_bypass_list(&bypass);
    Ok(WinhttpProxySetting {
        server,
        exceptions,
        bypass_local,
    }
    .normalized())
}

/// Sets the proxy of WinHTTP for the computer.
pub(crate) fn write_winhttp(proxy: &WinhttpProxySetting) -> io::Result<()> {
    let proxy = proxy.normalized();
    let mut server = wide(&proxy.server);
    let list = bypass_list(&proxy.exceptions, proxy.bypass_local);
    let mut bypass = wide(&list);
    let mut info = if proxy.server.is_empty() {
        WINHTTP_PROXY_INFO {
            dwAccessType: WINHTTP_ACCESS_TYPE_NO_PROXY,
            ..WINHTTP_PROXY_INFO::default()
        }
    } else {
        WINHTTP_PROXY_INFO {
            dwAccessType: WINHTTP_ACCESS_TYPE_NAMED_PROXY,
            lpszProxy: PWSTR(server.as_mut_ptr()),
            lpszProxyBypass: if list.is_empty() {
                PWSTR::null()
            } else {
                PWSTR(bypass.as_mut_ptr())
            },
        }
    };
    // SAFETY: info is readable and its strings are NUL-terminated and live
    // until the call returns.
    unsafe { WinHttpSetDefaultProxyConfiguration(&raw mut info) }.map_err(io_error)
}

/// Puts the proxy of the user back as it was stored, with the texts of the
/// parts that are off, when a test ends, also if it fails. Only one test
/// at a time changes the proxy.
#[cfg(test)]
pub(crate) struct Restore {
    stored: Stored,
    _turn: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Restore {
    pub(crate) fn capture() -> io::Result<Self> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = TURN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(Self {
            stored: query()?,
            _turn: turn,
        })
    }
}

#[cfg(test)]
impl std::fmt::Debug for Restore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.stored.fmt(f)
    }
}

#[cfg(test)]
impl Drop for Restore {
    fn drop(&mut self) {
        let stored = &self.stored;
        let _ = set(
            stored.flags,
            Some(&stored.server),
            Some(&stored.bypass),
            Some(&stored.script),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes the proxy of the user and puts it back: only with
    /// `NETMORPH_TEST_PROXY=1`.
    #[test]
    fn the_proxy_of_the_user_is_set_and_read() {
        const TEST: &str = "proxy::the_proxy_of_the_user_is_set_and_read";
        if std::env::var_os("NETMORPH_TEST_PROXY").is_none_or(|value| value != "1") {
            eprintln!("{TEST}: skipped, set NETMORPH_TEST_PROXY=1 to run it");
            return;
        }
        let restore = Restore::capture().unwrap();
        let before = restore.stored.clone();

        let full = ProxySetting {
            auto_detect: true,
            script: "http://netmorph-test.invalid/proxy.pac".to_owned(),
            server: "netmorph-test.invalid:8080".to_owned(),
            exceptions: vec!["*.netmorph-test.invalid".to_owned(), "10.*".to_owned()],
            bypass_local: true,
        };
        write(&full).unwrap();
        assert_eq!(read().unwrap(), full);

        let per_protocol = ProxySetting::server(
            "http=netmorph-test.invalid:8080;https=netmorph-test.invalid:8443",
        );
        write(&per_protocol).unwrap();
        assert_eq!(read().unwrap(), per_protocol);
        // The script is off, Windows may still remember its address.
        assert_eq!(query().unwrap().flags & PROXY_TYPE_AUTO_PROXY_URL, 0);

        let script = ProxySetting {
            script: "http://netmorph-test.invalid/other.pac".to_owned(),
            ..ProxySetting::default()
        };
        write(&script).unwrap();
        assert_eq!(read().unwrap(), script);
        // The server is off and remembered.
        assert_eq!(query().unwrap().server, per_protocol.server);

        let detect = ProxySetting {
            auto_detect: true,
            ..ProxySetting::default()
        };
        write(&detect).unwrap();
        assert_eq!(read().unwrap(), detect);

        write(&ProxySetting::default()).unwrap();
        assert_eq!(read().unwrap(), ProxySetting::default());

        drop(restore);
        assert_eq!(query().unwrap(), before);
    }
}
