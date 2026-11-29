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

//! Mounting a volume for writing (X9 C6, `x9-hfs-write.md` §2, §7).
//!
//! Writing is a separate call, never a flag on [`probe::mount`](super::probe::mount):
//! [`mount_writable`] takes a [`BlockTarget`] and the [`Content`] the probe
//! found, and returns a volume whose [`FileSystem::writer`] is `Some`.
//! [`open_image_writable`] makes the target for a raw disk image. A writable
//! target must not be wrapped in a read cache (it would hide the writes).
//!
//! Formats with no writer, and writable formats in a shape the writer
//! refuses (an HFS wrapper, a volume that needs First Aid), fail with
//! [`Error::ReadOnly`] and a reason for the user.

use std::path::Path;

/// The volume formats that have a writer, by the names [`probe`](super::probe) gives them.
/// The Experimental setting lists these; NTFS and APFS join when their writers pass their checks.
#[must_use]
pub fn writable_formats() -> &'static [&'static str] {
    &["HFS", "HFS+", "HFSX"]
}
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::fs::probe::Content;
use crate::fs::{FileSystem, hfs, hfsplus};
use crate::image::{self, ImageFormat};
use crate::io::block::{BlockTarget, WritableSlice};
use crate::io::file::FileTarget;

/// Mounts the volume in `target` for writing, as what `content` names (from
/// [`probe`](super::probe::probe) on the same bytes).
///
/// `utc_offset_secs` is seconds to add to UTC for local time; classic HFS
/// stores local time (see [`local_utc_offset_secs`]). HFS+ and HFSX store
/// UTC and ignore it. Nothing is written to `target` by the mount.
///
/// Everything but HFS, HFS+ and HFSX fails with [`Error::ReadOnly`]. The
/// writer's own refusals (see its mount) pass through as the same error.
pub fn mount_writable(
    target: Arc<dyn BlockTarget>,
    content: Content,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    match content {
        Content::Hfs => {
            let opts = hfs::write::WriteOptions::new(utc_offset_secs);
            Ok(Arc::new(hfs::write::mount_writable(target, opts)?))
        }
        Content::HfsPlus | Content::Hfsx => {
            let opts = hfsplus::write::WriteOptions::new(utc_offset_secs);
            Ok(Arc::new(hfsplus::write::mount_writable(target, opts)?))
        }
        Content::HfsWrapped => Err(Error::ReadOnly {
            reason: "the volume is inside an HFS wrapper: writing to it is not supported".into(),
        }),
        Content::Empty | Content::Unknown => Err(Error::ReadOnly {
            reason: "Disk Atlas does not recognise this volume, so it cannot write to it".into(),
        }),
        other => Err(Error::ReadOnly {
            reason: format!(
                "writing to {} volumes is not supported yet",
                other.format_name()
            )
            .into(),
        }),
    }
}

/// Opens the raw disk image at `path` for writing, and returns the
/// `len` bytes at `start` (the whole file when `start` is 0 and `len` is the
/// file's length, a [`WritableSlice`] otherwise). Offsets of the result start
/// at 0 at `start`.
///
/// Only raw images (the file is the disk, with or without a partition map)
/// can be written. Every other image format fails with
/// [`Error::ReadOnly`] ("this image format is read-only"): raw-chunk UDIF
/// DMGs are left for a later unit. The file is opened with a read-only share
/// mode on Windows, so no other handle can write it.
pub fn open_image_writable(path: &Path, start: u64, len: u64) -> Result<Arc<dyn BlockTarget>> {
    if image::detect(path)? != ImageFormat::Raw {
        return Err(Error::ReadOnly {
            reason: "this image format is read-only".into(),
        });
    }
    let file: Arc<dyn BlockTarget> = Arc::new(FileTarget::open(path)?);
    if start == 0 && len == file.len() {
        return Ok(file);
    }
    Ok(Arc::new(WritableSlice::new(file, start, len)?))
}

/// Seconds to add to UTC to get this machine's local time now, for classic
/// HFS (which stores local time). Windows asks `GetTimeZoneInformation`;
/// other platforms return 0 (UTC) for now: macOS and Linux only compile in
/// X9 (spec non-goals), and a wrong offset changes a classic HFS date by
/// hours, not its validity.
pub fn local_utc_offset_secs() -> i32 {
    #[cfg(windows)]
    {
        windows_offset()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// The offset from a `GetTimeZoneInformation` answer: `id` is its return
/// value, the biases are minutes to add to local time to get UTC.
///
/// Daylight time (id 2) adds `daylight_bias`; standard time and "unknown"
/// (ids 0 and 1) add `standard_bias`; anything else (failure) is 0, and so is
/// a result outside plus or minus 24 hours.
#[cfg_attr(not(windows), allow(dead_code))]
fn offset_from_zone(id: u32, bias: i32, standard_bias: i32, daylight_bias: i32) -> i32 {
    let extra = match id {
        0 | 1 => standard_bias,
        2 => daylight_bias,
        _ => return 0,
    };
    let minutes = bias.saturating_add(extra).saturating_neg();
    let seconds = minutes.saturating_mul(60);
    if seconds.unsigned_abs() > 24 * 3600 {
        0
    } else {
        seconds
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_offset() -> i32 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

    // SAFETY: `TIME_ZONE_INFORMATION` is plain integers and arrays of
    // integers, so all-zero bytes are a valid value; the call only writes
    // into the struct we pass, which lives for the whole call.
    let (id, info) = unsafe {
        let mut info: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let id = GetTimeZoneInformation(&mut info);
        (id, info)
    };
    offset_from_zone(id, info.Bias, info.StandardBias, info.DaylightBias)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::io::block::MemTarget;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("disk-atlas-writable-{}-{name}", std::process::id()))
    }

    #[test]
    fn other_formats_and_wrapped_volumes_are_refused_with_a_reason() {
        for content in [
            Content::Ntfs,
            Content::Fat,
            Content::Apfs,
            Content::HfsWrapped,
            Content::Empty,
            Content::Unknown,
        ] {
            let target: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(vec![0; 4096]));
            let Err(Error::ReadOnly { reason }) = mount_writable(target, content, 0) else {
                panic!("{content:?} was not refused with ReadOnly");
            };
            assert!(!reason.is_empty());
        }
    }

    #[test]
    fn damaged_hfs_bytes_refuse_to_mount_without_a_panic() {
        for content in [Content::Hfs, Content::HfsPlus, Content::Hfsx] {
            let target: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(vec![0xA5; 8192]));
            assert!(mount_writable(target, content, 0).is_err(), "{content:?}");
        }
    }

    #[test]
    fn a_fresh_hfs_plus_and_hfsx_volume_mounts_writable() {
        use crate::fs::hfsplus::test_blank::{Blank, blank};
        for (blank_volume, content) in [
            (Blank::default(), Content::HfsPlus),
            (
                Blank {
                    hfsx: Some(0xCF),
                    ..Blank::default()
                },
                Content::Hfsx,
            ),
        ] {
            let target: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(blank(&blank_volume)));
            let fs = mount_writable(target, content, 3600).unwrap();
            assert!(fs.writer().is_some(), "{content:?}");
        }
    }

    #[test]
    fn raw_images_open_whole_or_as_a_slice_and_write_through() {
        let path = temp_path("raw.img");
        std::fs::write(&path, vec![0u8; 8192]).unwrap();
        let whole = open_image_writable(&path, 0, 8192).unwrap();
        whole.write_at(100, b"abc").unwrap();
        whole.flush().unwrap();
        drop(whole);
        let slice = open_image_writable(&path, 4096, 1024).unwrap();
        assert_eq!(slice.len(), 1024);
        slice.write_at(0, b"xyz").unwrap();
        // The slice never reaches outside its range.
        assert!(slice.write_at(1023, b"xy").is_err());
        drop(slice);
        assert!(open_image_writable(&path, 4096, 8192).is_err());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[100..103], b"abc");
        assert_eq!(&bytes[4096..4099], b"xyz");
        assert_eq!(bytes[1023 + 4096], 0);
        std::fs::remove_file(&path).unwrap();
    }

    /// A GPT disk holding an HFS+ volume: writing through the partition's
    /// slice changes only bytes inside the partition. The protective MBR, both
    /// GPT headers and both entry arrays stay as they were.
    #[test]
    fn writing_a_gpt_partition_leaves_the_rest_of_the_disk_alone() {
        use crate::fs::hfsplus::test_blank::{Blank, blank};
        use atlas_fs_core::fs::NewTimes;
        use atlas_partition::Guid;
        use atlas_partition::gpt::testutil as gpt;

        let volume = blank(&Blank::default());
        let sectors = volume.len() / 512;
        let first = 64usize;
        let last = first + sectors - 1;
        let total = last + 1 + 33 + 100;
        let mut disk = gpt::build(
            512,
            total,
            &[gpt::Spec {
                type_guid: Guid::HFS_PLUS.0,
                first: first as u64,
                last: last as u64,
                name: "Mac",
            }],
        );
        let (start, len) = ((first * 512) as u64, volume.len() as u64);
        disk[first * 512..first * 512 + volume.len()].copy_from_slice(&volume);
        let before = disk.clone();
        let path = temp_path("gpt.img");
        std::fs::write(&path, &disk).unwrap();

        let target = open_image_writable(&path, start, len).unwrap();
        let fs = mount_writable(target, Content::HfsPlus, 0).unwrap();
        let writer = fs.writer().unwrap();
        let root = fs.root();
        let dir = writer
            .create_dir(root, "inside", &NewTimes::default())
            .unwrap();
        writer
            .create_file(
                dir,
                "f.txt",
                &mut &b"hello"[..],
                5,
                &NewTimes::default(),
                &mut |_| std::ops::ControlFlow::Continue(()),
            )
            .unwrap();
        writer.close().unwrap();
        drop(fs);

        let after = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(after.len(), before.len());
        let (lo, hi) = (start as usize, (start + len) as usize);
        assert_eq!(
            after[..lo],
            before[..lo],
            "bytes before the partition changed"
        );
        assert_eq!(
            after[hi..],
            before[hi..],
            "bytes after the partition changed"
        );
        assert_ne!(after[lo..hi], before[lo..hi], "the volume was not written");
        // The map still reads the same way.
        let map = atlas_partition::read(&crate::io::block::MemSource::new(after))
            .unwrap()
            .unwrap();
        assert!(map.damage.is_empty());
        assert_eq!(
            (map.partitions[0].start, map.partitions[0].len),
            (start, len)
        );
    }

    #[test]
    fn other_image_formats_and_missing_files_are_refused() {
        let path = temp_path("disk.vhdx");
        let mut bytes = b"vhdxfile".to_vec();
        bytes.resize(8192, 0);
        std::fs::write(&path, bytes).unwrap();
        let Err(Error::ReadOnly { reason }) = open_image_writable(&path, 0, 8192) else {
            panic!("a VHDX was not refused with ReadOnly");
        };
        assert_eq!(reason, "this image format is read-only");
        std::fs::remove_file(&path).unwrap();
        assert!(open_image_writable(&temp_path("missing.img"), 0, 512).is_err());
    }

    #[test]
    fn time_zone_offsets() {
        // UTC+1 in standard time: Windows reports Bias -60.
        assert_eq!(offset_from_zone(1, -60, 0, -60), 3600);
        // Same zone in daylight time.
        assert_eq!(offset_from_zone(2, -60, 0, -60), 7200);
        // UTC-5 standard.
        assert_eq!(offset_from_zone(0, 300, 0, -60), -18000);
        // Failure and nonsense are UTC.
        assert_eq!(offset_from_zone(u32::MAX, -60, 0, -60), 0);
        assert_eq!(offset_from_zone(1, i32::MIN, 0, 0), 0);
        assert_eq!(offset_from_zone(1, 100_000, 0, 0), 0);
    }

    #[test]
    fn the_local_offset_is_a_sane_number_of_hours() {
        assert!(local_utc_offset_secs().abs() <= 14 * 3600);
    }
}
