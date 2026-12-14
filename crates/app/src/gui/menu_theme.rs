// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Dark Win32 menus in the dark design of Windows, for the tray menu.
//!
//! Windows has no documented interface for this. Explorer and other programs
//! use functions of `uxtheme.dll` that are exported only by ordinal:
//! `SetPreferredAppMode` (135), `AllowDarkModeForWindow` (133) and
//! `FlushMenuThemes` (136), all from Windows 10 1903 (build 18362) on. On
//! older builds the ordinals belong to other functions, so they are only
//! called from that build on. If they are missing, the menu stays light.

use std::ffi::c_void;

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{PCSTR, w};

/// First build with `SetPreferredAppMode` at ordinal 135.
const FIRST_BUILD: u32 = 18362;

/// `PreferredAppMode::AllowDark`: menus follow the design of Windows.
const ALLOW_DARK: i32 = 1;

type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
type AllowDarkModeForWindow = unsafe extern "system" fn(HWND, bool) -> bool;
type FlushMenuThemes = unsafe extern "system" fn();

/// Lets the menus of the window `hwnd` follow the light or dark design of
/// Windows, also when it changes later.
pub fn allow_dark_menus(hwnd: *mut c_void) {
    if build_number().is_none_or(|build| build < FIRST_BUILD) {
        return;
    }
    // SAFETY: Loads a system library by name from System32 only.
    let Ok(module) =
        (unsafe { LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) })
    else {
        return;
    };
    let (Some(set_mode), Some(allow_window), Some(flush)) = (
        ordinal(module, 135),
        ordinal(module, 133),
        ordinal(module, 136),
    ) else {
        return;
    };
    // SAFETY: From build 18362 on the ordinals are these functions with
    // these signatures; `hwnd` is the live window of the tray icon. The
    // library stays loaded for the life of the process.
    unsafe {
        let set_mode: SetPreferredAppMode = std::mem::transmute(set_mode);
        let allow_window: AllowDarkModeForWindow = std::mem::transmute(allow_window);
        let flush: FlushMenuThemes = std::mem::transmute(flush);
        set_mode(ALLOW_DARK);
        allow_window(HWND(hwnd), true);
        flush();
    }
}

/// A function of the library by ordinal.
fn ordinal(module: HMODULE, number: u16) -> Option<unsafe extern "system" fn() -> isize> {
    // SAFETY: An ordinal is passed as the low word of the name pointer
    // (MAKEINTRESOURCEA); `module` is a loaded library.
    unsafe { GetProcAddress(module, PCSTR(usize::from(number) as *const u8)) }
}

/// Build number of Windows from the registry, e.g. 26100.
fn build_number() -> Option<u32> {
    let mut buffer = [0_u16; 16];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: Key and value names are constants; the buffer has room for
    // `size` bytes.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
    };
    if result.is_err() {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer[..(size as usize / 2)]);
    text.trim_end_matches('\0').parse().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn build_number_is_read() {
        assert!(super::build_number().is_some_and(|build| build >= 10240));
    }
}
