// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! The hosts file of the computer and the DNS cache.
//!
//! Reading needs no administrator rights, writing and clearing the cache
//! do. The service applies the setting `hosts` through [`ComputerHosts`].
//! Details in `docs/network.md#setting-hosts`.

use std::io;
use std::path::PathBuf;

use netmorph_core::hosts::HostsFile;

use crate::imp;

/// Path of the hosts file.
///
/// On systems without an implementation the error kind is
/// [`io::ErrorKind::Unsupported`].
pub fn path() -> io::Result<PathBuf> {
    imp::hosts::path()
}

/// The content of the hosts file; empty if it does not exist.
pub fn read() -> io::Result<Vec<u8>> {
    imp::hosts::read_file(&path()?)
}

/// Replaces the content of the hosts file, keeping its permissions.
pub fn write(content: &[u8]) -> io::Result<()> {
    imp::hosts::write_file(&path()?, content)
}

/// Clears the DNS cache of the computer.
pub fn clear_dns_cache() -> io::Result<()> {
    imp::hosts::clear_dns_cache()
}

/// The hosts file of this computer for [`netmorph_core::hosts::apply`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComputerHosts;

impl HostsFile for ComputerHosts {
    fn read(&self) -> Result<Vec<u8>, String> {
        let path = path().map_err(|error| error.to_string())?;
        imp::hosts::read_file(&path).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn write(&self, content: &[u8]) -> Result<(), String> {
        let path = path().map_err(|error| error.to_string())?;
        imp::hosts::write_file(&path, content)
            .map_err(|error| format!("{}: {error}", path.display()))
    }

    fn clear_dns_cache(&self) -> Result<(), String> {
        clear_dns_cache().map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        assert_eq!(path().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(read().unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    /// Reading needs no rights and changes nothing.
    #[test]
    #[cfg(windows)]
    fn the_hosts_file_is_found_and_read() {
        let path = path().unwrap();
        assert!(path.is_absolute(), "{}", path.display());
        assert!(!path.to_string_lossy().contains('%'), "{}", path.display());
        assert!(path.ends_with(r"drivers\etc\hosts"), "{}", path.display());
        let content = read().unwrap();
        netmorph_core::hosts::HostsSetting::from_file(&content).unwrap();
    }

    /// Replacing keeps the permissions of the file and creates a missing
    /// one; no file is left behind.
    #[test]
    #[cfg(windows)]
    fn a_file_is_replaced_and_created() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("hosts");
        assert_eq!(imp::hosts::read_file(&file).unwrap(), b"");
        imp::hosts::write_file(&file, b"first\r\n").unwrap();
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        imp::hosts::write_file(&file, b"second\r\n").unwrap();
        assert_eq!(imp::hosts::read_file(&file).unwrap(), b"second\r\n");
        let names: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["hosts"]);
        // A file another process keeps open is written in place.
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE.
            let _open = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0x1 | 0x2)
                .open(&file)
                .unwrap();
            imp::hosts::write_file(&file, b"in place\r\n").unwrap();
        }
        assert_eq!(imp::hosts::read_file(&file).unwrap(), b"in place\r\n");
        imp::hosts::write_file(&file, b"second\r\n").unwrap();
        // A read-only file cannot be replaced, and stays as it was.
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions.clone()).unwrap();
        assert!(imp::hosts::write_file(&file, b"third\r\n").is_err());
        assert_eq!(imp::hosts::read_file(&file).unwrap(), b"second\r\n");
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "only to delete the test folder"
        )]
        permissions.set_readonly(false);
        std::fs::set_permissions(&file, permissions).unwrap();
    }

    /// Writes entries of `.invalid` names into the hosts file of this
    /// computer, resolves one and removes them again. It changes a file of
    /// the system, so it runs only with `NETMORPH_TEST_SYSTEM_HOSTS=1`.
    #[test]
    #[cfg(windows)]
    fn entries_are_written_resolved_and_removed() {
        use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs as _};

        use netmorph_core::activation::StepStatus;
        use netmorph_core::hosts::{HostsEntry, HostsSetting, apply};

        let test = "hosts::entries_are_written_resolved_and_removed";
        if std::env::var_os("NETMORPH_TEST_SYSTEM_HOSTS").is_none_or(|value| value != "1") {
            eprintln!("{test}: skipped, set NETMORPH_TEST_SYSTEM_HOSTS=1 to run it");
            return;
        }
        if !crate::security::is_elevated_admin().unwrap() {
            eprintln!("{test}: skipped, needs administrator rights");
            return;
        }
        let before = read().unwrap();
        let address = IpAddr::V4(Ipv4Addr::new(198, 18, 0, 77));
        let names: Vec<String> = (1..=10)
            .map(|number| format!("netmorph-test{number}.invalid"))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let setting = HostsSetting {
            entries: vec![HostsEntry::new(address, &names)],
        };
        let outcome = apply(&setting, &ComputerHosts);
        let resolved: Vec<IpAddr> = ("netmorph-test10.invalid", 0)
            .to_socket_addrs()
            .map(|found| found.map(|socket| socket.ip()).collect())
            .unwrap_or_default();
        let again = apply(&setting, &ComputerHosts);
        let removed = apply(&HostsSetting::default(), &ComputerHosts);
        let after = read().unwrap();
        if after != before {
            // Restore before checking: a line end netmorph added in front
            // of its block stays after removing it.
            write(&before).unwrap();
        }
        assert_eq!(
            outcome.status,
            StepStatus::Succeeded,
            "{:?}",
            outcome.message
        );
        // The tenth name is on a line of its own, which Windows reads.
        assert_eq!(resolved, [address]);
        assert_eq!(again.status, StepStatus::Skipped, "{:?}", again.message);
        assert_eq!(
            removed.status,
            StepStatus::Succeeded,
            "{:?}",
            removed.message
        );
        assert_eq!(after.trim_ascii_end(), before.trim_ascii_end());
        assert_eq!(read().unwrap(), before);
    }
}
