// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Small helpers around Win32 types shared by the Windows modules.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
use std::path::PathBuf;

use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Globalization::{CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::PSECURITY_DESCRIPTOR;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{GUID, PCWSTR, PWSTR};

/// NUL-terminated UTF-16 copy of a string for Win32 calls.
pub(crate) fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

/// Takes ownership of a handle returned by a Win32 call.
pub(crate) fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: The caller passes a valid handle it owns and does not close
    // it elsewhere; OwnedHandle closes it once.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

/// Converts a Windows error into an I/O error, keeping a Win32 error code.
pub(crate) fn io_error(error: windows::core::Error) -> io::Error {
    // HRESULTs of facility WIN32 (0x8007xxxx) carry a Win32 error code.
    let code = error.code().0.cast_unsigned();
    if code & 0xFFFF_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((code & 0xFFFF).cast_signed())
    } else {
        io::Error::other(error)
    }
}

/// Path of a known folder such as `ProgramData`.
pub(crate) fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    // SAFETY: id is a valid known folder ID that lives for the whole call,
    // no flags and no token (current user) are passed.
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.map_err(io_error)?;
    // SAFETY: On success the pointer is a NUL-terminated string allocated by
    // the shell. It is copied before it is freed and not used afterwards.
    let wide = unsafe { path.as_wide() }.to_vec();
    // SAFETY: The string was allocated with the COM allocator and is freed
    // once, as SHGetKnownFolderPath requires.
    unsafe { CoTaskMemFree(Some(path.0.cast_const().cast())) };
    Ok(PathBuf::from(OsString::from_wide(&wide)))
}

/// The folder `System32`, where the programs of Windows are.
///
/// Programs are started from there by their full path, so that no program
/// of the same name in another folder runs instead.
pub(crate) fn system_directory() -> io::Result<PathBuf> {
    let mut buffer = [0_u16; 260];
    // SAFETY: buffer is writable for its length.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length > buffer.len() {
        return Err(io::Error::other(
            "the path of the system folder is too long",
        ));
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// The output of a console program as text: UTF-8 if it is, otherwise in
/// the code page of the console, which programs without a setting of their
/// own write.
pub(crate) fn console_text(bytes: &[u8]) -> String {
    text_in(CP_OEMCP, bytes)
}

/// Text as UTF-8 if it is, otherwise in a code page.
fn text_in(code_page: u32, bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: bytes is readable; without a buffer the call returns the
    // length needed.
    let length = unsafe { MultiByteToWideChar(code_page, flags, bytes, None) };
    let Ok(length) = usize::try_from(length) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    let mut wide = vec![0_u16; length];
    // SAFETY: bytes is readable and wide is writable for the length the
    // first call returned.
    let written = unsafe { MultiByteToWideChar(code_page, flags, bytes, Some(&mut wide)) };
    match usize::try_from(written) {
        Ok(written) if written > 0 => String::from_utf16_lossy(&wide[..written.min(length)]),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// A string allocated by the system with `LocalAlloc`.
pub(crate) struct LocalString(pub(crate) PWSTR);

impl LocalString {
    /// Copies the string.
    pub(crate) fn to_string_lossy(&self) -> String {
        // SAFETY: The system returned a valid NUL-terminated string that
        // lives until drop.
        String::from_utf16_lossy(unsafe { self.0.as_wide() })
    }
}

impl Drop for LocalString {
    fn drop(&mut self) {
        // SAFETY: The string was allocated with LocalAlloc by the call that
        // returned it and is freed exactly once here.
        unsafe { LocalFree(Some(HLOCAL(self.0.0.cast()))) };
    }
}

/// A self-relative security descriptor built from SDDL.
pub(crate) struct SecurityDescriptor(pub(crate) PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    /// Builds the descriptor from its SDDL form.
    pub(crate) fn from_sddl(sddl: &str) -> io::Result<Self> {
        let text = wide(sddl);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: text is a NUL-terminated string that outlives the call;
        // descriptor receives a LocalAlloc'd buffer that Drop frees.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(text.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(io_error)?;
        Ok(Self(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: The descriptor was allocated with LocalAlloc by
        // ConvertStringSecurityDescriptorToSecurityDescriptorW and is freed
        // exactly once here.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

// SAFETY: The descriptor is an immutable heap buffer owned by this value;
// Win32 only reads it, from any thread.
unsafe impl Send for SecurityDescriptor {}
// SAFETY: See Send; shared references only pass it to read-only calls.
unsafe impl Sync for SecurityDescriptor {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_of_a_code_page_is_read() {
        // 0x81 is the letter u with diaeresis in the code page 850 and no
        // valid UTF-8.
        assert_eq!(text_in(850, b"f\x81r"), "f\u{fc}r");
        assert_eq!(text_in(850, "f\u{fc}r".as_bytes()), "f\u{fc}r");
    }
}
