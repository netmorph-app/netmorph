// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Who is signed in at the computer. The service asks before it activates
//! profiles on its own: it does so only while nobody is signed in. Details
//! in `docs/automation.md#activation-before-sign-in`.

use std::io;

use crate::imp;

/// The users signed in at the computer, written `DOMAIN\name`, one per
/// session: at the console, over Remote Desktop and those of sessions that
/// are locked or disconnected. Empty while the computer shows the sign-in
/// screen only.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn signed_in_users() -> io::Result<Vec<String>> {
    imp::sessions::signed_in_users()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_report_unsupported() {
        assert_eq!(
            signed_in_users().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    /// Whoever runs the test in a session of their own is in the list. A
    /// runner that is a service has no session with a user; then the list
    /// only has to be readable.
    #[test]
    #[cfg(windows)]
    fn the_user_of_an_interactive_session_is_signed_in() {
        let users = signed_in_users().unwrap();
        let me = crate::conditions::user_name().unwrap();
        if std::env::var_os("SESSIONNAME").is_some() {
            assert!(
                users.iter().any(|user| user.eq_ignore_ascii_case(&me)),
                "{me} not in {users:?}"
            );
        }
        assert!(users.iter().all(|user| !user.is_empty()));
    }
}
