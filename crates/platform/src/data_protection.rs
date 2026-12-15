// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Encryption of files with the key the system keeps for the account of the
//! calling process, under Windows through DPAPI.
//!
//! The service uses it for the profile file. It runs as LocalSystem, so
//! only LocalSystem of the same Windows installation decrypts the file,
//! neither a user of the computer nor another computer.

use std::io;

use netmorph_core::cipher::Cipher;

use crate::imp;

/// Encrypts for the account of the calling process on this computer.
#[derive(Debug, Clone, Copy, Default)]
pub struct AccountCipher;

impl Cipher for AccountCipher {
    fn encrypt(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        imp::data_protection::encrypt(plain)
    }

    fn decrypt(&self, encrypted: &[u8]) -> io::Result<Vec<u8>> {
        imp::data_protection::decrypt(encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn data_is_encrypted_and_decrypted() {
        for plain in [&b""[..], b"a password in a profile", &[7; 200_000]] {
            let encrypted = AccountCipher.encrypt(plain).unwrap();
            assert!(plain.is_empty() || !encrypted.windows(plain.len()).any(|part| part == plain));
            assert_eq!(AccountCipher.decrypt(&encrypted).unwrap(), plain);
        }
    }

    #[test]
    #[cfg(windows)]
    fn changed_data_is_refused() {
        let mut encrypted = AccountCipher.encrypt(b"content").unwrap();
        *encrypted.last_mut().unwrap() ^= 1;
        assert!(AccountCipher.decrypt(&encrypted).is_err());
        assert!(AccountCipher.decrypt(b"no encrypted data").is_err());
        assert!(AccountCipher.decrypt(b"").is_err());
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_are_not_supported() {
        for result in [AccountCipher.encrypt(b"x"), AccountCipher.decrypt(b"x")] {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Unsupported);
        }
    }
}
