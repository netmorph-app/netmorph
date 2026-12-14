// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Network adapters of the system and notifications when they change.
//!
//! Reading needs no administrator rights. The app and the command line read
//! the adapters themselves, the service uses the same functions for the
//! activation. Details in `docs/network.md#adapter-list`.

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use netmorph_core::adapter::{NetworkAdapter, sort_by_name};

use crate::imp;

/// How long [`watch`] waits after the last notification of the system
/// before it reports a change. The system sends several notifications for
/// one change, e.g. one per IP version.
pub const SETTLE_TIME: Duration = Duration::from_millis(500);

/// After a report, [`watch`] reports once more when this time passes without
/// further notification. When an adapter is disabled, the system reports the
/// change before CIM shows the new state; on a test computer CIM followed
/// about 0.7 s after the first report.
pub const FOLLOW_UP_TIME: Duration = Duration::from_secs(2);

/// The network adapters of the system, sorted by name.
///
/// Under Windows the adapters `Get-NetAdapter` shows: disabled adapters
/// included, hidden system adapters such as WAN miniports left out. On
/// systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn list() -> io::Result<Vec<NetworkAdapter>> {
    let mut adapters = imp::adapters::list()?;
    sort_by_name(&mut adapters);
    Ok(adapters)
}

/// Calls `on_change` once the adapters have changed and [`SETTLE_TIME`]
/// passed without further notification, and once more after
/// [`FOLLOW_UP_TIME`]. The caller then reads the list again.
///
/// Notifications stop when the returned value is dropped. A change that was
/// already noted may still be reported once afterwards. A renamed adapter
/// is not reported.
pub fn watch(on_change: impl FnMut() + Send + 'static) -> io::Result<ChangeWatch> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("netmorph-adapter-watch".to_owned())
        .spawn(move || settle(&receiver, SETTLE_TIME, FOLLOW_UP_TIME, on_change))?;
    // If subscribing fails, the sender is dropped and the thread ends.
    let subscription = imp::adapters::subscribe(sender)?;
    Ok(ChangeWatch {
        _subscription: subscription,
    })
}

/// Notifications about changed adapters; see [`watch`].
#[derive(Debug)]
pub struct ChangeWatch {
    _subscription: imp::adapters::Subscription,
}

/// Waits for a first notice, then until `settle_time` passes without one,
/// and calls `on_change`. Calls it again when `follow_up` passes without a
/// notice; a notice meanwhile starts over with the waiting for quiet. Ends
/// when the sender is gone.
fn settle(
    receiver: &Receiver<()>,
    settle_time: Duration,
    follow_up: Duration,
    mut on_change: impl FnMut(),
) {
    'idle: while receiver.recv().is_ok() {
        loop {
            loop {
                match receiver.recv_timeout(settle_time) {
                    Ok(()) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            on_change();
            match receiver.recv_timeout(follow_up) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => {
                    on_change();
                    continue 'idle;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const SETTLE: Duration = Duration::from_millis(100);
    // Long enough that a busy test computer sends a notice within it.
    const FOLLOW_UP: Duration = Duration::from_millis(1000);
    // Upper bound for a report that is due, only to end a failed test.
    const TIMEOUT: Duration = Duration::from_secs(10);

    /// Runs `settle` while `send` feeds it. `send` waits for the reports
    /// with [`next`], so the test does not depend on how fast the thread of
    /// `settle` runs. Returns the times of all reports relative to the start.
    fn reports(send: impl FnOnce(&mpsc::Sender<()>, &Receiver<Duration>)) -> Vec<Duration> {
        let (sender, receiver) = mpsc::channel();
        let (report, reported) = mpsc::channel();
        let start = Instant::now();
        let thread = std::thread::spawn(move || {
            let mut reports = Vec::new();
            settle(&receiver, SETTLE, FOLLOW_UP, || {
                reports.push(start.elapsed());
                // The test may have stopped listening already.
                let _ = report.send(start.elapsed());
            });
            reports
        });
        send(&sender, &reported);
        drop(sender);
        thread.join().unwrap()
    }

    /// Waits for the next report.
    fn next(reported: &Receiver<Duration>) -> Duration {
        reported.recv_timeout(TIMEOUT).expect("report is due")
    }

    #[test]
    fn notifications_in_quick_succession_are_reported_once_and_followed_up() {
        let reports = reports(|sender, reported| {
            for _ in 0..5 {
                sender.send(()).unwrap();
            }
            next(reported);
            next(reported);
            // A second change after the follow-up.
            sender.send(()).unwrap();
            next(reported);
            next(reported);
        });
        assert_eq!(reports.len(), 4, "{reports:?}");
        assert!(reports[0] >= SETTLE, "{reports:?}");
        assert!(reports[1] - reports[0] >= FOLLOW_UP, "{reports:?}");
        assert!(reports[3] - reports[2] >= FOLLOW_UP, "{reports:?}");
    }

    #[test]
    fn notice_during_follow_up_starts_over() {
        let reports = reports(|sender, reported| {
            sender.send(()).unwrap();
            next(reported);
            // Within the follow-up time of the first report.
            sender.send(()).unwrap();
            next(reported);
            next(reported);
        });
        assert_eq!(reports.len(), 3, "{reports:?}");
        assert!(reports[1] - reports[0] < FOLLOW_UP, "{reports:?}");
        assert!(reports[2] - reports[1] >= FOLLOW_UP, "{reports:?}");
    }

    #[test]
    fn pending_notice_is_dropped_when_the_watch_ends() {
        let (sender, receiver) = mpsc::channel();
        sender.send(()).unwrap();
        drop(sender);
        let mut reported = false;
        settle(&receiver, SETTLE, FOLLOW_UP, || reported = true);
        assert!(!reported);
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(list().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(watch(|| {}).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    #[cfg(windows)]
    fn adapters_are_listed_with_id_and_name() {
        let adapters = list().unwrap();
        // Every Windows computer that runs the tests has a network adapter.
        assert!(!adapters.is_empty());
        for adapter in &adapters {
            assert!(!adapter.name.is_empty(), "{adapter:?}");
            assert!(
                adapter.mac_address.is_none_or(|address| !address.is_zero()),
                "{adapter:?}"
            );
        }
        let mut sorted = adapters.clone();
        sort_by_name(&mut sorted);
        assert_eq!(sorted, adapters);
    }

    #[test]
    #[cfg(windows)]
    fn watch_can_be_started_and_stopped() {
        let watch = watch(|| {}).unwrap();
        drop(watch);
    }
}
