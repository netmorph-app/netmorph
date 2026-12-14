// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Scans for Wi-Fi access points on a thread of its own, when the area
//! "Wi-Fi" is entered and when the user asks for it.
//!
//! A scan takes a few seconds, so the GPUI thread never does it.

use async_channel::{Receiver, Sender};
use netmorph_core::wifi::{AccessPoint, ScanError};

/// What the thread is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanRequest {
    /// Show what the system knows, then scan.
    Scan,
    /// Only read what the system knows, e.g. to see which access point the
    /// adapter is connected to now.
    Read,
}

/// Result of reading the access points.
pub type ScanResult = Result<Vec<AccessPoint>, ScanError>;

/// What the thread reports for a request.
#[derive(Debug)]
pub enum WifiReply {
    /// What the system knew before the scan, to show meanwhile.
    Known(ScanResult),
    /// The result of the scan.
    Scanned(ScanResult),
    /// A reading without a scan.
    Read(ScanResult),
}

/// Starts the thread. A message on the sender asks for a scan or a reading, the results
/// come out of the receiver: first what the system knows, then the scan.
pub fn spawn() -> (Sender<ScanRequest>, Receiver<WifiReply>) {
    let (requests, request_queue) = async_channel::unbounded();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-wifi".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &result_sender)
        });
    if let Err(error) = spawned {
        let _ =
            result_sender.try_send(WifiReply::Scanned(Err(ScanError::Other(error.to_string()))));
    }
    (requests, results)
}

fn run(requests: &Receiver<ScanRequest>, results: &Sender<WifiReply>) {
    while let Ok(mut request) = requests.recv_blocking() {
        // Requests that arrived meanwhile are served by this one scan.
        while let Ok(next) = requests.try_recv() {
            if next == ScanRequest::Scan {
                request = next;
            }
        }
        if request == ScanRequest::Read {
            let known = netmorph_platform::wifi::access_points();
            if results.send_blocking(WifiReply::Read(known)).is_err() {
                return;
            }
            continue;
        }
        let known = netmorph_platform::wifi::access_points();
        if results.send_blocking(WifiReply::Known(known)).is_err() {
            return;
        }
        let scanned = netmorph_platform::wifi::scan(netmorph_platform::wifi::SCAN_TIMEOUT);
        if results.send_blocking(WifiReply::Scanned(scanned)).is_err() {
            return;
        }
    }
}
