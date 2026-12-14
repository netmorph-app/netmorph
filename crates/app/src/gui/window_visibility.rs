// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Hiding and showing the main window.
//!
//! GPUI can minimize and activate a window but not hide it, so the window is
//! hidden through its Win32 handle.

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SW_HIDE, SW_SHOW, ShowWindow};

fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Hides the window; it disappears from the taskbar.
pub fn hide(window: &Window) {
    if let Some(hwnd) = hwnd(window) {
        // SAFETY: `hwnd` belongs to a live GPUI window of this thread.
        // The return value is the previous visibility, not an error.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

/// Shows the window and brings it to the front.
pub fn show(window: &Window) {
    if let Some(hwnd) = hwnd(window) {
        // SAFETY: `hwnd` belongs to a live GPUI window of this thread.
        // The return value is the previous visibility, not an error.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
    }
    window.activate_window();
}

/// Whether the window is shown, not hidden by [`hide`].
pub fn is_visible(window: &Window) -> bool {
    // SAFETY: `hwnd` belongs to a live GPUI window of this thread.
    hwnd(window).is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool())
}
