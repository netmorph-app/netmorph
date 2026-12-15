// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Reads the connections for the connection monitor on a thread of its own,
//! when the tab "Connections" asks for them.

use async_channel::{Receiver, Sender};
use netmorph_core::connections::Connection;

/// Result of reading the connections, with the error as text.
pub type ConnectionsResult = Result<Vec<Connection>, String>;

/// Starts the thread. A message on the sender asks for a reading, the
/// results come out of the receiver.
pub fn spawn() -> (Sender<()>, Receiver<ConnectionsResult>) {
    let (requests, request_queue) = async_channel::unbounded();
    let (result_sender, results) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("netmorph-connections".to_owned())
        .spawn({
            let result_sender = result_sender.clone();
            move || run(&request_queue, &result_sender)
        });
    if let Err(error) = spawned {
        let _ = result_sender.try_send(Err(error.to_string()));
    }
    (requests, results)
}

fn run(requests: &Receiver<()>, results: &Sender<ConnectionsResult>) {
    while requests.recv_blocking().is_ok() {
        // Requests that arrived meanwhile are served by this one reading.
        while requests.try_recv().is_ok() {}
        let result = netmorph_platform::connections::read().map_err(|error| error.to_string());
        if results.send_blocking(result).is_err() {
            return;
        }
    }
}
