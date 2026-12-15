// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Opens pages of the Windows settings in the session of the user.
//!
//! Details in `docs/tools.md#windows-settings`.

use std::io;

use netmorph_core::windows_pages::WindowsPage;

use crate::imp;

/// Opens the page. Blocks while Windows asks for administrator rights;
/// call it on a thread for blocking work.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn open(page: WindowsPage) -> io::Result<()> {
    imp::windows_pages::open(page)
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        use super::*;

        assert_eq!(
            open(WindowsPage::Firewall).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
