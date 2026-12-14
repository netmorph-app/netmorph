// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads the current addresses of the interfaces on a thread of its own,
//! every [`INTERVAL`] and when asked, and reports them when they changed.
//!
//! Windows reports no change of the DNS servers, and address changes come
//! in several notifications; reading every two seconds covers all of them
//! and costs about a millisecond.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use netmorph_core::addresses::AdapterAddresses;

/// Result of reading the addresses, with the error as text.
pub type AddressResult = Result<Vec<AdapterAddresses>, String>;

/// Time between two readings.
const INTERVAL: Duration = Duration::from_secs(2);

/// Starts the thread and its first reading. A message on the sender asks for
/// a reading now, the results come out of the receiver. The thread ends
/// when the sender is dropped.
pub fn spawn() -> (mpsc::Sender<()>, Receiver<AddressResult>) {
    let (requests, request_queue) = mpsc::channel();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-addresses".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &result_sender)
        });
    if let Err(error) = spawned {
        let _ = result_sender.try_send(Err(error.to_string()));
    }
    (requests, results)
}

fn run(requests: &mpsc::Receiver<()>, results: &Sender<AddressResult>) {
    let mut last: Option<AddressResult> = None;
    loop {
        let result = netmorph_platform::addresses::read().map_err(|error| error.to_string());
        if last.as_ref() != Some(&result) {
            last = Some(result.clone());
            if results.send_blocking(result).is_err() {
                return;
            }
        }
        match requests.recv_timeout(INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {
                // Requests that arrived meanwhile are served by this reading.
                while requests.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
