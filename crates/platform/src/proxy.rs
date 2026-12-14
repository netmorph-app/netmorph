// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Proxy of the user session and proxy of WinHTTP for the computer.
//!
//! The proxy of Windows belongs to the user, so the app and the command
//! line apply the setting `proxy` themselves, through [`apply`]. The proxy
//! of WinHTTP belongs to the computer and needs administrator rights: the
//! service applies the setting `winhttp-proxy` through [`apply_winhttp`].
//! Details in `docs/workplace.md#setting-proxy`.

use std::io;
use std::sync::{Mutex, PoisonError};

use netmorph_core::activation::StepOutcome;
use netmorph_core::proxy::{self, ComputerProxy, ProxySession, ProxySetting, WinhttpProxySetting};

use crate::imp;

/// The proxy of the user; parts that are off are empty.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn read() -> io::Result<ProxySetting> {
    imp::proxy::read()
}

/// Sets the proxy of the user and tells the running programs.
pub fn write(proxy: &ProxySetting) -> io::Result<()> {
    imp::proxy::write(proxy)
}

/// The proxy of WinHTTP for the computer.
pub fn read_winhttp() -> io::Result<WinhttpProxySetting> {
    imp::proxy::read_winhttp()
}

/// Sets the proxy of WinHTTP for the computer. Needs administrator rights.
pub fn write_winhttp(proxy: &WinhttpProxySetting) -> io::Result<()> {
    imp::proxy::write_winhttp(proxy)
}

/// The proxy of this session for [`netmorph_core::proxy::apply`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionProxy;

impl ProxySession for SessionProxy {
    fn read(&self) -> Result<ProxySetting, String> {
        read().map_err(|error| error.to_string())
    }

    fn write(&self, proxy: &ProxySetting) -> Result<(), String> {
        write(proxy).map_err(|error| error.to_string())
    }
}

/// The proxy of WinHTTP of this computer for
/// [`netmorph_core::proxy::apply_winhttp`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComputerWinhttp;

impl ComputerProxy for ComputerWinhttp {
    fn read(&self) -> Result<WinhttpProxySetting, String> {
        read_winhttp().map_err(|error| error.to_string())
    }

    fn write(&self, proxy: &WinhttpProxySetting) -> Result<(), String> {
        write_winhttp(proxy).map_err(|error| error.to_string())
    }
}

/// Held while a proxy is compared and changed, so that two activations in
/// one process do not disturb each other.
static PROXY: Mutex<()> = Mutex::new(());

/// Applies the setting to the session of the calling user. Call it on a
/// thread for blocking work.
pub fn apply(setting: &ProxySetting) -> StepOutcome {
    let _lock = PROXY.lock().unwrap_or_else(PoisonError::into_inner);
    proxy::apply(setting, &SessionProxy)
}

/// Applies the setting to WinHTTP of this computer. Call it on a thread for
/// blocking work.
pub fn apply_winhttp(setting: &WinhttpProxySetting) -> StepOutcome {
    let _lock = PROXY.lock().unwrap_or_else(PoisonError::into_inner);
    proxy::apply_winhttp(setting, &ComputerWinhttp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            write(&ProxySetting::default()).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            read_winhttp().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            write_winhttp(&WinhttpProxySetting::default())
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Reading needs no rights and changes nothing.
    #[test]
    #[cfg(windows)]
    fn both_proxies_are_read() {
        let proxy = read().unwrap();
        assert_eq!(proxy.validate(), Vec::new(), "{proxy:?}");
        assert_eq!(proxy, proxy.normalized());
        let winhttp = read_winhttp().unwrap();
        assert_eq!(winhttp.validate(), Vec::new(), "{winhttp:?}");
        assert_eq!(winhttp, winhttp.normalized());
    }

    /// Changes the proxy of the user through the step and puts it back:
    /// only with `NETMORPH_TEST_PROXY=1`. The texts Windows remembers for
    /// parts that are off are put back by the test of the Windows module.
    #[test]
    #[cfg(windows)]
    fn the_proxy_step_sets_and_skips() {
        use netmorph_core::activation::StepStatus;

        const TEST: &str = "proxy::the_proxy_step_sets_and_skips";
        if std::env::var_os("NETMORPH_TEST_PROXY").is_none_or(|value| value != "1") {
            eprintln!("{TEST}: skipped, set NETMORPH_TEST_PROXY=1 to run it");
            return;
        }
        let _guard = imp::proxy::Restore::capture().unwrap();
        let setting = ProxySetting {
            exceptions: vec!["*.netmorph-test.invalid".to_owned()],
            bypass_local: true,
            ..ProxySetting::server("NETMORPH-test.invalid:8080")
        };
        // Start from a state that differs.
        write(&ProxySetting::default()).unwrap();
        let outcome = apply(&setting);
        assert_eq!(outcome.status, StepStatus::Succeeded, "{outcome:?}");
        assert_eq!(outcome.message.as_deref(), Some("was direct connection"));
        assert!(read().unwrap().same(&setting));
        assert_eq!(apply(&setting).status, StepStatus::Skipped);
        let outcome = apply(&ProxySetting::default());
        assert_eq!(outcome.status, StepStatus::Succeeded, "{outcome:?}");
        assert!(read().unwrap().is_direct());
    }

    /// Changes the proxy of WinHTTP for the computer and puts it back:
    /// only with `NETMORPH_TEST_WINHTTP_PROXY=1` and administrator rights.
    #[test]
    #[cfg(windows)]
    fn the_winhttp_step_sets_and_skips() {
        use netmorph_core::activation::StepStatus;

        const TEST: &str = "proxy::the_winhttp_step_sets_and_skips";
        if std::env::var_os("NETMORPH_TEST_WINHTTP_PROXY").is_none_or(|value| value != "1") {
            eprintln!("{TEST}: skipped, set NETMORPH_TEST_WINHTTP_PROXY=1 to run it");
            return;
        }
        /// Puts the proxy of WinHTTP back when the test ends.
        struct Restore(WinhttpProxySetting);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = write_winhttp(&self.0);
            }
        }
        let before = read_winhttp().unwrap();
        let restore = Restore(before.clone());

        let setting = WinhttpProxySetting {
            exceptions: vec!["*.netmorph-test.invalid".to_owned(), "10.*".to_owned()],
            bypass_local: true,
            ..WinhttpProxySetting::server("netmorph-test.invalid:8080")
        };
        let other = WinhttpProxySetting::server("http=netmorph-test.invalid:3128");
        write_winhttp(&other).unwrap();
        assert_eq!(read_winhttp().unwrap(), other);
        let outcome = apply_winhttp(&setting);
        assert_eq!(outcome.status, StepStatus::Succeeded, "{outcome:?}");
        assert_eq!(read_winhttp().unwrap(), setting);
        assert_eq!(apply_winhttp(&setting).status, StepStatus::Skipped);
        let outcome = apply_winhttp(&WinhttpProxySetting::default());
        assert_eq!(outcome.status, StepStatus::Succeeded, "{outcome:?}");
        assert_eq!(read_winhttp().unwrap(), WinhttpProxySetting::default());
        assert_eq!(
            apply_winhttp(&WinhttpProxySetting::default()).status,
            StepStatus::Skipped
        );
        drop(restore);
        assert_eq!(read_winhttp().unwrap(), before);
    }
}
