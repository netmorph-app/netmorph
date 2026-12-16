// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Updates of netmorph: versions, the files of a release and what the
//! service keeps while Setup replaces it.
//!
//! A release consists of `netmorph-<version>-setup.exe`, the same name with
//! `.sha256` for its checksum and `.sha256.sig` for the signature of the
//! checksum, on GitHub as well as in a folder named by a policy. The name of
//! a file is always built from the version, never taken from outside. Details in `docs/installer.md#updates-through-the-service`.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use netmorph_i18n::tr;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

pub use semver::Version;

use crate::signature::PublicKey;

/// Repository of the releases on GitHub.
pub const REPOSITORY: &str = "netmorph-app/netmorph";

/// Name of the folder below the program folder that holds the setup while it
/// runs.
pub const FOLDER_NAME: &str = "updates";

/// Name of the file in [`FOLDER_NAME`] with the [`PendingUpdate`].
pub const PENDING_FILE_NAME: &str = "pending.json";

/// Keys a release may be signed with, as in the `.pub` files of OpenSSH. The
/// second one is a reserve if the first is lost or stolen. The private keys
/// are neither in the repository nor on GitHub, see
/// `docs/development.md#signing`.
pub const RELEASE_KEYS: [&str; 2] = [
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAsg86XmonkSIQi0GWGQ3z7pWEH2i+036SFiO2VNUKK6 netmorph release",
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIF9DIUKaQQCsgavqKn7CZ5qsFCHigPB3wvwbO6U6vIX+ netmorph release reserve",
];

/// The version of this program.
pub fn current_version() -> Version {
    Version::parse(crate::VERSION).expect("Cargo checks the version of the package")
}

/// Name of the setup of a version.
pub fn setup_name(version: &Version) -> String {
    format!("netmorph-{version}-setup.exe")
}

/// Name of the file with the checksum of the setup.
pub fn checksum_name(version: &Version) -> String {
    format!("{}.sha256", setup_name(version))
}

/// Name of the file with the signature of the checksum.
pub fn signature_name(version: &Version) -> String {
    format!("{}.sig", checksum_name(version))
}

/// Address of the page of a release.
pub fn release_page(version: &Version) -> String {
    format!("https://github.com/{REPOSITORY}/releases/tag/v{version}")
}

/// The version in the address of the page of a release, to which GitHub
/// redirects from `releases/latest`.
pub fn version_of_release_page(address: &str) -> Option<Version> {
    let (_, tag) = address.rsplit_once("/releases/tag/")?;
    Version::parse(tag.strip_prefix('v')?).ok()
}

/// The highest version among the files of a folder. A setup without its
/// checksum or signature does not count: it may still be copied.
pub fn newest_version<'a>(file_names: impl IntoIterator<Item = &'a str>) -> Option<Version> {
    let names: Vec<&str> = file_names.into_iter().collect();
    names
        .iter()
        .filter_map(|name| {
            let version = name
                .strip_prefix("netmorph-")?
                .strip_suffix("-setup.exe")
                .and_then(|text| Version::parse(text).ok())?;
            [checksum_name(&version), signature_name(&version)]
                .iter()
                .all(|name| names.contains(&name.as_str()))
                .then_some(version)
        })
        .max()
}

/// Checks the signature of the file with the checksum: it has to be one of
/// the [`RELEASE_KEYS`] or of `own_key`, which a policy names for setups an
/// administrator built.
pub fn check_signature(
    checksum: &str,
    signature: &str,
    own_key: Option<&str>,
) -> Result<(), String> {
    let mut keys: Vec<PublicKey> = RELEASE_KEYS
        .iter()
        .filter_map(|key| PublicKey::parse(key))
        .collect();
    if let Some(key) = own_key {
        let key = PublicKey::parse(key).ok_or_else(|| tr!("update.the-key-in-the-policy"))?;
        keys.push(key);
    }
    if keys
        .iter()
        .any(|key| key.has_signed(checksum.as_bytes(), signature))
    {
        Ok(())
    } else {
        Err(tr!("update.the-signature-is-not-valid").to_owned())
    }
}

/// Compares the content of the setup with the file written by `sha256sum`:
/// the checksum in hexadecimal digits, blanks and the name of the setup.
pub fn check_setup(version: &Version, setup: &[u8], checksum: &str) -> Result<(), String> {
    let mut parts = checksum.split_whitespace();
    let (Some(expected), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(tr!("update.the-file-with-the-checksum").to_owned());
    };
    if name.trim_start_matches('*') != setup_name(version) {
        return Err(tr!("update.the-checksum-belongs-to-another", name));
    }
    let mut actual = String::with_capacity(64);
    for byte in Sha256::digest(setup) {
        let _ = write!(actual, "{byte:02x}");
    }
    if expected.eq_ignore_ascii_case(&actual) {
        Ok(())
    } else {
        Err(tr!("update.the-checksum-does-not-match").to_owned())
    }
}

/// A session in which the app ran before the update and starts again after
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppSession {
    /// ID of the session.
    pub id: u32,
    /// Whether the app shows its main window, otherwise only the tray icon.
    pub show_window: bool,
}

/// The update under way. The service writes it before it starts Setup, and
/// the service that runs afterwards reads it: the new version, or the old one
/// if Setup gave up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingUpdate {
    /// Version that started the update.
    pub from: Version,
    /// Version to install.
    pub to: Version,
    /// Where the app starts again.
    pub sessions: Vec<AppSession>,
}

impl PendingUpdate {
    /// Writes the file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        std::fs::write(path, serde_json::to_vec_pretty(self)?)
    }

    /// Reads the file and removes it, so that it counts once. `None` without
    /// a file; one that cannot be read is an error and removed as well.
    pub fn take(path: &Path) -> io::Result<Option<Self>> {
        let content = match std::fs::read(path) {
            Ok(content) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        std::fs::remove_file(path)?;
        Ok(Some(serde_json::from_slice(&content)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn this_program_has_a_version() {
        assert_eq!(current_version().to_string(), crate::VERSION);
    }

    #[test]
    fn the_version_comes_from_the_page_of_the_release() {
        let found = version("1.20.3");
        assert_eq!(
            version_of_release_page(&release_page(&found)),
            Some(found.clone())
        );
        for address in [
            "https://github.com/netmorph-app/netmorph/releases",
            "https://github.com/netmorph-app/netmorph/releases/tag/1.2.3",
            "https://github.com/netmorph-app/netmorph/releases/tag/v1.2",
            "https://github.com/netmorph-app/netmorph/releases/tag/v1.2.3/../x",
            "",
        ] {
            assert_eq!(version_of_release_page(address), None, "{address}");
        }
    }

    #[test]
    fn the_newest_complete_setup_counts() {
        let names = [
            "netmorph-0.9.0-setup.exe",
            "netmorph-0.9.0-setup.exe.sha256",
            "netmorph-0.9.0-setup.exe.sha256.sig",
            "netmorph-0.10.0-beta.1-setup.exe",
            "netmorph-0.10.0-beta.1-setup.exe.sha256",
            "netmorph-0.10.0-beta.1-setup.exe.sha256.sig",
            "netmorph-0.11.0-setup.exe",
            "netmorph-0.12.0-setup.exe",
            "netmorph-0.12.0-setup.exe.sha256",
            "netmorph-latest-setup.exe",
            "netmorph-latest-setup.exe.sha256",
            "profiles.json",
        ];
        // 0.11.0 has no checksum yet, 0.12.0 no signature.
        assert_eq!(newest_version(names), Some(version("0.10.0-beta.1")));
        assert_eq!(newest_version([]), None);
        assert!(version("0.10.0") > version("0.10.0-beta.1"));
    }

    #[test]
    fn the_checksum_has_to_match() {
        let version = version("0.2.0");
        // SHA-256 of "abc", FIPS 180-2.
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let check = |text: String| check_setup(&version, b"abc", &text);
        assert_eq!(check(format!("{sum}  netmorph-0.2.0-setup.exe\n")), Ok(()));
        assert_eq!(
            check(format!(
                "{} *netmorph-0.2.0-setup.exe\r\n",
                sum.to_uppercase()
            )),
            Ok(())
        );
        assert!(check(format!("{sum}  netmorph-0.1.0-setup.exe")).is_err());
        assert!(
            check(format!(
                "{}  netmorph-0.2.0-setup.exe",
                sum.replace('b', "c")
            ))
            .is_err()
        );
        for text in ["", sum, "a b c"] {
            assert!(check(text.to_owned()).is_err(), "{text}");
        }
    }

    #[test]
    fn a_checksum_counts_only_with_a_signature_of_a_known_key() {
        let checksum = "0123  netmorph-0.2.0-setup.exe\n";
        let (key, signature) =
            crate::signature::testing::sign(1, crate::signature::NAMESPACE, checksum.as_bytes());
        assert!(check_signature(checksum, &signature, None).is_err());
        assert_eq!(check_signature(checksum, &signature, Some(&key)), Ok(()));
        assert!(check_signature("0124", &signature, Some(&key)).is_err());
        assert!(check_signature(checksum, "", Some(&key)).is_err());
        assert!(
            RELEASE_KEYS
                .iter()
                .all(|key| PublicKey::parse(key).is_some())
        );
        // A key that cannot be read is told, not left out.
        let error = check_signature(checksum, &signature, Some("no key")).unwrap_err();
        assert!(error.contains("policy"), "{error}");
    }

    #[test]
    fn a_pending_update_is_read_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PENDING_FILE_NAME);
        assert_eq!(PendingUpdate::take(&path).unwrap(), None);
        let pending = PendingUpdate {
            from: version("0.1.0"),
            to: version("0.2.0"),
            sessions: vec![AppSession {
                id: 2,
                show_window: true,
            }],
        };
        pending.save(&path).unwrap();
        assert_eq!(PendingUpdate::take(&path).unwrap(), Some(pending));
        assert_eq!(PendingUpdate::take(&path).unwrap(), None);

        std::fs::write(&path, "no json").unwrap();
        assert!(PendingUpdate::take(&path).is_err());
        assert!(!path.exists());
    }
}
