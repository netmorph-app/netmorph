// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads on two threads what the conditions of the automatic activation
//! ask for: one reads Wi-Fi networks, the networks of Windows, gateways and
//! VPN connections, the other pings. Reading a gateway that does not
//! answer, a scan and a ping take seconds, so the GPUI thread never waits
//! here, and a host whose name resolves slowly does not hold up the rest.
//!
//! The threads read only what the conditions need
//! ([`netmorph_core::condition::Needs`]) and sleep without any.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use netmorph_core::condition::{Needs, Observed};
use netmorph_i18n::tr;
use netmorph_platform::conditions;

/// Time between two readings.
const INTERVAL: Duration = Duration::from_secs(5);

/// Time between two scans for access points. A scan takes the radio off
/// its channel for a moment, so it is not done more often.
const SCAN_INTERVAL: Duration = Duration::from_secs(60);

/// Pause between two rounds of pings.
const PING_INTERVAL: Duration = Duration::from_secs(10);

/// What the threads report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// What was read, without pings.
    Observed(Observed),
    /// Who answered the last round of pings, by host.
    Pings(BTreeMap<String, bool>),
}

/// Tells the threads what to read.
#[derive(Debug)]
pub struct Requests {
    reader: mpsc::Sender<Needs>,
    pinger: mpsc::Sender<BTreeSet<String>>,
}

impl Requests {
    /// The conditions need this now. Both threads read at once, also if
    /// nothing changed: the caller knows of a change in the network.
    pub fn set(&self, needs: &Needs) {
        let _ = self.reader.send(needs.clone());
        let _ = self.pinger.send(needs.pings.clone());
    }
}

/// Starts the threads. They end when the requests are dropped.
pub fn spawn() -> (Requests, Receiver<Report>) {
    let (reader, reader_queue) = mpsc::channel();
    let (pinger, pinger_queue) = mpsc::channel();
    let (reports, results) = async_channel::unbounded();
    let read_reports = reports.clone();
    for spawned in [
        std::thread::Builder::new()
            .name("netmorph-conditions".to_owned())
            .spawn(move || read(&reader_queue, &read_reports)),
        std::thread::Builder::new()
            .name("netmorph-ping".to_owned())
            .spawn(move || ping(&pinger_queue, &reports)),
    ] {
        if let Err(error) = spawned {
            eprintln!(
                "netmorph-app: {}",
                tr!("conditions-watch.cannot-watch-the-conditions", error)
            );
        }
    }
    (Requests { reader, pinger }, results)
}

/// Waits for the next request, at most `pause` if there is something to
/// do. Returns the newest request, `None` after the pause, or an error
/// when the app has gone.
fn next<T>(
    requests: &mpsc::Receiver<T>,
    busy: bool,
    pause: Duration,
) -> Result<Option<T>, mpsc::RecvError> {
    let mut request = if busy {
        match requests.recv_timeout(pause) {
            Ok(request) => Some(request),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Err(mpsc::RecvError),
        }
    } else {
        Some(requests.recv()?)
    };
    while let Ok(newer) = requests.try_recv() {
        request = Some(newer);
    }
    Ok(request)
}

fn read(requests: &mpsc::Receiver<Needs>, reports: &Sender<Report>) {
    let mut needs = Needs::default();
    let mut reported = Observed::default();
    let mut last_scan: Option<Instant> = None;
    loop {
        // The pings belong to the other thread.
        let busy = needs.wifi || needs.networks || needs.gateways || needs.vpn;
        match next(requests, busy, INTERVAL) {
            Ok(Some(request)) => needs = request,
            Ok(None) => {}
            Err(_) => break,
        }
        let scan = needs.wifi_scan && last_scan.is_none_or(|last| last.elapsed() >= SCAN_INTERVAL);
        if scan {
            last_scan = Some(Instant::now());
        }
        let observed = conditions::observe(&needs, scan);
        if observed != reported {
            reported = observed.clone();
            if reports.send_blocking(Report::Observed(observed)).is_err() {
                break;
            }
        }
    }
}

fn ping(requests: &mpsc::Receiver<BTreeSet<String>>, reports: &Sender<Report>) {
    let mut hosts = BTreeSet::new();
    loop {
        match next(requests, !hosts.is_empty(), PING_INTERVAL) {
            Ok(Some(request)) => hosts = request,
            Ok(None) => {}
            Err(_) => break,
        }
        if hosts.is_empty() {
            continue;
        }
        let answers = conditions::ping_all(&hosts);
        if reports.send_blocking(Report::Pings(answers)).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_thread_takes_the_newest_request_and_ends_with_the_app() {
        let (sender, receiver) = mpsc::channel();
        // Something to do and no request: the pause passes.
        assert_eq!(next(&receiver, true, Duration::from_millis(1)), Ok(None));
        sender.send(1).unwrap();
        sender.send(2).unwrap();
        assert_eq!(next(&receiver, false, INTERVAL), Ok(Some(2)));
        sender.send(3).unwrap();
        assert_eq!(next(&receiver, true, INTERVAL), Ok(Some(3)));
        drop(sender);
        assert!(next(&receiver, false, INTERVAL).is_err());
        assert!(next(&receiver, true, INTERVAL).is_err());
    }

    #[test]
    fn pings_are_reported_per_round() {
        let (requests, results) = spawn();
        requests.set(&Needs {
            pings: BTreeSet::from(["127.0.0.1".to_owned()]),
            ..Needs::default()
        });
        let report = results.recv_blocking().unwrap();
        assert_eq!(
            report,
            Report::Pings(BTreeMap::from([("127.0.0.1".to_owned(), true)]))
        );
    }
}
