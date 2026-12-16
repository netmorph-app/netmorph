// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Network drives of the user session through the WNet functions, which
//! `net use` and the Explorer use as well, and their passwords in the
//! credential store of the user.
//!
//! Drives belong to the logon session of the calling process. A process
//! with administrator rights after a UAC prompt has a session of its own
//! and neither sees nor changes the drives of the Explorer.
//!
//! A password is a generic credential of netmorph, one per shared folder
//! and user name, see [`target_name`]. Windows keeps it encrypted for the
//! user; only programs of that user read it.

use std::io;

use netmorph_i18n::tr;
use windows::Win32::Foundation::{
    ERROR_EXTENDED_ERROR, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_NOT_CONNECTED,
    ERROR_NOT_FOUND, HANDLE, NO_ERROR, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_TEMPORARY, CONNECT_UPDATE_PROFILE, NET_RESOURCE_SCOPE, NETRESOURCEW,
    RESOURCE_CONNECTED, RESOURCE_REMEMBERED, RESOURCETYPE_DISK, WNET_OPEN_ENUM_USAGE,
    WNetAddConnection2W, WNetCancelConnection2W, WNetCloseEnum, WNetEnumResourceW,
    WNetGetLastErrorW, WNetOpenEnumW,
};
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::{PCWSTR, PWSTR};

use netmorph_core::network_drives::{DriveLetter, MappedDrive, NetworkDrive, same_path};

use super::util::{io_error, wide};

/// Longest password in characters, the limit of Windows accounts.
pub(crate) const MAX_PASSWORD_LEN: usize = 256;

/// The network drives with a letter: those connected now and those Windows
/// connects again at sign-in, also if their server was not reachable then.
pub(crate) fn read() -> io::Result<Vec<MappedDrive>> {
    let connected = enumerate(RESOURCE_CONNECTED)?;
    let remembered = enumerate(RESOURCE_REMEMBERED)?;
    let mut drives: Vec<MappedDrive> = connected
        .into_iter()
        .map(|(letter, path)| MappedDrive {
            letter,
            reconnect: remembered
                .iter()
                .any(|(other, remote)| *other == letter && same_path(remote, &path)),
            path,
            connected: true,
        })
        .collect();
    for (letter, path) in remembered {
        if drives.iter().all(|drive| drive.letter != letter) {
            drives.push(MappedDrive {
                letter,
                path,
                connected: false,
                reconnect: true,
            });
        }
    }
    drives.sort_by_key(|drive| drive.letter);
    Ok(drives)
}

/// Closes an enumeration of WNetOpenEnumW.
struct Enumeration(HANDLE);

impl Drop for Enumeration {
    fn drop(&mut self) {
        // SAFETY: The handle came from WNetOpenEnumW and is closed once.
        let _ = unsafe { WNetCloseEnum(self.0) };
    }
}

/// Letter and shared folder of the disk resources of a scope that have a
/// drive letter.
fn enumerate(scope: NET_RESOURCE_SCOPE) -> io::Result<Vec<(DriveLetter, String)>> {
    let mut handle = HANDLE::default();
    // SAFETY: handle is writable; without a resource the whole scope is
    // enumerated.
    let opened = unsafe {
        WNetOpenEnumW(
            scope,
            RESOURCETYPE_DISK,
            WNET_OPEN_ENUM_USAGE(0),
            None,
            &raw mut handle,
        )
    };
    check(opened)?;
    let enumeration = Enumeration(handle);
    let mut found = Vec::new();
    // u64 elements align the buffer for NETRESOURCEW.
    let mut buffer = vec![0_u64; 2048];
    loop {
        let mut count = u32::MAX;
        let mut size = u32::try_from(buffer.len() * size_of::<u64>()).unwrap_or(u32::MAX);
        // SAFETY: buffer is writable for size bytes and aligned for
        // NETRESOURCEW; count and size are writable.
        let result = unsafe {
            WNetEnumResourceW(
                enumeration.0,
                &raw mut count,
                buffer.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        if result == ERROR_NO_MORE_ITEMS {
            return Ok(found);
        }
        if result == ERROR_MORE_DATA {
            // One entry needs more room: size holds the bytes needed.
            buffer.resize(
                (size as usize)
                    .div_ceil(size_of::<u64>())
                    .max(buffer.len() * 2),
                0,
            );
            continue;
        }
        check(result)?;
        // SAFETY: The call filled count entries at the start of the
        // buffer; their strings point into the buffer, which is not
        // changed while they are read.
        let entries = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize)
        };
        for entry in entries {
            if entry.lpLocalName.is_null() || entry.lpRemoteName.is_null() {
                continue;
            }
            // SAFETY: Both are NUL-terminated strings inside the buffer.
            let (local, remote) = unsafe {
                (
                    String::from_utf16_lossy(entry.lpLocalName.as_wide()),
                    String::from_utf16_lossy(entry.lpRemoteName.as_wide()),
                )
            };
            if let Ok(letter) = local.parse() {
                found.push((letter, remote));
            }
        }
    }
}

/// Connects the drive, with the password stored for its user name if there
/// is one. Windows never asks the user.
pub(crate) fn connect(drive: &NetworkDrive) -> io::Result<()> {
    let mut local = wide(drive.letter.to_string());
    let mut remote = wide(&drive.path);
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpLocalName: PWSTR(local.as_mut_ptr()),
        lpRemoteName: PWSTR(remote.as_mut_ptr()),
        ..NETRESOURCEW::default()
    };
    let user = (!drive.user_name.is_empty()).then(|| wide(&drive.user_name));
    let mut password = if user.is_some() {
        read_password(&drive.path, &drive.user_name)?
    } else {
        None
    };
    let pointer = |text: &Option<Vec<u16>>| {
        text.as_ref()
            .map_or(PCWSTR::null(), |text| PCWSTR(text.as_ptr()))
    };
    let flags = if drive.reconnect {
        CONNECT_UPDATE_PROFILE
    } else {
        CONNECT_TEMPORARY
    };
    // SAFETY: The resource and its strings, the password and the user name
    // are NUL-terminated or null and live for the whole call.
    let result = unsafe {
        WNetAddConnection2W(
            &raw const resource,
            pointer(&password),
            pointer(&user),
            flags,
        )
    };
    if let Some(password) = &mut password {
        password.fill(0);
    }
    check(result)
}

/// Disconnects the drive and removes it from the drives Windows connects
/// again at sign-in. Fails while files on it are open.
pub(crate) fn disconnect(letter: DriveLetter) -> io::Result<()> {
    let local = wide(letter.to_string());
    // SAFETY: local is NUL-terminated and lives for the whole call.
    let result =
        unsafe { WNetCancelConnection2W(PCWSTR(local.as_ptr()), CONNECT_UPDATE_PROFILE, false) };
    if result == ERROR_NOT_CONNECTED {
        return Ok(());
    }
    check(result)
}

/// The error of a WNet call; a provider-specific error with its own text.
fn check(result: WIN32_ERROR) -> io::Result<()> {
    if result == NO_ERROR {
        return Ok(());
    }
    if result == ERROR_EXTENDED_ERROR {
        let mut code = 0_u32;
        let mut text = [0_u16; 512];
        let mut provider = [0_u16; 128];
        // SAFETY: code and both buffers are writable for their length.
        let read = unsafe { WNetGetLastErrorW(&raw mut code, &mut text, &mut provider) };
        if read == NO_ERROR {
            let end = text
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(text.len());
            let text = String::from_utf16_lossy(&text[..end]);
            return Err(io::Error::other(tr!(
                "network-drives.network-error",
                text = text.trim(),
                code
            )));
        }
    }
    Err(io::Error::from_raw_os_error(result.0.cast_signed()))
}

/// Name of the credential with the password for a shared folder and a user
/// name, e.g. `netmorph:drive=\\server\share;user=plant\operator`. Lower
/// case and without `\` at the end, so that it does not depend on how the
/// path was typed.
pub(crate) fn target_name(path: &str, user_name: &str) -> String {
    format!(
        "netmorph:drive={};user={}",
        path.trim().trim_end_matches('\\').to_lowercase(),
        user_name.trim().to_lowercase()
    )
}

/// A credential read with CredReadW, freed on drop.
struct Credential(*mut CREDENTIALW);

impl Drop for Credential {
    fn drop(&mut self) {
        // SAFETY: The buffer came from CredReadW and is freed once.
        unsafe { CredFree(self.0.cast_const().cast()) };
    }
}

fn read_credential(path: &str, user_name: &str) -> io::Result<Option<Credential>> {
    let target = wide(target_name(path, user_name));
    let mut credential = std::ptr::null_mut();
    // SAFETY: target is NUL-terminated; credential receives a buffer that
    // Credential frees.
    let read = unsafe {
        CredReadW(
            PCWSTR(target.as_ptr()),
            CRED_TYPE_GENERIC,
            None,
            &raw mut credential,
        )
    };
    match read {
        Ok(()) => Ok(Some(Credential(credential))),
        Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

/// Whether a password is stored for the shared folder and the user name.
pub(crate) fn has_password(path: &str, user_name: &str) -> io::Result<bool> {
    read_credential(path, user_name).map(|credential| credential.is_some())
}

/// The stored password as a NUL-terminated string for WNet; the caller
/// overwrites it after use.
fn read_password(path: &str, user_name: &str) -> io::Result<Option<Vec<u16>>> {
    let Some(credential) = read_credential(path, user_name)? else {
        return Ok(None);
    };
    // SAFETY: CredReadW returned a valid credential that lives until drop.
    let (blob, size) = unsafe {
        (
            (*credential.0).CredentialBlob,
            (*credential.0).CredentialBlobSize,
        )
    };
    if blob.is_null() {
        return Ok(Some(vec![0]));
    }
    // SAFETY: The blob is readable for size bytes.
    let bytes = unsafe { std::slice::from_raw_parts(blob, size as usize) };
    Ok(Some(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .chain(Some(0))
            .collect(),
    ))
}

/// Stores the password for the shared folder and the user name, in place
/// of an earlier one.
pub(crate) fn store_password(path: &str, user_name: &str, password: &str) -> io::Result<()> {
    if password.chars().count() > MAX_PASSWORD_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            tr!(
                "network-drives.a-password-has-at-most",
                max_password_len = MAX_PASSWORD_LEN
            ),
        ));
    }
    let mut target = wide(target_name(path, user_name));
    let mut user = wide(user_name.trim());
    let mut comment = wide("Password of a network drive in netmorph");
    let mut blob: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        Comment: PWSTR(comment.as_mut_ptr()),
        CredentialBlobSize: u32::try_from(blob.len()).unwrap_or(u32::MAX),
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..CREDENTIALW::default()
    };
    // SAFETY: The credential and everything it points to live for the
    // whole call.
    let written = unsafe { CredWriteW(&raw const credential, 0) };
    blob.fill(0);
    written.map_err(io_error)
}

/// Removes the stored password; false if there was none.
pub(crate) fn remove_password(path: &str, user_name: &str) -> io::Result<bool> {
    let target = wide(target_name(path, user_name));
    // SAFETY: target is NUL-terminated and lives for the whole call.
    match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(true),
        Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}
