// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Policies of the computer, set by an administrator for many computers.
//!
//! Under Windows values below `SOFTWARE\Policies\netmorph` of
//! `HKEY_LOCAL_MACHINE`, which only administrators can write. The policies
//! are described in `docs/deployment.md#policies`.

use std::io;
use std::path::PathBuf;

use crate::imp;

/// Name of the policy with the file of the central profiles.
pub const CENTRAL_PROFILES: &str = "CentralProfiles";

/// The file with the central profiles, `None` if the policy is not set.
/// Whether the path is usable is up to the caller.
pub fn central_profiles() -> io::Result<Option<PathBuf>> {
    Ok(imp::policy::read_text(CENTRAL_PROFILES)?.and_then(|text| path(&text)))
}

/// The path in the text of a policy; quotes around it are left out.
fn path(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"').trim();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_policy_is_not_set() {
        for text in ["", "  ", "\"\""] {
            assert_eq!(path(text), None, "{text:?}");
        }
        for text in [r"\\server\share\a b.json", r#" "\\server\share\a b.json" "#] {
            assert_eq!(path(text), Some(r"\\server\share\a b.json".into()));
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_missing_policy_is_none() {
        assert_eq!(imp::policy::read_text("netmorph-test").unwrap(), None);
    }

    #[test]
    #[cfg(not(windows))]
    fn unsupported_on_other_systems() {
        assert_eq!(
            central_profiles().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
