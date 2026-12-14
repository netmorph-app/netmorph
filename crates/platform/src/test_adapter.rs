// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The loopback adapter the tests change, see
//! `scripts/Install-TestAdapter.ps1`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use netmorph_core::adapter::AdapterId;

use crate::security::is_elevated_admin;

/// Name of the loopback adapter the tests change.
pub(crate) const TEST_ADAPTER: &str = "netmorph-test";

/// Held by a test while it changes the test adapter, so that tests running
/// in parallel do not disable it under each other.
static IN_USE: Mutex<()> = Mutex::new(());

/// The lock on the test adapter, also for a test that only reads all
/// adapters and expects their state to stay put meanwhile.
pub(crate) fn hold() -> MutexGuard<'static, ()> {
    // A test that failed while holding the lock leaves the adapter usable.
    IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The test adapter and the lock on it, if the test may change it.
/// Otherwise the test is reported as skipped on stderr.
pub(crate) fn find(test: &str) -> Option<(AdapterId, MutexGuard<'static, ()>)> {
    if !is_elevated_admin().unwrap() {
        eprintln!("{test}: skipped, needs administrator rights");
        return None;
    }
    let lock = hold();
    let adapter = crate::adapters::list()
        .unwrap()
        .into_iter()
        .find(|adapter| adapter.name == TEST_ADAPTER);
    if adapter.is_none() {
        eprintln!(
            "{test}: skipped, no adapter '{TEST_ADAPTER}', see scripts/Install-TestAdapter.ps1"
        );
    }
    adapter.map(|adapter| (adapter.id, lock))
}

/// Restarts the test adapter and waits until it has its IPv4 and IPv6
/// interface again, at most 10 s. Right after the restart the IPv6
/// interface is sometimes missing for a moment.
pub(crate) fn restart(adapter: AdapterId) {
    use netmorph_core::adapter_state::AdapterAction;

    crate::adapter_state::switch(adapter, AdapterAction::Restart).unwrap();
    wait_for_interfaces(adapter);
}

/// Waits until the test adapter has its IPv4 and IPv6 interface, at most
/// 10 s, as after a restart of the adapter.
pub(crate) fn wait_for_interfaces(adapter: AdapterId) {
    for _ in 0..100 {
        if crate::interface_metric::read(adapter)
            .is_ok_and(|state| state.ipv4.is_some() && state.ipv6.is_some())
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the test adapter has no IPv4 or IPv6 interface 10 s after a restart");
}
