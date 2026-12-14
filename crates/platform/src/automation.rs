// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Where the log of the automatic activation is kept.
//!
//! The automation runs in the process of the user, see
//! `docs/automation.md#engine`.

use std::io;

use netmorph_core::log::{LOG_DIR_NAME, LogOptions};

/// Start of the names of the log files of the automation.
pub const LOG_PREFIX: &str = "automation";

/// A log file starts a new part at this size.
const LOG_FILE_BYTES: u64 = 1 << 20;

/// Log files kept, the newest.
const LOG_FILES: usize = 10;

/// Where the log of the automation of the current user is kept: the folder
/// `logs` in the data folder of the user, files named `automation-…`.
pub fn log_options() -> io::Result<LogOptions> {
    let mut options = LogOptions::new(crate::user_data_dir()?.join(LOG_DIR_NAME), LOG_PREFIX);
    options.max_file_bytes = LOG_FILE_BYTES;
    options.max_files = LOG_FILES;
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_have_no_log() {
        assert_eq!(
            log_options().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    #[cfg(windows)]
    fn the_log_is_below_local_app_data() {
        let options = log_options().unwrap();
        assert!(options.dir.ends_with("netmorph/logs"));
        assert_eq!(options.prefix, "automation");
    }
}
