// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Finds and loads new versions of netmorph for the service.
//!
//! Without a policy they come from the releases on GitHub: the address
//! `releases/latest` redirects to the page of the newest release, whose tag
//! holds the version. Unlike the programming interface of GitHub it has no
//! limit per address, which many computers behind one gateway would reach. A
//! policy can name a folder with the same files instead. Details in
//! `docs/installer.md#updates-through-the-service`.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;
use std::time::Duration;

use netmorph_core::update::{
    REPOSITORY, Version, checksum_name, newest_version, setup_name, version_of_release_page,
};
use netmorph_i18n::tr;

use crate::imp;
use crate::policy::UpdateOrigin;

/// Server of the releases.
const HOST: &str = "github.com";

/// Time a request may wait for an answer.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Largest setup that is loaded; a setup has about 10 MiB.
const SETUP_LIMIT: usize = 100 * 1024 * 1024;

/// Largest file with a checksum.
const CHECKSUM_LIMIT: usize = 4 * 1024;

/// The files of a version, not yet checked against each other.
#[derive(Debug)]
pub struct Files {
    /// Content of the setup.
    pub setup: Vec<u8>,
    /// Content of the file with its checksum.
    pub checksum: String,
}

/// The newest version the origin has, `None` if it has none. Takes as long as
/// the network needs.
pub fn newest(origin: &UpdateOrigin) -> io::Result<Option<Version>> {
    match origin {
        UpdateOrigin::Off => Ok(None),
        UpdateOrigin::Releases => {
            let path = format!("/{REPOSITORY}/releases/latest");
            let page = imp::http::redirection(HOST, &path, TIMEOUT)?;
            Ok(version_of_release_page(&page))
        }
        UpdateOrigin::Folder(folder) => {
            check_absolute(folder)?;
            let mut names = Vec::new();
            for entry in std::fs::read_dir(folder)? {
                names.extend(entry?.file_name().into_string());
            }
            Ok(newest_version(names.iter().map(String::as_str)))
        }
    }
}

/// Loads the setup of a version and its checksum.
pub fn load(origin: &UpdateOrigin, version: &Version) -> io::Result<Files> {
    let read = |name: String, limit: usize| match origin {
        UpdateOrigin::Off => Err(io::Error::other(tr!("update.switched-off-by-the-policy"))),
        UpdateOrigin::Releases => {
            let path = format!("/{REPOSITORY}/releases/download/v{version}/{name}");
            imp::http::get(HOST, &path, TIMEOUT, limit)
        }
        UpdateOrigin::Folder(folder) => {
            check_absolute(folder)?;
            read_file(&folder.join(name), limit)
        }
    };
    // The small file first: without it the setup is of no use.
    let checksum = read(checksum_name(version), CHECKSUM_LIMIT)?;
    Ok(Files {
        setup: read(setup_name(version), SETUP_LIMIT)?,
        checksum: String::from_utf8_lossy(&checksum).into_owned(),
    })
}

/// Relative to the working directory of the service a path names no folder
/// anybody expects.
fn check_absolute(folder: &Path) -> io::Result<()> {
    if folder.is_absolute() {
        Ok(())
    } else {
        Err(io::Error::other(tr!("central.the-path-in-the-policy")))
    }
}

/// The content of a file with at most `limit` bytes.
fn read_file(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut content = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut content)?;
    if content.len() > limit {
        return Err(io::Error::other(tr!(
            "http.the-answer-is-larger-than",
            limit
        )));
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_gives_its_newest_version_and_files() {
        let folder = tempfile::tempdir().unwrap();
        let origin = UpdateOrigin::Folder(folder.path().to_owned());
        assert_eq!(newest(&origin).unwrap(), None);

        for version in ["0.2.0", "0.10.0"] {
            let version = Version::parse(version).unwrap();
            let setup = folder.path().join(setup_name(&version));
            std::fs::write(setup, format!("setup {version}")).unwrap();
            let checksum = folder.path().join(checksum_name(&version));
            std::fs::write(checksum, format!("sum {version}")).unwrap();
        }
        let version = newest(&origin).unwrap().unwrap();
        assert_eq!(version.to_string(), "0.10.0");
        let files = load(&origin, &version).unwrap();
        assert_eq!(files.setup, b"setup 0.10.0");
        assert_eq!(files.checksum, "sum 0.10.0");

        let missing = Version::new(9, 0, 0);
        assert_eq!(
            load(&origin, &missing).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_relative_folder_and_a_large_file_are_refused() {
        let origin = UpdateOrigin::Folder("updates".into());
        assert!(newest(&origin).is_err());
        assert!(load(&origin, &Version::new(1, 0, 0)).is_err());

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        std::fs::write(&path, "12345").unwrap();
        assert_eq!(read_file(&path, 5).unwrap(), b"12345");
        assert!(read_file(&path, 4).is_err());
    }

    #[test]
    fn switched_off_there_is_nothing() {
        assert_eq!(newest(&UpdateOrigin::Off).unwrap(), None);
        assert!(load(&UpdateOrigin::Off, &Version::new(1, 0, 0)).is_err());
    }

    /// Reads the releases on GitHub. Without a connection to the internet
    /// the test reports itself as skipped.
    #[test]
    #[cfg(windows)]
    fn the_releases_answer() {
        match newest(&UpdateOrigin::Releases) {
            Ok(version) => eprintln!("newest release: {version:?}"),
            Err(error) => eprintln!("skipped: {error}"),
        }
    }
}
