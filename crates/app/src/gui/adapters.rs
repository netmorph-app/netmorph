// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads the network adapters on a thread of its own: at the start, after
//! every change the system reports and when the user asks for it.
//!
//! Reading through CIM takes a moment and initializes COM for the thread,
//! so the GPUI thread never does it.

use async_channel::{Receiver, Sender};
use netmorph_core::adapter::NetworkAdapter;
use netmorph_i18n::tr;

/// Result of reading the adapters, with the error as text.
pub type AdapterResult = Result<Vec<NetworkAdapter>, String>;

/// Starts the thread and its first reading. A message on the sender asks for
/// another reading, the results come out of the receiver.
pub fn spawn() -> (Sender<()>, Receiver<AdapterResult>) {
    let (requests, request_queue) = async_channel::unbounded();
    let (result_sender, results) = async_channel::unbounded();
    let watch_requests = requests.clone();
    let spawned = std::thread::Builder::new()
        .name("netmorph-adapters".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &watch_requests, &result_sender)
        });
    if let Err(error) = spawned {
        let _ = result_sender.try_send(Err(error.to_string()));
    }
    let _ = requests.try_send(());
    (requests, results)
}

fn run(requests: &Receiver<()>, watch_requests: &Sender<()>, results: &Sender<AdapterResult>) {
    // Without notifications the list still works; it then changes only on
    // "Refresh".
    let _watch = netmorph_platform::adapters::watch({
        let watch_requests = watch_requests.clone();
        move || {
            let _ = watch_requests.try_send(());
        }
    })
    .inspect_err(|error| {
        eprintln!(
            "netmorph-app: {}",
            tr!("adapters.adapter-changes-are-not-reported", error)
        )
    });

    while requests.recv_blocking().is_ok() {
        // Requests that arrived meanwhile are served by this one reading.
        while requests.try_recv().is_ok() {}
        let result = netmorph_platform::adapters::list().map_err(|error| error.to_string());
        if results.send_blocking(result).is_err() {
            return;
        }
    }
}
