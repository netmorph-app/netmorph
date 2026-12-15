// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Switches the echo of the console off.

use std::io;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    CONSOLE_MODE, ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
};

/// The console input without echo until this is dropped.
pub(crate) struct EchoOff {
    input: HANDLE,
    mode: CONSOLE_MODE,
}

impl EchoOff {
    /// Switches the echo off; fails if stdin is no console.
    pub(crate) fn new() -> io::Result<Self> {
        // SAFETY: No preconditions; the handle belongs to the process and is
        // not closed here.
        let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) }?;
        let mut mode = CONSOLE_MODE::default();
        // SAFETY: `input` is the standard handle, `mode` is writable.
        unsafe { GetConsoleMode(input, &raw mut mode) }?;
        // SAFETY: `input` is a console input handle, as GetConsoleMode
        // succeeded.
        unsafe { SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) }?;
        Ok(Self { input, mode })
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        // SAFETY: The handle and the mode come from the same console.
        let _ = unsafe { SetConsoleMode(self.input, self.mode) };
    }
}
