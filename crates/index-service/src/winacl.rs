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

//! The Win32 half of [`crate::access`]: reading folder security descriptors
//! and checking them against the pipe client's token. Every `unsafe` block is
//! one call on a handle or buffer this file owns.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LUID,
};
use windows_sys::Win32::Security::{
    AccessCheck, AdjustTokenPrivileges, DACL_SECURITY_INFORMATION, GENERIC_MAPPING,
    GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity, LABEL_SECURITY_INFORMATION,
    LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION, RevertToSelf, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ExtendedFileIdType, FILE_ALL_ACCESS, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_ID_128, FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdType, OPEN_EXISTING, OpenFileById, READ_CONTROL,
    SYNCHRONIZE,
};
use windows_sys::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
};

use crate::access::Access;

/// What is read of a folder. `AccessCheck` needs the owner and the group; the
/// label carries the mandatory integrity policy.
const WANTED: u32 = OWNER_SECURITY_INFORMATION
    | GROUP_SECURITY_INFORMATION
    | DACL_SECURITY_INFORMATION
    | LABEL_SECURITY_INFORMATION;
/// Largest descriptor accepted: two ACLs of 64 KiB and the SIDs fit well inside.
const MAX_DESCRIPTOR: u32 = 256 * 1024;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Takes ownership of a handle a Win32 call returned, or the call's error.
fn owned(h: HANDLE) -> io::Result<OwnedHandle> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `h` is a fresh, valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Turns on a privilege the process token holds. The service needs
/// `SeBackupPrivilege` to read the descriptor of a folder that does not grant
/// SYSTEM anything.
pub fn enable_privilege(name: &str) -> io::Result<()> {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo handle of this process is always valid; `token`
    // receives a new handle.
    let ok = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let name = wide(name);
    let mut privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        ..Default::default()
    };
    let mut luid = LUID::default();
    // SAFETY: `name` is NUL-terminated and `luid` is writable.
    if unsafe { LookupPrivilegeValueW(null(), name.as_ptr(), &mut luid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    privileges.Privileges[0].Luid = luid;
    privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    // SAFETY: `token` is open for adjusting; `privileges` holds one entry and
    // no previous state is asked for.
    let ok = unsafe {
        AdjustTokenPrivileges(
            token.as_raw_handle(),
            0,
            &privileges,
            0,
            null_mut(),
            null_mut(),
        )
    };
    // SAFETY: no arguments; reads this thread's last error.
    let last = unsafe { GetLastError() };
    if ok == 0 || last == ERROR_NOT_ALL_ASSIGNED {
        return Err(io::Error::from_raw_os_error(last.cast_signed()));
    }
    Ok(())
}

/// Reads folder security descriptors of one volume by file reference number.
pub struct Descriptors {
    /// The volume's root folder, opened for nothing: the hint `OpenFileById` needs.
    root: OwnedHandle,
}

impl Descriptors {
    /// For the volume `drive`.
    pub fn open(drive: char) -> io::Result<Self> {
        let path = wide(&format!(r"{drive}:\"));
        // SAFETY: `path` is NUL-terminated; null attributes and template are allowed.
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                null_mut(),
            )
        };
        Ok(Self { root: owned(h)? })
    }

    fn open_by_id(&self, frn: u128) -> Option<OwnedHandle> {
        let id = match u64::try_from(frn) {
            Ok(short) => FILE_ID_DESCRIPTOR {
                dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
                Type: FileIdType,
                Anonymous: FILE_ID_DESCRIPTOR_0 {
                    FileId: short.cast_signed(),
                },
            },
            Err(_) => FILE_ID_DESCRIPTOR {
                dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
                Type: ExtendedFileIdType,
                Anonymous: FILE_ID_DESCRIPTOR_0 {
                    ExtendedFileId: FILE_ID_128 {
                        Identifier: frn.to_le_bytes(),
                    },
                },
            },
        };
        // SAFETY: `root` is open on the volume and `id` is a filled descriptor
        // that outlives the call.
        let h = unsafe {
            OpenFileById(
                self.root.as_raw_handle(),
                &id,
                READ_CONTROL,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            )
        };
        owned(h).ok()
    }

    /// The folder's self-relative descriptor, `None` when it cannot be read.
    pub fn read(&self, frn: u128) -> Option<Vec<u8>> {
        let folder = self.open_by_id(frn)?;
        let mut buf = vec![0u8; 1024];
        // Twice: the second try has the size the first one asked for.
        for _ in 0..2 {
            let len = u32::try_from(buf.len()).ok()?;
            let mut needed = 0u32;
            // SAFETY: `folder` has READ_CONTROL; `buf` is writable for `len`
            // bytes and `needed` is a local.
            let ok = unsafe {
                GetKernelObjectSecurity(
                    folder.as_raw_handle(),
                    WANTED,
                    buf.as_mut_ptr().cast(),
                    len,
                    &mut needed,
                )
            };
            if ok != 0 {
                buf.truncate(usize::try_from(needed).ok()?);
                return Some(buf);
            }
            if needed <= len || needed > MAX_DESCRIPTOR {
                return None;
            }
            buf.resize(usize::try_from(needed).ok()?, 0);
        }
        None
    }
}

/// The identity of the client on the other end of a pipe.
pub struct ClientToken(OwnedHandle);

impl ClientToken {
    /// The token of the connected client of the server end `pipe`. The thread
    /// impersonates only for as long as it takes to open the token. Call after
    /// something was read from the pipe: Windows refuses it before.
    pub fn of_pipe(pipe: RawHandle) -> io::Result<Self> {
        // SAFETY: `pipe` is a live server pipe handle owned by the caller.
        if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut token: HANDLE = null_mut();
        // SAFETY: the pseudo handle of this thread is always valid. Opened as
        // the service (OpenAsSelf), which an identification-level
        // impersonation allows.
        let ok = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) };
        let failed = (ok == 0).then(io::Error::last_os_error);
        // SAFETY: ends the impersonation this function started.
        if unsafe { RevertToSelf() } == 0 {
            // A service thread must never go on as someone else.
            std::process::abort();
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(Self(owned(token)?)),
        }
    }
}

impl Access for ClientToken {
    fn may_list(&self, descriptor: &[u8]) -> bool {
        check(self.0.as_raw_handle(), descriptor)
    }
}

/// What listing a folder takes. `FindFirstFile`, and so every ordinary program,
/// also opens the folder with `SYNCHRONIZE`: a folder that grants only the list
/// right is refused to them, and is not shown here either.
const TO_LIST: u32 = FILE_LIST_DIRECTORY | SYNCHRONIZE;

/// `AccessCheck` for [`TO_LIST`] with an impersonation token.
fn check(token: HANDLE, descriptor: &[u8]) -> bool {
    if descriptor.is_empty() || descriptor.len() > MAX_DESCRIPTOR as usize {
        return false;
    }
    // The stored bytes have no alignment; a descriptor wants one.
    let mut aligned = vec![0u64; descriptor.len().div_ceil(8)];
    for (word, chunk) in aligned.iter_mut().zip(descriptor.chunks(8)) {
        let mut bytes = [0u8; 8];
        for (to, from) in bytes.iter_mut().zip(chunk) {
            *to = *from;
        }
        *word = u64::from_ne_bytes(bytes);
    }
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };
    // Room for the privileges the check may report; none are expected.
    let mut privileges = [0u64; 64];
    let mut privileges_len = size_of_val(&privileges) as u32;
    let mut granted = 0u32;
    let mut status = 0i32;
    // SAFETY: `aligned` holds the descriptor the kernel produced, `token` is an
    // open token with TOKEN_QUERY, and every out pointer is a local of the size
    // passed.
    let ok = unsafe {
        AccessCheck(
            aligned.as_mut_ptr().cast(),
            token,
            TO_LIST,
            &mapping,
            privileges.as_mut_ptr().cast(),
            &mut privileges_len,
            &mut granted,
            &mut status,
        )
    };
    ok != 0 && status != 0 && granted & TO_LIST == TO_LIST
}

#[cfg(test)]
pub mod tests {
    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        DuplicateToken, PSECURITY_DESCRIPTOR, SecurityIdentification, TOKEN_DUPLICATE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    use super::*;

    /// The self-relative descriptor an SDDL string names.
    pub fn descriptor(sddl: &str) -> Vec<u8> {
        let text = wide(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        let mut len = 0u32;
        // SAFETY: `text` is NUL-terminated; `sd` and `len` receive the result.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                &mut len,
            )
        };
        assert_ne!(ok, 0, "bad SDDL {sddl}");
        // SAFETY: the conversion allocated `len` bytes at `sd`.
        let bytes = unsafe { std::slice::from_raw_parts(sd.cast::<u8>(), len as usize) }.to_vec();
        // SAFETY: allocated by the conversion, freed once.
        unsafe { LocalFree(sd as HLOCAL) };
        bytes
    }

    /// This process's own token, as an impersonation token.
    fn own_token() -> ClientToken {
        let mut primary: HANDLE = null_mut();
        // SAFETY: the pseudo handle is valid; `primary` receives a new handle.
        let ok = unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY,
                &mut primary,
            )
        };
        assert_ne!(ok, 0);
        let primary = owned(primary).unwrap();
        let mut copy: HANDLE = null_mut();
        // SAFETY: `primary` has TOKEN_DUPLICATE; `copy` receives a new handle.
        let ok =
            unsafe { DuplicateToken(primary.as_raw_handle(), SecurityIdentification, &mut copy) };
        assert_ne!(ok, 0);
        ClientToken(owned(copy).unwrap())
    }

    #[test]
    fn the_access_check_follows_the_dacl() {
        let me = own_token();
        assert!(me.may_list(&descriptor("O:SYG:SYD:(A;;FA;;;WD)")));
        assert!(!me.may_list(&descriptor("O:SYG:SYD:(D;;FA;;;WD)(A;;FA;;;WD)")));
        assert!(!me.may_list(&descriptor("O:SYG:SYD:(A;;FA;;;SY)")));
        // The list right without SYNCHRONIZE, as on .NET's BreadcrumbStore.
        assert!(!me.may_list(&descriptor("O:SYG:SYD:(A;;0x200a9;;;WD)")));
        assert!(me.may_list(&descriptor("O:SYG:SYD:(A;;0x1200a9;;;WD)")));
        // Read attributes only is not the right to list.
        assert!(!me.may_list(&descriptor("O:SYG:SYD:(A;;0x80;;;WD)")));
        assert!(!me.may_list(&[]));
        assert!(!me.may_list(&[0xff; 40]));
    }

    #[test]
    fn a_folders_descriptor_is_read_by_its_reference_number() {
        let dir = std::env::temp_dir().join(format!("da-winacl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = wide(dir.to_str().unwrap());
        // SAFETY: `path` is NUL-terminated; null attributes and template are allowed.
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                null_mut(),
            )
        };
        let h = owned(h).unwrap();
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: `h` is open and `info` is a local of the right size.
        let ok = unsafe { GetFileInformationByHandle(h.as_raw_handle(), &mut info) };
        assert_ne!(ok, 0);
        let frn = (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow);
        let drive = dir.to_str().unwrap().chars().next().unwrap();

        let read = Descriptors::open(drive).unwrap().read(frn).unwrap();
        assert!(own_token().may_list(&read), "our own temp folder");
        assert!(
            Descriptors::open(drive)
                .unwrap()
                .read(0xdead_beef_dead)
                .is_none()
        );

        drop(h);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
