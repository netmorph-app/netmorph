// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Runs the scans of the network scanner on a thread of its own and reads
//! or downloads the vendor list on another, so that the GPUI thread never
//! waits for the network.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use netmorph_core::oui::Vendors;
use netmorph_core::scanner::{ScanEnding, ScanEvent, ScanRequest};
use netmorph_i18n::tr;
use netmorph_platform::scanner::SystemProber;

/// Least time between two batches of events, so that a scan of many
/// addresses does not redraw the window for each one.
const BATCH_INTERVAL: Duration = Duration::from_millis(100);

/// A job about the vendor list.
#[derive(Debug, Clone, Copy)]
pub enum VendorJob {
    /// Read the list loaded before.
    Read,
    /// Download the list.
    Download,
}

/// What the threads report.
#[derive(Debug)]
pub enum ScannerReply {
    /// Events of the running scan, in order.
    Events(Vec<ScanEvent>),
    /// The scan ended, or the error that kept it from running.
    Ended(Result<ScanEnding, String>),
    /// The vendor list read from its file.
    VendorsRead(Result<Option<Vendors>, String>),
    /// The vendor list downloaded.
    Downloaded(Result<Vendors, String>),
}

/// The way to the threads.
pub struct ScannerWorker {
    /// Scans to run, one after the other.
    pub scans: Sender<ScanRequest>,
    /// Ends the running scan when set. Cleared before each scan is asked
    /// for.
    pub stop: Arc<AtomicBool>,
    /// Jobs about the vendor list.
    pub vendors: Sender<VendorJob>,
}

/// Starts the threads. Each scan sent is answered by its events and one
/// [`ScannerReply::Ended`]. If a thread cannot start, sending fails.
pub fn spawn() -> (ScannerWorker, Receiver<ScannerReply>) {
    let (scans, scan_queue) = async_channel::unbounded();
    let (vendors, vendor_queue) = async_channel::unbounded();
    let (reply_sender, replies) = async_channel::unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let spawned = std::thread::Builder::new()
        .name("netmorph-scanner".to_owned())
        .spawn({
            let stop = Arc::clone(&stop);
            let replies = reply_sender.clone();
            move || run_scans(&scan_queue, &stop, &replies)
        });
    if let Err(error) = spawned {
        eprintln!(
            "netmorph-app: {}",
            tr!("scanner.cannot-start-the-scanner-thread", error)
        );
    }
    let spawned = std::thread::Builder::new()
        .name("netmorph-vendors".to_owned())
        .spawn(move || run_vendor_jobs(&vendor_queue, &reply_sender));
    if let Err(error) = spawned {
        eprintln!(
            "netmorph-app: {}",
            tr!("scanner.cannot-start-the-vendor-thread", error)
        );
    }
    (
        ScannerWorker {
            scans,
            stop,
            vendors,
        },
        replies,
    )
}

fn run_scans(scans: &Receiver<ScanRequest>, stop: &AtomicBool, replies: &Sender<ScannerReply>) {
    while let Ok(request) = scans.recv_blocking() {
        let mut batch: Vec<ScanEvent> = Vec::new();
        let mut sent: Option<Instant> = None;
        let result = netmorph_core::scanner::run(&request, &SystemProber, stop, &mut |event| {
            // Only the last progress counts.
            if matches!(event, ScanEvent::Progress { .. })
                && matches!(batch.last(), Some(ScanEvent::Progress { .. }))
            {
                batch.pop();
            }
            batch.push(event);
            if sent.is_none_or(|sent| sent.elapsed() >= BATCH_INTERVAL) {
                sent = Some(Instant::now());
                let _ = replies.send_blocking(ScannerReply::Events(std::mem::take(&mut batch)));
            }
        });
        if !batch.is_empty() {
            let _ = replies.send_blocking(ScannerReply::Events(batch));
        }
        if replies.send_blocking(ScannerReply::Ended(result)).is_err() {
            return;
        }
    }
}

fn run_vendor_jobs(jobs: &Receiver<VendorJob>, replies: &Sender<ScannerReply>) {
    while let Ok(job) = jobs.recv_blocking() {
        let reply = match job {
            VendorJob::Read => ScannerReply::VendorsRead(
                netmorph_platform::scanner::load_vendors().map_err(|error| error.to_string()),
            ),
            VendorJob::Download => ScannerReply::Downloaded(
                netmorph_platform::scanner::download_vendors().map_err(|error| error.to_string()),
            ),
        };
        if replies.send_blocking(reply).is_err() {
            return;
        }
    }
}
