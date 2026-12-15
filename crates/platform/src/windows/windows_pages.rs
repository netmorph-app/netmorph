// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Opens pages of the Windows settings through the shell. Files are opened
//! with their full path in the system folder.

use std::io;

use netmorph_core::programs::ProgramStart;
use netmorph_core::windows_pages::{PageTarget, WindowsPage};

use super::programs;
use super::util::system_directory;

pub(crate) fn open(page: WindowsPage) -> io::Result<()> {
    programs::start(&ProgramStart::new(path(page)?)).map(|_| ())
}

/// What the shell opens for the page.
fn path(page: WindowsPage) -> io::Result<String> {
    Ok(match page.target() {
        PageTarget::SystemFile(name) => system_directory()?.join(name).display().to_string(),
        PageTarget::Address(address) => address.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn files_of_the_pages_exist() {
        for page in WindowsPage::ALL {
            if matches!(page.target(), PageTarget::SystemFile(_)) {
                let path = path(page).unwrap();
                assert!(Path::new(&path).is_file(), "{path} is missing");
            }
        }
    }
}
