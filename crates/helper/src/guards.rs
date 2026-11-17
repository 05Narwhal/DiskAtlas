// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! The service's guards (decision X5). The decisions are pure functions over
//! plain data and unit-tested; the Windows queries that feed them are thin
//! wrappers at the bottom of the file.

#![cfg_attr(not(windows), allow(dead_code))]

/// File name of the helper next to the app.
pub const HELPER_EXE: &str = "disk-atlas-helper.exe";
/// File name of the app the helper serves.
pub const APP_EXE: &str = "disk-atlas.exe";

/// SIDs that may own and may write the protected folders: Administrators,
/// SYSTEM and TrustedInstaller.
pub const TRUSTED_SIDS: [&str; 3] = [
    "S-1-5-32-544",
    "S-1-5-18",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];

const FILE_WRITE_DATA: u32 = 0x2; // also FILE_ADD_FILE
const FILE_APPEND_DATA: u32 = 0x4; // also FILE_ADD_SUBDIRECTORY
const FILE_DELETE_CHILD: u32 = 0x40;
const DELETE: u32 = 0x1_0000;
const WRITE_DAC: u32 = 0x4_0000;
const WRITE_OWNER: u32 = 0x8_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const INHERIT_ONLY_ACE: u8 = 0x08;

/// What an ACE does, as far as this check cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AceKind {
    /// An access-allowed ACE.
    Allow,
    /// An access-denied ACE (skipped).
    Deny,
    /// Any other type: cannot be judged, so it fails the check.
    Unsupported,
}

/// One entry of a DACL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ace {
    /// Allow, deny or other.
    pub kind: AceKind,
    /// The ACE flags byte.
    pub flags: u8,
    /// The access mask.
    pub mask: u32,
    /// The trustee, as a SID string.
    pub sid: String,
}

/// What a protected path is, which decides the rights that must not reach
/// untrusted SIDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// The folder holding the helper and the app.
    ExeFolder,
    /// One of the two executables.
    ExeFile,
    /// A folder above the exe folder, up to the root.
    Ancestor,
}

impl Subject {
    fn forbidden(self) -> u32 {
        match self {
            Self::ExeFolder => {
                FILE_WRITE_DATA
                    | FILE_APPEND_DATA
                    | FILE_DELETE_CHILD
                    | DELETE
                    | WRITE_DAC
                    | WRITE_OWNER
                    | GENERIC_WRITE
                    | GENERIC_ALL
                    | MAXIMUM_ALLOWED
            }
            Self::ExeFile => {
                FILE_WRITE_DATA
                    | FILE_APPEND_DATA
                    | DELETE
                    | WRITE_DAC
                    | WRITE_OWNER
                    | GENERIC_WRITE
                    | GENERIC_ALL
            }
            Self::Ancestor => DELETE | FILE_DELETE_CHILD | WRITE_DAC | WRITE_OWNER | GENERIC_ALL,
        }
    }
}

fn is_trusted(sid: &str) -> bool {
    TRUSTED_SIDS.iter().any(|t| t.eq_ignore_ascii_case(sid))
}

/// Why a path failed: the SID at fault and what was wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclFailure {
    /// The SID string at fault (empty for a missing DACL).
    pub sid: String,
    /// What was wrong.
    pub reason: &'static str,
}

/// The pure rule. `owner` and `dacl` are what the file system reports; a
/// missing owner or a null DACL (everyone has full access) fails.
pub fn check_acl(
    subject: Subject,
    owner: Option<&str>,
    dacl: Option<&[Ace]>,
) -> Result<(), AclFailure> {
    match owner {
        Some(o) if is_trusted(o) => {}
        Some(o) => {
            return Err(AclFailure {
                sid: o.to_owned(),
                reason: "owner is not an administrator account",
            });
        }
        None => {
            return Err(AclFailure {
                sid: String::new(),
                reason: "no owner",
            });
        }
    }
    let Some(dacl) = dacl else {
        return Err(AclFailure {
            sid: String::new(),
            reason: "no DACL (everyone has full access)",
        });
    };
    let forbidden = subject.forbidden();
    for ace in dacl {
        if ace.flags & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        match ace.kind {
            AceKind::Deny => continue,
            AceKind::Unsupported => {
                return Err(AclFailure {
                    sid: ace.sid.clone(),
                    reason: "an ACE of a type this check cannot judge",
                });
            }
            AceKind::Allow => {}
        }
        if !is_trusted(&ace.sid) && ace.mask & forbidden != 0 {
            return Err(AclFailure {
                sid: ace.sid.clone(),
                reason: "a non-administrator can write here",
            });
        }
    }
    Ok(())
}

/// True when two Win32 image paths name the same file: a `\\?\` prefix is
/// ignored and case is not significant (ASCII and Unicode).
pub fn same_image(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> String {
        s.strip_prefix(r"\\?\").unwrap_or(s).to_lowercase()
    }
    !a.is_empty() && norm(a) == norm(b)
}

/// The per-launch pipe name: `\\.\pipe\disk-atlas-` and 32 lowercase hex
/// digits, nothing else.
pub fn valid_pipe_name(name: &str) -> bool {
    match name.strip_prefix(r"\\.\pipe\disk-atlas-") {
        Some(hex) => {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
        None => false,
    }
}

/// A cheap shape check for a SID string before it goes to the OS: `S-1-`,
/// then digits, letters and dashes, at most 184 bytes.
pub fn plausible_sid(s: &str) -> bool {
    s.starts_with("S-1-")
        && s.len() <= 184
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(windows)]
pub use win::*;

/// The Windows queries.
#[cfg(windows)]
mod win {
    #![allow(unsafe_code)]

    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::path::{Path, PathBuf};
    use std::{fmt, io, ptr};

    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSidToSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, OWNER_SECURITY_INFORMATION, PSID,
    };
    use windows_sys::Win32::System::Pipes::{
        GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    const ACE_ALLOWED: u32 = 0;
    const ACE_DENIED: u32 = 1;
    const ACE_ALLOWED_CALLBACK: u32 = 9;
    const ACE_DENIED_CALLBACK: u32 = 10;

    use super::{APP_EXE, Ace, AceKind, HELPER_EXE, Subject, check_acl, same_image};

    /// A protected path failed the folder guard.
    #[derive(Debug)]
    pub struct GuardFailure {
        /// The path that failed.
        pub path: PathBuf,
        /// The SID at fault, when there is one.
        pub sid: String,
        /// What was wrong.
        pub reason: String,
    }

    impl fmt::Display for GuardFailure {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}: {}", self.path.display(), self.reason)?;
            if !self.sid.is_empty() {
                write!(f, " ({})", self.sid)?;
            }
            Ok(())
        }
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Reads a NUL-terminated UTF-16 string the OS returned, at most 4096 units.
    fn string_from_wide(p: *const u16) -> Option<String> {
        if p.is_null() {
            return None;
        }
        let mut len = 0usize;
        // SAFETY: `p` is a NUL-terminated string from the OS; the loop stops
        // at the terminator or after 4096 units, so reads stay inside it.
        while len < 4096 && unsafe { *p.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: the first `len` units were just read and are valid.
        let slice = unsafe { std::slice::from_raw_parts(p, len) };
        String::from_utf16(slice).ok()
    }

    /// A SID as its string form.
    fn sid_to_string(sid: PSID) -> Option<String> {
        if sid.is_null() {
            return None;
        }
        let mut out: *mut u16 = ptr::null_mut();
        // SAFETY: `sid` is a valid SID pointer owned by the caller's security
        // descriptor; `out` receives a LocalAlloc'd string freed below.
        if unsafe { ConvertSidToStringSidW(sid, &mut out) } == 0 {
            return None;
        }
        let s = string_from_wide(out);
        // SAFETY: `out` came from ConvertSidToStringSidW and is freed once.
        unsafe { LocalFree(out as HLOCAL) };
        s
    }

    /// Parses a SID string with the OS and writes it back in canonical form,
    /// so only a real SID reaches an SDDL string or a command line.
    pub fn canonical_sid(s: &str) -> Option<String> {
        if !super::plausible_sid(s) {
            return None;
        }
        let w = wide(std::ffi::OsStr::new(s));
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: `w` is NUL-terminated; `sid` receives a LocalAlloc'd SID.
        if unsafe { ConvertStringSidToSidW(w.as_ptr(), &mut sid) } == 0 {
            return None;
        }
        let out = sid_to_string(sid);
        // SAFETY: `sid` came from ConvertStringSidToSidW and is freed once.
        unsafe { LocalFree(sid as HLOCAL) };
        out
    }

    /// Owner and DACL of a path.
    fn read_security(path: &Path) -> io::Result<(Option<String>, Option<Vec<Ace>>)> {
        let w = wide(path.as_os_str());
        let mut owner: PSID = ptr::null_mut();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: *mut c_void = ptr::null_mut();
        // SAFETY: `w` is NUL-terminated; the out pointers are valid locals;
        // `sd` owns the memory `owner` and `dacl` point into and is freed
        // after the last use below.
        let rc = unsafe {
            GetNamedSecurityInfoW(
                w.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut sd,
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let owner_s = sid_to_string(owner);
        let aces = read_dacl(dacl);
        // SAFETY: `sd` came from GetNamedSecurityInfoW and is freed once,
        // after `owner` and `dacl` were last used.
        unsafe { LocalFree(sd as HLOCAL) };
        Ok((owner_s, aces))
    }

    fn read_dacl(dacl: *mut ACL) -> Option<Vec<Ace>> {
        if dacl.is_null() {
            return None;
        }
        let mut info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        // SAFETY: `dacl` is a valid ACL and `info` is the matching structure.
        let ok = unsafe {
            GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        let unsupported = |flags: u8| Ace {
            kind: AceKind::Unsupported,
            flags,
            mask: 0,
            sid: String::new(),
        };
        if ok == 0 {
            return Some(vec![unsupported(0)]);
        }
        let mut out = Vec::new();
        // An ACL holds at most 65535 ACEs; the count bounds the loop.
        for i in 0..info.AceCount {
            let mut raw: *mut c_void = ptr::null_mut();
            // SAFETY: `i` is below the ACE count of `dacl`.
            if unsafe { GetAce(dacl, i, &mut raw) } == 0 || raw.is_null() {
                out.push(unsupported(0));
                continue;
            }
            // SAFETY: GetAce returned a pointer to an ACE inside `dacl`; every
            // ACE starts with an ACE_HEADER.
            let header = unsafe { *(raw as *const ACE_HEADER) };
            let kind = match u32::from(header.AceType) {
                t if t == ACE_ALLOWED || t == ACE_ALLOWED_CALLBACK => AceKind::Allow,
                t if t == ACE_DENIED || t == ACE_DENIED_CALLBACK => AceKind::Deny,
                _ => AceKind::Unsupported,
            };
            if kind == AceKind::Unsupported
                || usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>()
            {
                out.push(unsupported(header.AceFlags));
                continue;
            }
            // SAFETY: allowed, denied and their callback forms share the
            // layout header, mask, SID, and the size was checked above.
            let ace = unsafe { &*(raw as *const ACCESS_ALLOWED_ACE) };
            let sid = sid_to_string(ptr::addr_of!(ace.SidStart) as PSID);
            out.push(match sid {
                Some(sid) => Ace {
                    kind,
                    flags: header.AceFlags,
                    mask: ace.Mask,
                    sid,
                },
                None => unsupported(header.AceFlags),
            });
        }
        Some(out)
    }

    fn check_path(path: &Path, subject: Subject) -> Result<(), GuardFailure> {
        let fail = |sid: String, reason: String| GuardFailure {
            path: path.to_owned(),
            sid,
            reason,
        };
        let (owner, dacl) = read_security(path)
            .map_err(|e| fail(String::new(), format!("cannot read security: {e}")))?;
        check_acl(subject, owner.as_deref(), dacl.as_deref())
            .map_err(|f| fail(f.sid, f.reason.to_owned()))
    }

    /// The app's executable next to `helper_exe`.
    pub fn app_exe_next_to(helper_exe: &Path) -> Option<PathBuf> {
        Some(helper_exe.parent()?.join(APP_EXE))
    }

    /// Resolves a path to its final form, without the `\\?\` prefix.
    pub fn canonical_string(path: &Path) -> Option<String> {
        let p = std::fs::canonicalize(path).ok()?;
        let s = p.to_str()?;
        Some(s.strip_prefix(r"\\?\").unwrap_or(s).to_owned())
    }

    /// The folder guard: the helper's folder, both executables in it and every
    /// folder above it must be owned and writable only by trusted accounts.
    pub fn folder_is_admin_only(helper_exe: &Path) -> Result<(), GuardFailure> {
        let helper = std::fs::canonicalize(helper_exe).map_err(|e| GuardFailure {
            path: helper_exe.to_owned(),
            sid: String::new(),
            reason: format!("cannot resolve the helper path: {e}"),
        })?;
        let folder = helper.parent().ok_or_else(|| GuardFailure {
            path: helper.clone(),
            sid: String::new(),
            reason: "the helper has no folder".into(),
        })?;
        check_path(folder, Subject::ExeFolder)?;
        for name in [HELPER_EXE, APP_EXE] {
            let file = folder.join(name);
            let real = std::fs::canonicalize(&file).map_err(|e| GuardFailure {
                path: file.clone(),
                sid: String::new(),
                reason: format!("cannot resolve: {e}"),
            })?;
            if real.parent() != Some(folder) {
                return Err(GuardFailure {
                    path: file,
                    sid: String::new(),
                    reason: "the executable is a link to another folder".into(),
                });
            }
            check_path(&real, Subject::ExeFile)?;
        }
        // The chain is as long as the path is deep.
        for ancestor in folder.ancestors().skip(1) {
            check_path(ancestor, Subject::Ancestor)?;
        }
        Ok(())
    }

    /// Closes a handle exactly once when dropped.
    fn own(handle: RawHandle) -> Option<OwnedHandle> {
        if handle.is_null() {
            None
        } else {
            // SAFETY: the handle was just returned by OpenProcess, is valid
            // and has no other owner.
            Some(unsafe { OwnedHandle::from_raw_handle(handle) })
        }
    }

    /// The image path of a process, as Win32 text.
    pub fn image_path_of_pid(pid: u32) -> io::Result<String> {
        // SAFETY: plain call; the result is checked for null below.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        let process = own(raw).ok_or_else(io::Error::last_os_error)?;
        let mut buf = vec![0u16; 32_768];
        let mut size = buf.len() as u32;
        // SAFETY: `process` is a live handle; `buf` holds `size` units.
        let ok = unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut size)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let n = usize::try_from(size).unwrap_or(0).min(buf.len());
        String::from_utf16(buf.get(..n).unwrap_or(&[]))
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "image path is not UTF-16"))
    }

    /// The image path of the process on the client end of a server pipe handle.
    pub fn client_image_path(pipe: RawHandle) -> io::Result<String> {
        let mut pid = 0u32;
        // SAFETY: `pipe` is a live pipe handle owned by the caller.
        if unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        image_path_of_pid(pid)
    }

    /// The process id on the server end of a client pipe handle.
    pub fn server_pid(pipe: RawHandle) -> io::Result<u32> {
        let mut pid = 0u32;
        // SAFETY: `pipe` is a live pipe handle owned by the caller.
        if unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }

    /// The image path of the process on the server end of a client pipe handle.
    pub fn server_image_path(pipe: RawHandle) -> io::Result<String> {
        image_path_of_pid(server_pid(pipe)?)
    }

    /// True when `image` (a process image path) is the same file as `expected`,
    /// both resolved through the file system first (short names, links).
    pub fn image_is(image: &str, expected: &Path) -> bool {
        let (Some(want), Some(got)) = (
            canonical_string(expected),
            canonical_string(Path::new(image)),
        ) else {
            return false;
        };
        same_image(&got, &want)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn real_acls_read_and_judge_sensibly() {
            // Read-only queries of the machine this runs on.
            assert!(check_path(Path::new(r"C:\Windows"), Subject::ExeFolder).is_ok());
            assert!(check_path(Path::new(r"C:\"), Subject::Ancestor).is_ok());
            let temp = std::env::temp_dir();
            assert!(check_path(&temp, Subject::ExeFolder).is_err());
            assert_eq!(canonical_sid("S-1-5-18").as_deref(), Some("S-1-5-18"));
            assert!(canonical_sid("S-1-5-").is_none());
            let me = std::env::current_exe().unwrap();
            assert!(image_is(me.to_str().unwrap(), &me));
        }

        /// What `--install` checks first: a helper in a user-writable folder (a build folder,
        /// a download in Temp) is refused before the Service Control Manager is asked anything.
        #[test]
        fn install_folder_rule_refuses_user_writable_folders() {
            let dir = std::env::temp_dir().join(format!("da-guard-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let helper = dir.join("disk-atlas-helper.exe");
            std::fs::write(&helper, b"").unwrap();
            let refused = folder_is_admin_only(&helper);
            std::fs::remove_dir_all(&dir).ok();
            assert!(refused.is_err());
            // This test binary sits in the user's own build folder.
            assert!(folder_is_admin_only(&std::env::current_exe().unwrap()).is_err());
            // A path that does not resolve fails closed.
            assert!(folder_is_admin_only(Path::new(r"C:\no\such\disk-atlas-helper.exe")).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMINS: &str = "S-1-5-32-544";
    const SYSTEM: &str = "S-1-5-18";
    const USERS: &str = "S-1-5-32-545";
    const AUTH_USERS: &str = "S-1-5-11";
    const READ_EXEC: u32 = 0x1200A9;
    const FULL: u32 = 0x1F01FF;
    const MODIFY: u32 = 0x1301BF;

    fn allow(sid: &str, mask: u32, flags: u8) -> Ace {
        Ace {
            kind: AceKind::Allow,
            flags,
            mask,
            sid: sid.into(),
        }
    }

    fn program_files_like() -> Vec<Ace> {
        vec![
            allow(SYSTEM, FULL, 0),
            allow(ADMINS, FULL, 0),
            allow(USERS, READ_EXEC, 0),
            allow(TRUSTED_SIDS[2], FULL, 0),
            // Inherit-only: applies to children, not to this folder.
            allow(AUTH_USERS, MODIFY, 0x08 | 0x03),
        ]
    }

    #[test]
    fn program_files_like_acl_passes_for_every_subject() {
        for s in [Subject::ExeFolder, Subject::ExeFile, Subject::Ancestor] {
            assert_eq!(
                check_acl(s, Some(SYSTEM), Some(&program_files_like())),
                Ok(())
            );
        }
    }

    #[test]
    fn untrusted_write_rights_fail() {
        let mut acl = program_files_like();
        acl.push(allow(USERS, 0x2, 0)); // ADD_FILE on the folder
        let err = check_acl(Subject::ExeFolder, Some(ADMINS), Some(&acl)).unwrap_err();
        assert_eq!(err.sid, USERS);
        // The same ACE is fine on an ancestor (new folders in C:\ are allowed).
        assert_eq!(
            check_acl(Subject::Ancestor, Some(ADMINS), Some(&acl)),
            Ok(())
        );
        // But renaming the chain is not.
        acl.push(allow(AUTH_USERS, WRITE_DAC, 0));
        assert!(check_acl(Subject::Ancestor, Some(ADMINS), Some(&acl)).is_err());
        // Modify (not inherit-only) on a file fails.
        assert!(
            check_acl(
                Subject::ExeFile,
                Some(ADMINS),
                Some(&[allow(AUTH_USERS, MODIFY, 0)])
            )
            .is_err()
        );
        // Generic rights and MAXIMUM_ALLOWED are caught where listed.
        assert!(
            check_acl(
                Subject::ExeFolder,
                Some(ADMINS),
                Some(&[allow("S-1-1-0", 0x0200_0000, 0)])
            )
            .is_err()
        );
        assert!(
            check_acl(
                Subject::ExeFile,
                Some(ADMINS),
                Some(&[allow("S-1-1-0", 0x4000_0000, 0)])
            )
            .is_err()
        );
    }

    #[test]
    fn owner_dacl_and_ace_type_rules() {
        let acl = program_files_like();
        assert!(check_acl(Subject::ExeFolder, Some(USERS), Some(&acl)).is_err());
        assert!(check_acl(Subject::ExeFolder, None, Some(&acl)).is_err());
        assert!(check_acl(Subject::ExeFolder, Some(ADMINS), None).is_err());
        let deny = Ace {
            kind: AceKind::Deny,
            ..allow(USERS, FULL, 0)
        };
        assert_eq!(
            check_acl(Subject::ExeFolder, Some(ADMINS), Some(&[deny])),
            Ok(())
        );
        let odd = Ace {
            kind: AceKind::Unsupported,
            ..allow(USERS, 0, 0)
        };
        assert!(check_acl(Subject::ExeFolder, Some(ADMINS), Some(&[odd])).is_err());
    }

    #[test]
    fn image_paths_compare_by_case_and_prefix() {
        assert!(same_image(
            r"C:\Program Files\Disk Atlas\disk-atlas.exe",
            r"\\?\c:\program files\DISK ATLAS\Disk-Atlas.exe"
        ));
        assert!(same_image("C:\\\u{c4}\\a.exe", "c:\\\u{e4}\\A.EXE"));
        assert!(!same_image(r"C:\a\disk-atlas.exe", r"C:\b\disk-atlas.exe"));
        assert!(!same_image("", ""));
    }

    #[test]
    fn pipe_names_and_sids_are_shape_checked() {
        let good = format!(r"\\.\pipe\disk-atlas-{}", "0123456789abcdef".repeat(2));
        assert!(valid_pipe_name(&good));
        assert!(!valid_pipe_name(&good.to_uppercase()));
        assert!(!valid_pipe_name(&format!("{good}0")));
        assert!(!valid_pipe_name(r"\\.\pipe\disk-atlas-xyz"));
        assert!(!valid_pipe_name(
            r"\\.\pipe\other-0123456789abcdef0123456789abcdef"
        ));
        assert!(plausible_sid("S-1-5-21-1-2-3-1001"));
        assert!(!plausible_sid("S-1-5-21)(A;;GA;;;WD"));
        assert!(!plausible_sid("D:(A;;GA;;;WD)"));
    }
}
