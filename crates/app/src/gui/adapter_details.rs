// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads the details of the network adapters on a thread of its own, when
//! the area "Network adapters" asks for them.
//!
//! Reading goes through CIM several times and takes about a second, so the
//! GPUI thread never does it.

use async_channel::{Receiver, Sender};
use netmorph_core::adapter_details::AdapterDetails;

/// Result of reading the details, with the error as text.
pub type DetailsResult = Result<Vec<AdapterDetails>, String>;

/// Starts the thread. A message on the sender asks for a reading, the
/// results come out of the receiver.
pub fn spawn() -> (Sender<()>, Receiver<DetailsResult>) {
    let (requests, request_queue) = async_channel::unbounded();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-adapter-details".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &result_sender)
        });
    if let Err(error) = spawned {
        let _ = result_sender.try_send(Err(error.to_string()));
    }
    (requests, results)
}

fn run(requests: &Receiver<()>, results: &Sender<DetailsResult>) {
    while requests.recv_blocking().is_ok() {
        // Requests that arrived meanwhile are served by this one reading.
        while requests.try_recv().is_ok() {}
        let result = netmorph_platform::adapter_details::read().map_err(|error| error.to_string());
        if results.send_blocking(result).is_err() {
            return;
        }
    }
}
