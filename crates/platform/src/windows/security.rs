// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Administrator rights, protected program location and the data folder of
//! the service.

use std::fs;
use std::io;
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, CheckTokenMembership, CreateWellKnownSid, DACL_SECURITY_INFORMATION,
    LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION, PSID,
    SE_PRIVILEGE_ENABLED, SetKernelObjectSecurity, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    TOKEN_QUERY, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, DELETE, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FileDispositionInfo, GetFileInformationByHandle, OPEN_EXISTING, READ_CONTROL,
    SetFileInformationByHandle, WRITE_DAC, WRITE_OWNER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;
use windows::core::{BOOL, PCWSTR, w};

use super::util::{SecurityDescriptor, io_error, known_folder, owned, wide};

/// Owner Administrators; SYSTEM and Administrators full access, inherited by
/// everything below; nothing inherited from the parent folder.
const ROOT_SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
/// Owner Administrators and only the access inherited from the data folder.
const CHILD_DIR_SDDL: &str = "O:BAD:(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)";
/// Like [`CHILD_DIR_SDDL`] for a file.
const CHILD_FILE_SDDL: &str = "O:BAD:(A;ID;FA;;;SY)(A;ID;FA;;;BA)";

/// Largest size of a SID in bytes (`SECURITY_MAX_SID_SIZE`).
const MAX_SID_SIZE: usize = 68;

/// Whether the current process runs elevated as an administrator.
///
/// An administrator without elevation is not one here.
pub fn is_elevated_admin() -> io::Result<bool> {
    token_is_admin(None)
}

/// Whether a token, or the token of the current thread or process for
/// `None`, has the Administrators group enabled.
pub(crate) fn token_is_admin(token: Option<HANDLE>) -> io::Result<bool> {
    let mut sid = well_known_sid(WinBuiltinAdministratorsSid)?;
    let mut member = BOOL(0);
    // SAFETY: sid holds a valid SID for the duration of the call; token is
    // either None or a valid token handle owned by the caller.
    unsafe { CheckTokenMembership(token, PSID(sid.as_mut_ptr().cast()), &mut member) }
        .map_err(io_error)?;
    Ok(member.as_bool())
}

fn well_known_sid(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Vec<u8>> {
    let mut sid = vec![0u8; MAX_SID_SIZE];
    let mut len = MAX_SID_SIZE as u32;
    // SAFETY: sid is a writable buffer of len bytes, large enough for any SID.
    unsafe { CreateWellKnownSid(kind, None, Some(PSID(sid.as_mut_ptr().cast())), &mut len) }
        .map_err(io_error)?;
    sid.truncate(len as usize);
    Ok(sid)
}

/// Whether `path` lies below the program folder of the system
/// (`%ProgramFiles%`), which only administrators may change.
pub fn is_protected_location(path: &Path) -> io::Result<bool> {
    let program_files = fs::canonicalize(known_folder(&FOLDERID_ProgramFiles)?)?;
    Ok(fs::canonicalize(path)?.starts_with(program_files))
}

/// What [`secure_data_dir`] changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SecuredDir {
    /// Links and foreign entries that were removed.
    pub removed: Vec<PathBuf>,
}

/// Creates the data folder of the service, or takes over an existing one.
///
/// Owner becomes Administrators, full access only for SYSTEM and
/// Administrators, nothing inherited from the parent folder. Every entry below
/// gets the same owner and only the inherited access. Symbolic links,
/// junctions and files with further hard links are removed, also a link in
/// place of the folder itself. Every object is opened without following links
/// and changed through its handle, so a link cannot redirect the changes.
///
/// Needs the privileges of an administrator or of LocalSystem.
pub fn secure_data_dir(dir: &Path) -> io::Result<SecuredDir> {
    enable_privileges(&[
        w!("SeTakeOwnershipPrivilege"),
        w!("SeRestorePrivilege"),
        w!("SeBackupPrivilege"),
    ])?;
    let mut secured = SecuredDir::default();
    let root = open_root(dir, &mut secured.removed)?;
    root.set_security(ROOT_SDDL)?;
    reset_children(dir, &mut secured.removed)?;
    Ok(secured)
}

fn open_root(dir: &Path, removed: &mut Vec<PathBuf>) -> io::Result<FsObject> {
    for _ in 0..3 {
        match fs::create_dir(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let object = FsObject::open(dir)?;
        if object.is_directory() && !object.is_reparse_point() {
            return Ok(object);
        }
        object.delete()?;
        removed.push(dir.to_owned());
    }
    Err(io::Error::other(format!(
        "{} is replaced again and again by a link or file",
        dir.display()
    )))
}

fn reset_children(dir: &Path, removed: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let object = FsObject::open(&path)?;
        if object.is_reparse_point() || (!object.is_directory() && object.links() > 1) {
            object.delete()?;
            removed.push(path);
        } else if object.is_directory() {
            object.set_security(CHILD_DIR_SDDL)?;
            // The open handle keeps the folder from being replaced while
            // its entries are processed.
            reset_children(&path, removed)?;
        } else {
            object.set_security(CHILD_FILE_SDDL)?;
        }
    }
    Ok(())
}

fn enable_privileges(names: &[PCWSTR]) -> io::Result<()> {
    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess returns a pseudo handle; token receives a
    // new handle that `owned` closes.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    }
    .map_err(io_error)?;
    let token = owned(token);
    for &name in names {
        let mut luid = LUID::default();
        // SAFETY: name is a static NUL-terminated string, luid is writable.
        unsafe { LookupPrivilegeValueW(PCWSTR::null(), name, &mut luid) }.map_err(io_error)?;
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        // SAFETY: token is a valid token handle with TOKEN_ADJUST_PRIVILEGES,
        // privileges lives for the call, no previous state is requested.
        unsafe {
            AdjustTokenPrivileges(
                HANDLE(token.as_raw_handle()),
                false,
                Some(&privileges),
                0,
                None,
                None,
            )
        }
        .map_err(io_error)?;
        // AdjustTokenPrivileges succeeds even if the token lacks the
        // privilege and reports that through the last error.
        // SAFETY: GetLastError has no preconditions.
        if unsafe { GetLastError() } == ERROR_NOT_ALL_ASSIGNED {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "the process does not hold the privilege {}",
                    // SAFETY: name is a valid static string.
                    String::from_utf16_lossy(unsafe { name.as_wide() })
                ),
            ));
        }
    }
    Ok(())
}

/// A file or folder opened without following links.
struct FsObject {
    handle: OwnedHandle,
    info: BY_HANDLE_FILE_INFORMATION,
}

impl FsObject {
    fn open(path: &Path) -> io::Result<Self> {
        let name = wide(path);
        let access =
            READ_CONTROL.0 | WRITE_DAC.0 | WRITE_OWNER.0 | DELETE.0 | FILE_READ_ATTRIBUTES.0;
        // SAFETY: name is a NUL-terminated path that outlives the call. The
        // flags open the object itself, never the target of a link, and
        // without FILE_SHARE_DELETE nobody can rename or delete it while
        // the handle is open.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .map_err(io_error)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
        let handle = owned(handle);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: handle is valid, info is writable.
        unsafe { GetFileInformationByHandle(HANDLE(handle.as_raw_handle()), &mut info) }
            .map_err(io_error)?;
        Ok(Self { handle, info })
    }

    fn raw(&self) -> HANDLE {
        HANDLE(self.handle.as_raw_handle())
    }

    fn is_directory(&self) -> bool {
        self.info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    fn is_reparse_point(&self) -> bool {
        self.info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }

    fn links(&self) -> u32 {
        self.info.nNumberOfLinks
    }

    /// Deletes the object itself (for a link: the link, not its target) when
    /// the handle closes.
    fn delete(self) -> io::Result<()> {
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: the handle was opened with DELETE access, disposition
        // lives for the call and the size matches its type.
        unsafe {
            SetFileInformationByHandle(
                self.raw(),
                FileDispositionInfo,
                (&raw const disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        }
        .map_err(io_error)
    }

    /// Sets owner and access list of exactly this object, without
    /// propagation to entries below.
    fn set_security(&self, sddl: &str) -> io::Result<()> {
        let descriptor = SecurityDescriptor::from_sddl(sddl)?;
        // SAFETY: the handle was opened with WRITE_OWNER and WRITE_DAC, the
        // descriptor is valid for the duration of the call.
        unsafe {
            SetKernelObjectSecurity(
                self.raw(),
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                descriptor.0,
            )
        }
        .map_err(io_error)
    }
}

/// Owner and access list of a file or folder in SDDL, for tests.
#[cfg(test)]
pub(crate) fn sddl_of(path: &Path) -> io::Result<String> {
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
        SE_FILE_OBJECT,
    };
    use windows::Win32::Security::PSECURITY_DESCRIPTOR;
    use windows::core::PWSTR;

    let object = FsObject::open(path)?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    // SAFETY: the handle has READ_CONTROL; descriptor receives a LocalAlloc'd
    // buffer that SecurityDescriptor frees.
    let status = unsafe {
        GetSecurityInfo(
            object.raw(),
            SE_FILE_OBJECT,
            info,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };
    if status.is_err() {
        return Err(io::Error::from_raw_os_error(status.0.cast_signed()));
    }
    let descriptor = SecurityDescriptor(descriptor);
    let mut text = PWSTR::null();
    // SAFETY: descriptor is valid, text receives a LocalAlloc'd string that
    // LocalString frees.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.0,
            SDDL_REVISION_1,
            info,
            &mut text,
            None,
        )
    }
    .map_err(io_error)?;
    Ok(super::util::LocalString(text).to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that need administrator rights run on the CI runner, which runs
    /// as LocalSystem. Elsewhere they say so and pass.
    fn elevated(test: &str) -> bool {
        let elevated = is_elevated_admin().unwrap();
        if !elevated {
            eprintln!("{test}: skipped, needs administrator rights");
        }
        elevated
    }

    #[test]
    fn admin_check_answers() {
        // Either answer is valid; the call itself must work without rights.
        is_elevated_admin().unwrap();
    }

    #[test]
    fn temp_folder_is_not_protected() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_protected_location(dir.path()).unwrap());
    }

    #[test]
    fn program_files_is_protected() {
        let program_files = known_folder(&FOLDERID_ProgramFiles).unwrap();
        assert!(is_protected_location(&program_files).unwrap());
    }

    #[test]
    fn data_dir_is_created_and_secured() {
        if !elevated("data_dir_is_created_and_secured") {
            return;
        }
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("netmorph");
        let secured = secure_data_dir(&dir).unwrap();
        assert!(secured.removed.is_empty());
        assert_eq!(sddl_of(&dir).unwrap(), ROOT_SDDL);
    }

    #[test]
    fn existing_entries_are_reset_and_links_removed() {
        if !elevated("existing_entries_are_reset_and_links_removed") {
            return;
        }
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("netmorph");
        let outside = parent.path().join("outside");
        fs::create_dir_all(dir.join("backup")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("target.txt"), "keep").unwrap();
        fs::write(dir.join("profiles.json"), "{}").unwrap();
        fs::write(dir.join("backup").join("old.json"), "{}").unwrap();
        std::os::windows::fs::symlink_dir(&outside, dir.join("dir-link")).unwrap();
        std::os::windows::fs::symlink_file(outside.join("target.txt"), dir.join("file-link"))
            .unwrap();
        fs::hard_link(outside.join("target.txt"), dir.join("hard-link")).unwrap();

        let mut secured = secure_data_dir(&dir).unwrap();
        secured.removed.sort();
        assert_eq!(
            secured.removed,
            vec![
                dir.join("dir-link"),
                dir.join("file-link"),
                dir.join("hard-link")
            ]
        );
        assert!(!dir.join("dir-link").exists());
        assert_eq!(
            fs::read_to_string(outside.join("target.txt")).unwrap(),
            "keep"
        );
        assert_eq!(sddl_of(&dir).unwrap(), ROOT_SDDL);
        assert_eq!(sddl_of(&dir.join("backup")).unwrap(), CHILD_DIR_SDDL);
        assert_eq!(
            sddl_of(&dir.join("profiles.json")).unwrap(),
            CHILD_FILE_SDDL
        );
        assert_eq!(
            sddl_of(&dir.join("backup").join("old.json")).unwrap(),
            CHILD_FILE_SDDL
        );
    }

    #[test]
    fn link_in_place_of_the_folder_is_replaced() {
        if !elevated("link_in_place_of_the_folder_is_replaced") {
            return;
        }
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("netmorph");
        let outside = parent.path().join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::windows::fs::symlink_dir(&outside, &dir).unwrap();

        let secured = secure_data_dir(&dir).unwrap();
        assert_eq!(secured.removed, vec![dir.clone()]);
        assert!(outside.is_dir());
        assert!(!fs::symlink_metadata(&dir).unwrap().is_symlink());
        assert_eq!(sddl_of(&dir).unwrap(), ROOT_SDDL);
    }
}
