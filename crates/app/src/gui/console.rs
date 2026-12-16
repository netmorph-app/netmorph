// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Runs the programs of the console on a thread of its own and reports
//! their output while they run.
//!
//! A `ping` until stopped runs as long as the user likes, so the GPUI
//! thread never waits for a program.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use async_channel::{Receiver, Sender};
use netmorph_core::console::{Ending, OutputLine};
use netmorph_i18n::tr;
use netmorph_ui::ConsoleRun;

/// What the thread reports about a run.
#[derive(Debug)]
pub enum ConsoleReply {
    /// Lines the program wrote.
    Output(Vec<OutputLine>),
    /// The program ended, or the error that kept it from starting.
    Ended(Result<Ending, String>),
}

/// The way to the thread.
pub struct ConsoleWorker {
    /// Programs to run, one after the other.
    pub runs: Sender<ConsoleRun>,
    /// Ends the running program when set. Cleared before each run is
    /// asked for.
    pub stop: Arc<AtomicBool>,
}

/// Starts the thread. Each run sent is answered by its output and one
/// [`ConsoleReply::Ended`]. If the thread cannot start, sending fails.
pub fn spawn() -> (ConsoleWorker, Receiver<ConsoleReply>) {
    let (runs, run_queue) = async_channel::unbounded();
    let (reply_sender, replies) = async_channel::unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let spawned = std::thread::Builder::new()
        .name("netmorph-console".to_owned())
        .spawn({
            let stop = Arc::clone(&stop);
            move || run(&run_queue, &stop, &reply_sender)
        });
    if let Err(error) = spawned {
        eprintln!(
            "netmorph-app: {}",
            tr!("console.cannot-start-the-console-thread", error)
        );
    }
    (ConsoleWorker { runs, stop }, replies)
}

fn run(runs: &Receiver<ConsoleRun>, stop: &AtomicBool, replies: &Sender<ConsoleReply>) {
    while let Ok(run) = runs.recv_blocking() {
        let result =
            netmorph_platform::console::run(run.tool, &run.arguments, stop, &mut |lines| {
                let _ = replies.send_blocking(ConsoleReply::Output(lines));
            })
            .map_err(|error| error.to_string());
        if replies.send_blocking(ConsoleReply::Ended(result)).is_err() {
            return;
        }
    }
}
