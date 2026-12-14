// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! One instance of the user interface per user session.
//!
//! The first instance owns a named mutex. A second start finds it, signals a
//! named event and ends; the first instance then shows its window. A second
//! start with `--tray`, as at logon, ends without a signal. Both objects live
//! in the session namespace (`Local\`), so every logged-on user has an
//! instance of their own.

use async_channel::Sender;
use netmorph_ui::AppCommand;

use super::Input;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::{PCWSTR, w};

const MUTEX_NAME: PCWSTR = w!(r"Local\netmorph-app-instance");
const ACTIVATE_EVENT_NAME: PCWSTR = w!(r"Local\netmorph-app-activate");

/// Result of the instance check.
#[derive(Debug)]
pub enum Instance {
    /// This process is the first instance.
    Primary(PrimaryInstance),
    /// Another instance runs; it was asked to show its window if the start
    /// wanted it.
    Secondary,
}

/// Handles of the first instance. They stay open until the process ends;
/// the system closes them then.
#[derive(Debug)]
pub struct PrimaryInstance {
    activate_event: EventHandle,
}

/// Handle of the activation event, passed to the thread that waits for it.
#[derive(Debug, Clone, Copy)]
struct EventHandle(HANDLE);

// SAFETY: A kernel handle is valid in every thread of the process. The event
// handle is never closed while the process runs.
unsafe impl Send for EventHandle {}

/// Checks whether another instance runs. If so and `show_window` is set,
/// asks it to show its window.
pub fn acquire(show_window: bool) -> windows::core::Result<Instance> {
    // SAFETY: Valid constant name, default security, no initial ownership.
    // The handle is intentionally kept open for the life of the process.
    let _mutex = unsafe { CreateMutexW(None, false, MUTEX_NAME) }?;
    // SAFETY: Reads the error code CreateMutexW left for this thread.
    let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

    // Both instances create the event: whichever comes first creates it, the
    // other opens it. Auto-reset, so each signal shows the window once, even
    // when it arrives before the first instance waits for it.
    // SAFETY: Valid constant name, default security.
    let event = unsafe { CreateEventW(None, false, false, ACTIVATE_EVENT_NAME) }?;

    if already_running {
        if !show_window {
            return Ok(Instance::Secondary);
        }
        // The new process was started by the user and may hand the right to
        // take the foreground on to the running instance.
        // SAFETY: No preconditions; failure only means the window may flash
        // in the taskbar instead of coming to the front.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        // SAFETY: `event` is the valid handle created above.
        unsafe { SetEvent(event) }?;
        return Ok(Instance::Secondary);
    }
    Ok(Instance::Primary(PrimaryInstance {
        activate_event: EventHandle(event),
    }))
}

impl PrimaryInstance {
    /// Starts a thread that sends [`AppCommand::ShowWindow`] whenever another
    /// instance signals. The thread ends when the receiver is gone.
    pub fn forward_to(self, sender: Sender<Input>) {
        let event = self.activate_event;
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                let event = event;
                loop {
                    // SAFETY: The event handle stays valid for the life of the
                    // process.
                    let result = unsafe { WaitForSingleObject(event.0, INFINITE) };
                    if result != WAIT_OBJECT_0
                        || sender
                            .send_blocking(Input::Command(AppCommand::ShowWindow))
                            .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("failed to start the single instance thread");
    }
}
