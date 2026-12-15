// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Encrypted form of the profile file: a header line that names the form,
//! followed by the content as the operating system encrypted it.
//!
//! The file itself tells whether it is encrypted, so no other file has to
//! agree with it. The encryption comes from the platform layer
//! (`netmorph_platform::data_protection`). Design:
//! `docs/profile-store.md#encryption`.

use std::fmt;
use std::io;

/// First line of an encrypted profile file. No JSON starts like this, so a
/// version without encryption rejects the file instead of misreading it.
const HEADER: &[u8] = b"netmorph encrypted profiles 1\n";

/// Encrypts data so that only the service of this computer decrypts it.
pub trait Cipher: fmt::Debug + Send + Sync {
    /// Encrypts `plain`.
    fn encrypt(&self, plain: &[u8]) -> io::Result<Vec<u8>>;

    /// Decrypts what [`encrypt`](Self::encrypt) returned. Fails if it was
    /// encrypted elsewhere or changed since.
    fn decrypt(&self, encrypted: &[u8]) -> io::Result<Vec<u8>>;
}

/// Stands for a system without encryption: every call fails.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCipher;

impl Cipher for NoCipher {
    fn encrypt(&self, _plain: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn decrypt(&self, _encrypted: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Whether the bytes are an encrypted profile file.
pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(HEADER)
}

/// The encrypted file with this content.
pub(crate) fn seal(cipher: &dyn Cipher, plain: &[u8]) -> io::Result<Vec<u8>> {
    let encrypted = cipher
        .encrypt(plain)
        .map_err(|error| with_text("the file cannot be encrypted", &error))?;
    Ok([HEADER, &encrypted].concat())
}

/// The content of an encrypted file, `None` if the file is not encrypted.
pub(crate) fn open(cipher: &dyn Cipher, bytes: &[u8]) -> io::Result<Option<Vec<u8>>> {
    bytes
        .strip_prefix(HEADER)
        .map(|encrypted| {
            cipher.decrypt(encrypted).map_err(|error| {
                with_text(
                    "the file is encrypted and cannot be decrypted, it may come from another \
                     computer or Windows installation",
                    &error,
                )
            })
        })
        .transpose()
}

fn with_text(text: &str, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{text}: {error}"))
}

/// Reversible stand-in for tests. The key stands for the computer: data
/// encrypted with another key is refused.
#[cfg(any(test, feature = "test-kinds"))]
#[derive(Debug, Clone, Copy)]
pub struct TestCipher(pub u8);

#[cfg(any(test, feature = "test-kinds"))]
impl Cipher for TestCipher {
    fn encrypt(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        Ok(std::iter::once(self.0)
            .chain(plain.iter().map(|byte| !byte))
            .collect())
    }

    fn decrypt(&self, encrypted: &[u8]) -> io::Result<Vec<u8>> {
        match encrypted.split_first() {
            Some((key, rest)) if *key == self.0 => Ok(rest.iter().map(|byte| !byte).collect()),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "wrong key")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_content_is_marked_and_opens_again() {
        let sealed = seal(&TestCipher(1), b"secret").unwrap();
        assert!(is_encrypted(&sealed));
        assert!(!sealed.windows(6).any(|part| part == b"secret"));
        assert_eq!(
            open(&TestCipher(1), &sealed).unwrap().as_deref(),
            Some(&b"secret"[..])
        );
    }

    #[test]
    fn plain_content_is_not_decrypted() {
        for plain in [&b""[..], b"{}", b"netmorph encrypted"] {
            assert!(!is_encrypted(plain));
            assert_eq!(open(&NoCipher, plain).unwrap(), None);
        }
    }

    #[test]
    fn content_of_another_computer_is_refused() {
        let sealed = seal(&TestCipher(1), b"secret").unwrap();
        let error = open(&TestCipher(2), &sealed).unwrap_err();
        assert!(error.to_string().contains("another computer"), "{error}");
        assert!(error.to_string().ends_with("wrong key"), "{error}");
    }
}
