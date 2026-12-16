// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Signatures of releases as `ssh-keygen -Y sign` writes them: Ed25519 over
//! the SHA-512 hash of a file, in the format
//! [`PROTOCOL.sshsig`](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL.sshsig)
//! of OpenSSH.
//!
//! For a known key and purpose everything in such a signature but its last 64
//! bytes is fixed. The check therefore builds the expected beginning and
//! compares it, instead of reading fields somebody else wrote.

use base64ct::{Base64, Encoding as _};
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest as _, Sha512};

/// Purpose a release is signed for, the option `-n` of `ssh-keygen`. A
/// signature made with the same key for something else does not count.
pub const NAMESPACE: &str = "netmorph-release";

const KEY_TYPE: &str = "ssh-ed25519";
const MAGIC: &[u8] = b"SSHSIG";
const VERSION: u32 = 1;
const HASH: &str = "sha512";
const BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const END: &str = "-----END SSH SIGNATURE-----";

/// Public key a release is signed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    key: VerifyingKey,
    /// The key as SSH encodes it, part of every signature.
    encoded: Vec<u8>,
}

impl PublicKey {
    /// Reads a key in the form of a `.pub` file: `ssh-ed25519`, the key in
    /// Base64 and optionally a comment. `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split_whitespace();
        if parts.next()? != KEY_TYPE {
            return None;
        }
        let encoded = Base64::decode_vec(parts.next()?).ok()?;
        let mut start = Vec::new();
        push(&mut start, KEY_TYPE.as_bytes());
        push_length(&mut start, ed25519_dalek::PUBLIC_KEY_LENGTH);
        let key = encoded.strip_prefix(start.as_slice())?.try_into().ok()?;
        Some(Self {
            key: VerifyingKey::from_bytes(key).ok()?,
            encoded,
        })
    }

    /// Whether `signature`, the content of a `.sig` file, is one of this key
    /// for `content` and [`NAMESPACE`].
    pub fn has_signed(&self, content: &[u8], signature: &str) -> bool {
        self.signature_bytes(signature).is_some_and(|signature| {
            let mut signed = MAGIC.to_vec();
            push(&mut signed, NAMESPACE.as_bytes());
            push(&mut signed, b"");
            push(&mut signed, HASH.as_bytes());
            push(&mut signed, &Sha512::digest(content));
            self.key.verify_strict(&signed, &signature).is_ok()
        })
    }

    /// The bytes after the beginning every signature of this key has.
    fn signature_bytes(&self, text: &str) -> Option<Signature> {
        let body: String = text
            .trim()
            .strip_prefix(BEGIN)?
            .strip_suffix(END)?
            .split_whitespace()
            .collect();
        let blob = Base64::decode_vec(&body).ok()?;

        let mut start = MAGIC.to_vec();
        start.extend(VERSION.to_be_bytes());
        push(&mut start, &self.encoded);
        push(&mut start, NAMESPACE.as_bytes());
        // Reserved.
        push(&mut start, b"");
        push(&mut start, HASH.as_bytes());
        let mut signature = Vec::new();
        push(&mut signature, KEY_TYPE.as_bytes());
        push_length(&mut signature, Signature::BYTE_SIZE);
        push_length(&mut start, signature.len() + Signature::BYTE_SIZE);
        start.extend(signature);
        Signature::from_slice(blob.strip_prefix(start.as_slice())?).ok()
    }
}

/// Adds a text as SSH encodes it: its length, then its bytes.
fn push(target: &mut Vec<u8>, text: &[u8]) {
    push_length(target, text.len());
    target.extend(text);
}

fn push_length(target: &mut Vec<u8>, length: usize) {
    let length = u32::try_from(length).expect("the texts of a signature are short");
    target.extend(length.to_be_bytes());
}

/// Signatures for tests, also those of other crates.
#[cfg(any(test, feature = "test-kinds"))]
pub mod testing {
    use super::*;

    /// Signs like `ssh-keygen` with a key made of `seed`. Returns the public
    /// key as in a `.pub` file and the signature.
    pub fn sign(seed: u8, namespace: &str, content: &[u8]) -> (String, String) {
        use ed25519_dalek::Signer as _;

        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let mut encoded = Vec::new();
        push(&mut encoded, KEY_TYPE.as_bytes());
        push(&mut encoded, key.verifying_key().as_bytes());
        let mut signed = MAGIC.to_vec();
        for part in [namespace.as_bytes(), b"", HASH.as_bytes()] {
            push(&mut signed, part);
        }
        push(&mut signed, &Sha512::digest(content));
        let mut signature = Vec::new();
        push(&mut signature, KEY_TYPE.as_bytes());
        push(&mut signature, &key.sign(&signed).to_bytes());
        let mut blob = MAGIC.to_vec();
        blob.extend(VERSION.to_be_bytes());
        for part in [
            encoded.as_slice(),
            namespace.as_bytes(),
            b"",
            HASH.as_bytes(),
            &signature,
        ] {
            push(&mut blob, part);
        }
        (
            format!("{KEY_TYPE} {} test", Base64::encode_string(&encoded)),
            format!("{BEGIN}\n{}\n{END}\n", Base64::encode_string(&blob)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::testing::sign;
    use super::*;
    use crate::update::RELEASE_KEYS;

    /// Written by `ssh-keygen -Y sign -n netmorph-release` with the release
    /// key for [`CONTENT`].
    const SIGNATURE: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAgCyDzpeaieRIhCLQZYZDfPulYQf
aL7TfpIWI7ZU1QoroAAAAQbmV0bW9ycGgtcmVsZWFzZQAAAAAAAAAGc2hhNTEyAAAAUwAA
AAtzc2gtZWQyNTUxOQAAAEDGin6RMVMX4dbNAMFzKn6FvCQamh0csg1QRj0f5atfajcGwx
p0YRD5msAIpcYy/8jv1sghpI1Ta7ZD+NiWc78C
-----END SSH SIGNATURE-----
";
    const CONTENT: &[u8] = b"test of the release signature\n";

    #[test]
    fn a_signature_of_openssh_counts_for_its_key_and_content() {
        let [release, reserve] = RELEASE_KEYS.map(|key| PublicKey::parse(key).unwrap());
        assert!(release.has_signed(CONTENT, SIGNATURE));
        assert!(release.has_signed(CONTENT, &SIGNATURE.replace('\n', "\r\n")));
        assert!(!release.has_signed(b"test of the release signature", SIGNATURE));
        assert!(!reserve.has_signed(CONTENT, SIGNATURE));
    }

    #[test]
    fn every_changed_character_breaks_a_signature() {
        let key = PublicKey::parse(RELEASE_KEYS[0]).unwrap();
        let body = SIGNATURE.find('\n').unwrap()..SIGNATURE.rfind(END).unwrap();
        for index in body {
            let mut changed = SIGNATURE.as_bytes().to_vec();
            changed[index] = match changed[index] {
                b'\n' => continue,
                b'A' => b'B',
                _ => b'A',
            };
            let changed = String::from_utf8(changed).unwrap();
            assert!(!key.has_signed(CONTENT, &changed), "{index}");
        }
        for text in ["", BEGIN, END, &SIGNATURE[..200], "no signature"] {
            assert!(!key.has_signed(CONTENT, text), "{text}");
        }
    }

    #[test]
    fn a_signature_for_another_purpose_does_not_count() {
        let (key, signature) = sign(7, NAMESPACE, CONTENT);
        let key = PublicKey::parse(&key).unwrap();
        assert!(key.has_signed(CONTENT, &signature));
        let (_, signature) = sign(7, "git", CONTENT);
        assert!(!key.has_signed(CONTENT, &signature));
    }

    #[test]
    fn only_ed25519_keys_are_read() {
        let key = RELEASE_KEYS[0];
        assert!(PublicKey::parse(&format!("{key} comment with blanks")).is_some());
        for text in [
            "",
            KEY_TYPE,
            "ssh-ed25519 AAAA",
            "ssh-ed25519 no-base64!",
            &key.replace(KEY_TYPE, "ssh-rsa"),
            &key[..KEY_TYPE.len() + 60],
        ] {
            assert_eq!(PublicKey::parse(text), None, "{text}");
        }
    }
}
