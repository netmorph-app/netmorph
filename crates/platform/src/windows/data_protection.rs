// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! DPAPI: `CryptProtectData` and `CryptUnprotectData` with the key of the
//! account. `CRYPTPROTECT_LOCAL_MACHINE` is not used, because every user of
//! the computer could decrypt the data then.

use std::io;

use netmorph_i18n::tr;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

use super::util::io_error;

pub(crate) fn encrypt(plain: &[u8]) -> io::Result<Vec<u8>> {
    let input = blob(plain)?;
    let mut output = LocalBlob::default();
    // SAFETY: input points to `plain`, which outlives the call and is only
    // read; output receives a buffer that its Drop frees.
    unsafe {
        CryptProtectData(
            &raw const input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output.0,
        )
    }
    .map_err(io_error)?;
    Ok(output.to_vec())
}

pub(crate) fn decrypt(encrypted: &[u8]) -> io::Result<Vec<u8>> {
    let input = blob(encrypted)?;
    let mut output = LocalBlob::default();
    // SAFETY: input points to `encrypted`, which outlives the call and is
    // only read; no description is asked for; output receives a buffer that
    // its Drop frees.
    unsafe {
        CryptUnprotectData(
            &raw const input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut output.0,
        )
    }
    .map_err(io_error)?;
    Ok(output.to_vec())
}

/// The bytes as input of a call, which only reads them.
fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                tr!("data-protection.the-data-is-too-large"),
            )
        })?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

/// A buffer the system allocated with `LocalAlloc`, empty before the call.
#[derive(Default)]
struct LocalBlob(CRYPT_INTEGER_BLOB);

impl LocalBlob {
    fn to_vec(&self) -> Vec<u8> {
        if self.0.pbData.is_null() {
            return Vec::new();
        }
        // SAFETY: The call that filled the blob returned a buffer of cbData
        // bytes, which lives until drop.
        unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }.to_vec()
    }
}

impl Drop for LocalBlob {
    fn drop(&mut self) {
        // SAFETY: The buffer is null, which LocalFree accepts, or was
        // allocated with LocalAlloc and is freed exactly once here.
        unsafe { LocalFree(Some(HLOCAL(self.0.pbData.cast()))) };
    }
}
