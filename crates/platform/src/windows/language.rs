// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Display languages of Windows.

use windows::Win32::Globalization::{
    GetSystemPreferredUILanguages, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
};
use windows::core::PWSTR;

/// Tag of the first display language of the current user, e.g. `de-DE`.
pub(crate) fn of_user() -> Option<String> {
    first(|count, buffer, length| {
        // SAFETY: `first` passes a writable buffer of `length` characters or
        // none to ask for the length.
        unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, count, buffer, length) }
    })
}

/// Tag of the first display language of the computer.
pub(crate) fn of_system() -> Option<String> {
    first(|count, buffer, length| {
        // SAFETY: As in `of_user`.
        unsafe { GetSystemPreferredUILanguages(MUI_LANGUAGE_NAME, count, buffer, length) }
    })
}

/// The first of the languages that `read` writes one after the other, each
/// ended by a null character.
fn first(
    read: impl Fn(&mut u32, Option<PWSTR>, &mut u32) -> windows::core::Result<()>,
) -> Option<String> {
    let (mut count, mut length) = (0, 0);
    read(&mut count, None, &mut length).ok()?;
    let mut buffer = vec![0; usize::try_from(length).ok()?];
    read(&mut count, Some(PWSTR(buffer.as_mut_ptr())), &mut length).ok()?;
    let tag = buffer.split(|&unit| unit == 0).next()?;
    (!tag.is_empty()).then(|| String::from_utf16_lossy(tag))
}
