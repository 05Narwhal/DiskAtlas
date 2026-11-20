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

//! Every volume Windows knows about, with or without a drive letter.
//!
//! [`volumes`] walks the volume GUID paths (`\\?\Volume{GUID}\`), so an NTFS
//! volume with no drive letter is as reachable as `C:`. It needs no
//! administrator rights. [`volume_for_extent`] ties a partition-map entry to
//! the volume Windows mounted from it, and [`unlock_bitlocker`] hands a locked
//! volume to Explorer's own unlock prompt. Only Windows is implemented;
//! elsewhere the list is empty and unlocking is unsupported.

// The parsers are plain functions on bytes and compile everywhere; off
// Windows only the tests call them.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

use crate::error::Result;

/// Most volumes the enumeration visits.
const MAX_VOLUMES: usize = 512;
/// Most mount points kept for one volume.
const MAX_MOUNTS: usize = 64;
/// Longest mount point path kept, in UTF-16 units.
const MAX_MOUNT_LEN: usize = 32_768;
/// Largest path-names buffer requested, in UTF-16 units.
const MAX_NAMES_BUF: usize = 65_536;

/// BitLocker state of a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitLockerState {
    /// Not encrypted, or not known to be.
    None,
    /// Encrypted and readable (unlocked).
    Unlocked,
    /// Encrypted and locked: the filesystem cannot be read until unlocked.
    Locked,
}

/// A volume Windows reports.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct VolumeEntry {
    /// `\\?\Volume{GUID}\` with the trailing backslash; opens in `std::fs`.
    pub guid_path: PathBuf,
    /// Drive letters and folder mount points, such as `C:\`; empty when the
    /// volume has none.
    pub mounts: Vec<PathBuf>,
    /// The volume label; may be empty.
    pub label: String,
    /// `NTFS`, `FAT32`, `exFAT`, `ReFS` and so on; empty when unknown (a
    /// locked volume does not say).
    pub fs_name: String,
    /// `\\.\PhysicalDriveN` when the volume sits on exactly one disk.
    pub disk: Option<PathBuf>,
    /// Starting byte offset on `disk` and length, of that single extent.
    pub extent: Option<(u64, u64)>,
    /// BitLocker state. Only "locked" is detected so far: protection that is
    /// on but unlocked reads as [`BitLockerState::None`], because telling
    /// them apart needs the shell property store (COM).
    pub bitlocker: BitLockerState,
}

/// Every volume, in GUID enumeration order. Needs no administrator rights.
///
/// CD/DVD and network volumes are left out. Empty on other platforms.
pub fn volumes() -> Result<Vec<VolumeEntry>> {
    #[cfg(windows)]
    {
        sys::volumes()
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

/// The volume that sits exactly on `length` bytes at byte `offset` of `disk`.
///
/// `disk` is compared ASCII case-insensitively (`\\.\PhysicalDrive3`).
pub fn volume_for_extent<'a>(
    volumes: &'a [VolumeEntry],
    disk: &Path,
    offset: u64,
    length: u64,
) -> Option<&'a VolumeEntry> {
    let want = disk.as_os_str().to_str()?;
    volumes.iter().find(|v| {
        let same_disk = v
            .disk
            .as_deref()
            .and_then(|d| d.as_os_str().to_str())
            .is_some_and(|d| d.eq_ignore_ascii_case(want));
        same_disk && v.extent == Some((offset, length))
    })
}

/// Opens Explorer's "Unlock drive" prompt for a locked volume.
///
/// Needs a mount point (a drive letter or folder); a volume without one is
/// unsupported.
pub fn unlock_bitlocker(entry: &VolumeEntry) -> Result<()> {
    #[cfg(windows)]
    {
        sys::unlock_bitlocker(entry)
    }
    #[cfg(not(windows))]
    {
        let _ = entry;
        Err(crate::error::Error::unsupported(
            "BitLocker unlock on this platform",
        ))
    }
}

/// Splits a double-NUL-terminated UTF-16 multistring into at most
/// [`MAX_MOUNTS`] strings. Reading stops at the first empty string. An
/// entry with no terminating NUL (a truncated buffer) is dropped, and so is
/// one longer than [`MAX_MOUNT_LEN`].
fn parse_multistring(buf: &[u16]) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut rest = buf;
    while out.len() < MAX_MOUNTS {
        let Some(end) = rest.iter().position(|&c| c == 0) else {
            break;
        };
        if end == 0 {
            break;
        }
        let Some((item, tail)) = rest.split_at_checked(end) else {
            break;
        };
        if end <= MAX_MOUNT_LEN {
            out.push(item.to_vec());
        }
        // `tail` starts with the NUL at `end`; skip it.
        rest = tail.get(1..).unwrap_or_default();
    }
    out
}

/// Layout of `VOLUME_DISK_EXTENTS`: a `u32` count, padding to 8, then
/// `DISK_EXTENT { DiskNumber: u32, pad, StartingOffset: i64, ExtentLength: i64 }`
/// records of 24 bytes. A test checks these against `windows-sys`.
const EXTENTS_HEADER: usize = 8;
const EXTENT_SIZE: usize = 24;

/// The disk number, start and length of the only extent in a
/// `VOLUME_DISK_EXTENTS` buffer. `None` unless the count is exactly one, the
/// buffer holds it, and both values are non-negative.
fn parse_single_extent(buf: &[u8]) -> Option<(u32, u64, u64)> {
    let count = u32::from_le_bytes(buf.get(0..4)?.try_into().ok()?);
    if count != 1 {
        return None;
    }
    let rec = buf.get(EXTENTS_HEADER..EXTENTS_HEADER.checked_add(EXTENT_SIZE)?)?;
    let disk = u32::from_le_bytes(rec.get(0..4)?.try_into().ok()?);
    let start = i64::from_le_bytes(rec.get(8..16)?.try_into().ok()?);
    let len = i64::from_le_bytes(rec.get(16..24)?.try_into().ok()?);
    Some((disk, u64::try_from(start).ok()?, u64::try_from(len).ok()?))
}

#[cfg(windows)]
mod sys {
    use std::ffi::OsString;
    use std::fs::OpenOptions;
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_READ, FILE_SHARE_WRITE, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose,
        GetDriveTypeW, GetVolumeInformationW, GetVolumePathNamesForVolumeNameW,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use super::{
        BitLockerState, EXTENT_SIZE, EXTENTS_HEADER, MAX_NAMES_BUF, MAX_VOLUMES, VolumeEntry,
        parse_multistring, parse_single_extent,
    };
    use crate::error::{Error, IoContext, Result};
    use crate::io::device::windows::{ioctl, physical_drive_path};

    /// `GetDriveTypeW` results for network and CD/DVD drives (those constants
    /// sit behind the `Win32_System_WindowsProgramming` feature, not worth enabling).
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    /// `FVE_E_LOCKED_VOLUME` as the raw code `GetLastError` can carry.
    const FVE_E_LOCKED_VOLUME: i32 = -2_144_272_384; // 0x80310000
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_MORE_DATA: i32 = 234;
    /// Room for a volume GUID path, which is 49 units plus the NUL.
    const GUID_BUF: usize = 50;
    const GUID_LEN: u32 = 50;
    /// `MAX_PATH` plus the NUL, for label and filesystem name.
    const NAME_BUF: usize = 261;
    const NAME_LEN: u32 = 261;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn trim_nul(buf: &[u16]) -> &[u16] {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        buf.get(..end).unwrap_or_default()
    }

    #[allow(unsafe_code)]
    pub(super) fn volumes() -> Result<Vec<VolumeEntry>> {
        let prefix: Vec<u16> = r"\\?\Volume{".encode_utf16().collect();
        let mut names: Vec<Vec<u16>> = Vec::new();
        let mut buf = [0u16; GUID_BUF];
        let len = GUID_LEN;
        // SAFETY: `buf` is a live, writable array of `len` u16s for the call.
        let find = unsafe { FindFirstVolumeW(buf.as_mut_ptr(), len) };
        if find == INVALID_HANDLE_VALUE {
            return Err(Error::io(
                IoContext::Path {
                    op: "listing",
                    path: PathBuf::from("volumes"),
                },
                io::Error::last_os_error(),
            ));
        }
        loop {
            let name = trim_nul(&buf);
            if name.starts_with(&prefix) {
                names.push(name.to_vec());
            }
            if names.len() >= MAX_VOLUMES {
                break;
            }
            // SAFETY: `find` is the open search handle from FindFirstVolumeW
            // and `buf` is a live, writable array of `len` u16s.
            if unsafe { FindNextVolumeW(find, buf.as_mut_ptr(), len) } == 0 {
                break;
            }
        }
        // SAFETY: `find` is the open search handle, closed exactly once here.
        unsafe { FindVolumeClose(find) };

        Ok(names.iter().filter_map(|n| entry(n)).collect())
    }

    /// Describes one volume, or `None` for a CD/DVD or network volume.
    #[allow(unsafe_code)]
    fn entry(name: &[u16]) -> Option<VolumeEntry> {
        // Root form with the trailing backslash, NUL-terminated.
        let mut root = name.to_vec();
        if root.last() != Some(&(b'\\' as u16)) {
            root.push(b'\\' as u16);
        }
        let guid_path = PathBuf::from(OsString::from_wide(&root));
        root.push(0);

        // SAFETY: `root` is a live NUL-terminated wide string.
        let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
        if drive_type == DRIVE_CDROM || drive_type == DRIVE_REMOTE {
            return None;
        }

        let mounts = mount_points(&root);
        let (label, fs_name, bitlocker) = information(&root);
        let (disk, extent) = disk_extent(&guid_path);
        Some(VolumeEntry {
            guid_path,
            mounts,
            label,
            fs_name,
            disk,
            extent,
            bitlocker,
        })
    }

    #[allow(unsafe_code)]
    fn mount_points(root: &[u16]) -> Vec<PathBuf> {
        let mut buf = vec![0u16; 261];
        for _ in 0..3 {
            let mut needed: u32 = 0;
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            // SAFETY: `root` is a live NUL-terminated wide string; `buf` is a
            // live writable buffer of `len` u16s; `needed` is a live u32.
            let ok = unsafe {
                GetVolumePathNamesForVolumeNameW(root.as_ptr(), buf.as_mut_ptr(), len, &mut needed)
            };
            if ok != 0 {
                // `needed` is untrusted: never read past the buffer.
                let used = usize::try_from(needed).map_or(buf.len(), |n| n.min(buf.len()));
                return parse_multistring(buf.get(..used).unwrap_or_default())
                    .into_iter()
                    .map(|m| PathBuf::from(OsString::from_wide(&m)))
                    .collect();
            }
            if io::Error::last_os_error().raw_os_error() != Some(ERROR_MORE_DATA) {
                break;
            }
            let want = usize::try_from(needed).unwrap_or(MAX_NAMES_BUF);
            if want <= buf.len() || want > MAX_NAMES_BUF {
                break;
            }
            buf = vec![0u16; want];
        }
        Vec::new()
    }

    /// Label, filesystem name and BitLocker state.
    #[allow(unsafe_code)]
    fn information(root: &[u16]) -> (String, String, BitLockerState) {
        let mut label = [0u16; NAME_BUF];
        let mut fs = [0u16; NAME_BUF];
        // SAFETY: `root` is a live NUL-terminated wide string; `label` and
        // `fs` are live writable arrays of NAME_BUF u16s, passed with that
        // length; the three optional out-pointers are null, which the API
        // allows.
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                label.as_mut_ptr(),
                NAME_LEN,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                NAME_LEN,
            )
        };
        if ok == 0 {
            let locked = matches!(
                io::Error::last_os_error().raw_os_error(),
                Some(c) if c == ERROR_ACCESS_DENIED || c == FVE_E_LOCKED_VOLUME
            );
            let state = if locked {
                BitLockerState::Locked
            } else {
                BitLockerState::None
            };
            return (String::new(), String::new(), state);
        }
        (
            String::from_utf16_lossy(trim_nul(&label)),
            String::from_utf16_lossy(trim_nul(&fs)),
            BitLockerState::None,
        )
    }

    fn disk_extent(guid_path: &std::path::Path) -> (Option<PathBuf>, Option<(u64, u64)>) {
        let mut s = guid_path.as_os_str().to_string_lossy().into_owned();
        while s.ends_with('\\') {
            s.pop();
        }
        let Ok(file) = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&s)
        else {
            return (None, None);
        };
        // Room for the header and four extents; more than one is rejected
        // anyway (and a larger answer fails with ERROR_MORE_DATA).
        let mut out = [0u8; EXTENTS_HEADER + 4 * EXTENT_SIZE];
        let Ok(got) = ioctl(&file, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut out) else {
            return (None, None);
        };
        match parse_single_extent(out.get(..got).unwrap_or_default()) {
            Some((disk, start, len)) => (Some(physical_drive_path(disk)), Some((start, len))),
            None => (None, None),
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn unlock_bitlocker(entry: &VolumeEntry) -> Result<()> {
        let mount = entry.mounts.first().ok_or_else(|| {
            Error::unsupported("unlocking a BitLocker volume that has no drive letter or folder")
        })?;
        let verb = wide(std::ffi::OsStr::new("unlock-bde"));
        let file = wide(mount.as_os_str());
        // SAFETY: `verb` and `file` are live NUL-terminated wide strings; the
        // window, parameters and directory are null, which the API allows.
        let ret = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = ret as usize;
        if code <= 32 {
            return Err(Error::io(
                IoContext::Path {
                    op: "unlocking",
                    path: mount.clone(),
                },
                io::Error::other(format!("ShellExecuteW returned {code}")),
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::mem::{offset_of, size_of};
        use windows_sys::Win32::System::Ioctl::{DISK_EXTENT, VOLUME_DISK_EXTENTS};

        #[test]
        fn extent_layout_matches_windows_sys() {
            assert_eq!(offset_of!(VOLUME_DISK_EXTENTS, Extents), EXTENTS_HEADER);
            assert_eq!(size_of::<DISK_EXTENT>(), EXTENT_SIZE);
            assert_eq!(offset_of!(DISK_EXTENT, StartingOffset), 8);
            assert_eq!(offset_of!(DISK_EXTENT, ExtentLength), 16);
        }

        #[test]
        fn enumerates_without_panic() {
            let list = volumes().expect("volumes");
            for v in &list {
                assert!(
                    v.guid_path.to_string_lossy().starts_with(r"\\?\Volume{"),
                    "{:?}",
                    v.guid_path
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn multistring_cases() {
        assert!(parse_multistring(&[]).is_empty());
        assert!(parse_multistring(&[0, 0]).is_empty());
        assert_eq!(parse_multistring(&w("C:\\\0D:\\\0\0")).len(), 2);
        // Truncated: the last entry has no NUL and is dropped.
        assert_eq!(parse_multistring(&w("C:\\\0D:\\")), vec![w("C:\\")]);
        assert!(parse_multistring(&w("C:\\")).is_empty());
        // Oversize: a flood of entries is capped; an overlong entry dropped.
        let many: Vec<u16> = (0..1000).flat_map(|_| [b'a' as u16, 0]).collect();
        assert_eq!(parse_multistring(&many).len(), MAX_MOUNTS);
        let mut long = vec![b'a' as u16; MAX_MOUNT_LEN + 1];
        long.extend([0, 0]);
        assert!(parse_multistring(&long).is_empty());
    }

    fn extents(count: u32, recs: &[(u32, i64, i64)]) -> Vec<u8> {
        let mut b = vec![0u8; EXTENTS_HEADER];
        b[..4].copy_from_slice(&count.to_le_bytes());
        for &(d, s, l) in recs {
            let mut r = [0u8; EXTENT_SIZE];
            r[..4].copy_from_slice(&d.to_le_bytes());
            r[8..16].copy_from_slice(&s.to_le_bytes());
            r[16..24].copy_from_slice(&l.to_le_bytes());
            b.extend_from_slice(&r);
        }
        b
    }

    #[test]
    fn extent_parse() {
        assert_eq!(
            parse_single_extent(&extents(1, &[(3, 1 << 20, 4096)])),
            Some((3, 1 << 20, 4096))
        );
        assert_eq!(parse_single_extent(&extents(0, &[])), None);
        assert_eq!(
            parse_single_extent(&extents(2, &[(0, 0, 1), (0, 1, 1)])),
            None
        );
        assert_eq!(parse_single_extent(&extents(1, &[(0, -1, 10)])), None);
        assert_eq!(parse_single_extent(&extents(1, &[(0, 10, -1)])), None);
        // Count says one, buffer too short; and an empty buffer.
        assert_eq!(parse_single_extent(&extents(1, &[])), None);
        assert_eq!(parse_single_extent(&[]), None);
    }

    #[test]
    fn extent_matching() {
        let mk = |disk: &str, ext| VolumeEntry {
            guid_path: PathBuf::from(r"\\?\Volume{x}\"),
            mounts: Vec::new(),
            label: String::new(),
            fs_name: String::new(),
            disk: Some(PathBuf::from(disk)),
            extent: ext,
            bitlocker: BitLockerState::None,
        };
        let list = vec![
            mk(r"\\.\PhysicalDrive1", Some((100, 200))),
            mk(r"\\.\PhysicalDrive2", Some((100, 200))),
            mk(r"\\.\PhysicalDrive2", None),
        ];
        let d2 = Path::new(r"\\.\physicaldrive2");
        assert_eq!(volume_for_extent(&list, d2, 100, 200), Some(&list[1]));
        assert!(volume_for_extent(&list, d2, 100, 201).is_none());
        assert!(volume_for_extent(&list, d2, 101, 200).is_none());
        assert!(volume_for_extent(&list, Path::new(r"\\.\PhysicalDrive3"), 100, 200).is_none());
    }
}
