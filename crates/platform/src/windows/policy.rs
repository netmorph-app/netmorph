// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Policies in the registry.

use std::io;

use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

use super::registry;

/// Key of the policies, writable for administrators only.
const KEY: &str = r"SOFTWARE\Policies\netmorph";

pub(crate) fn read_text(name: &str) -> io::Result<Option<String>> {
    registry::read_text(HKEY_LOCAL_MACHINE, KEY, name)
}
