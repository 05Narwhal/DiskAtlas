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

//! The decision whether a byte range of a physical disk may be opened for
//! writing (X9 C6, `x9-hfs-write.md` §7).
//!
//! The elevated helper makes this decision itself and never takes the
//! app's word for it. A range is writable only when it is exactly one
//! partition of the disk's own partition map of a kind a writer exists for,
//! or the whole disk when the disk has no map and an HFS signature, and when
//! Windows has no volume on the disk. The kinds (Y3 F2):
//!
//! - Apple HFS, by the partition's type alone (X9 C6);
//! - NTFS or BitLocker: a GPT basic data or MBR `0x07` partition **whose
//!   first sector says so** (`NTFS    ` or `-FVE-FS-` at byte 3), because the
//!   same type holds FAT and exFAT;
//! - APFS: the GPT APFS type **whose first bytes carry the container
//!   signature** `NXSB` (at byte 32).
//!
//! That a kind is accepted here does not make it writable: the app offers
//! writing only for the formats in `writable_formats`, and the engine mounts
//! writable only what has a writer. [`check_write_range`] is the pure
//! decision; [`check_writable`] gathers its inputs.

use std::path::Path;

use atlas_partition::{Guid, PartitionMap, PartitionType};

use super::VolumeEntry;
use crate::error::{Error, Result};
use crate::io::block::BlockSource;

/// Byte offset of the volume header (HFS+, HFSX) and of the master directory
/// block (HFS): both sit 1024 bytes into the volume.
const SIGNATURE_AT: u64 = 1024;

/// Bytes of a partition's first sector the content check looks at.
pub const HEAD_LEN: usize = 64;

/// Whether two signature bytes name an HFS family volume: `BD` (HFS), `H+`
/// (HFS+) or `HX` (HFSX).
pub fn is_hfs_signature(sig: [u8; 2]) -> bool {
    matches!(&sig, b"BD" | b"H+" | b"HX")
}

/// What a partition's type says about whether it may be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    /// Apple HFS (the type alone decides).
    Hfs,
    /// GPT basic data or MBR `0x07`: NTFS or BitLocker if the first sector
    /// says so; the type also holds FAT and exFAT.
    WindowsData,
    /// The GPT APFS type: a container if the first bytes say so.
    Apfs,
    /// Anything else: never written.
    Other,
}

/// One partition of a map, reduced to what the decision needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapEntry {
    /// First byte.
    pub start: u64,
    /// Length in bytes.
    pub len: u64,
    /// What the map types it as (see [`write_kind`]).
    pub kind: WriteKind,
    /// The map claimed more bytes than the disk has.
    pub truncated: bool,
}

/// What the disk carries besides the range asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout<'a> {
    /// A partition map with these partitions.
    Map(&'a [MapEntry]),
    /// A partition map the reader could only partly use (a bad header copy or
    /// entries it dropped): a dropped entry may overlap the range, so nothing
    /// on such a disk is written.
    Damaged,
    /// No partition map; the two bytes at byte 1024 of the disk.
    Bare {
        /// The bytes at offset 1024.
        signature: [u8; 2],
    },
}

/// True for a partition type of Apple HFS: the GPT HFS+ GUID
/// (`48465300-0000-11AA-AA11-00306543ECAC`, which HFSX shares), MBR type
/// `0xAF`, APM `Apple_HFS` or `Apple_HFSX`.
pub fn is_apple_hfs(kind: &PartitionType) -> bool {
    match kind {
        PartitionType::Gpt(guid) => *guid == Guid::HFS_PLUS,
        PartitionType::Mbr(id) => *id == 0xAF,
        PartitionType::Apm(name) => name == "Apple_HFS" || name == "Apple_HFSX",
    }
}

/// The [`WriteKind`] of a partition type.
pub fn write_kind(kind: &PartitionType) -> WriteKind {
    if is_apple_hfs(kind) {
        return WriteKind::Hfs;
    }
    match kind {
        PartitionType::Gpt(guid) if *guid == Guid::MICROSOFT_BASIC_DATA => WriteKind::WindowsData,
        PartitionType::Gpt(guid) if *guid == Guid::APFS => WriteKind::Apfs,
        PartitionType::Mbr(0x07) => WriteKind::WindowsData,
        _ => WriteKind::Other,
    }
}

/// True when the first bytes of a partition (`head`) name NTFS (`NTFS    `)
/// or BitLocker (`-FVE-FS-`) as the OEM id at byte 3.
pub fn is_ntfs_or_bitlocker_head(head: &[u8]) -> bool {
    matches!(head.get(3..11), Some(b"NTFS    " | b"-FVE-FS-"))
}

/// True when the first bytes of a partition (`head`) carry the APFS container
/// signature `NXSB` at byte 32.
pub fn is_apfs_head(head: &[u8]) -> bool {
    head.get(32..36) == Some(b"NXSB")
}

/// The partitions of `map` as [`MapEntry`] values.
pub fn map_entries(map: &PartitionMap) -> Vec<MapEntry> {
    map.partitions
        .iter()
        .map(|p| MapEntry {
            start: p.start,
            len: p.len,
            kind: write_kind(&p.kind),
            truncated: p.truncated,
        })
        .collect()
}

/// True when `a` and `b` (start, length) share a byte. An overflowing end
/// counts as overlapping.
fn overlaps(a: (u64, u64), b: (u64, u64)) -> bool {
    match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
        (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
        _ => true,
    }
}

/// Decides whether `len` bytes at `start` of a disk may be opened for
/// writing. `Err` carries the reason, in words for the user.
///
/// `windows_volume_on_disk` is true when any Windows volume has an extent on
/// this disk. `disk_size` is the disk's size in bytes; `sector_size` its
/// logical sector size. `head` is the first bytes (at most [`HEAD_LEN`]) of
/// the range asked for, read by the caller; only the NTFS, BitLocker and
/// APFS kinds look at it, and an empty `head` refuses them. Pure: no I/O.
pub fn check_write_range(
    layout: Layout<'_>,
    windows_volume_on_disk: bool,
    sector_size: u32,
    disk_size: u64,
    start: u64,
    len: u64,
    head: &[u8],
) -> std::result::Result<(), &'static str> {
    let sector = u64::from(sector_size);
    if sector == 0 || len == 0 {
        return Err("the range to write is empty");
    }
    if !start.is_multiple_of(sector) || !len.is_multiple_of(sector) {
        return Err("the volume does not start and end on a sector boundary of the disk");
    }
    match start.checked_add(len) {
        Some(end) if end <= disk_size => {}
        _ => return Err("the volume reaches past the end of the disk"),
    }
    if windows_volume_on_disk {
        return Err("Windows has a volume on this disk, so writing to it is not allowed");
    }
    match layout {
        Layout::Damaged => Err("the disk's partition map is damaged: run a disk check first"),
        Layout::Map(entries) => {
            let mut exact = entries.iter().filter(|e| e.start == start && e.len == len);
            let Some(entry) = exact.next() else {
                return Err("the range is not exactly one partition of the disk");
            };
            if exact.next().is_some() {
                return Err("the disk's partition map lists this partition twice");
            }
            match entry.kind {
                WriteKind::Hfs => {}
                WriteKind::WindowsData if is_ntfs_or_bitlocker_head(head) => {}
                WriteKind::WindowsData => {
                    return Err("this partition does not hold an NTFS or BitLocker volume");
                }
                WriteKind::Apfs if is_apfs_head(head) => {}
                WriteKind::Apfs => {
                    return Err("this partition does not hold an APFS container");
                }
                WriteKind::Other => {
                    return Err(
                        "this partition is not an Apple HFS, NTFS, BitLocker or APFS partition",
                    );
                }
            }
            if entry.truncated {
                return Err("the partition map says the partition is larger than the disk");
            }
            let clash = entries.iter().any(|e| {
                !(e.start == start && e.len == len) && overlaps((e.start, e.len), (start, len))
            });
            if clash {
                return Err("another partition overlaps this one: the partition map is damaged");
            }
            Ok(())
        }
        Layout::Bare { signature } => {
            if start != 0 || len != disk_size {
                return Err("a disk without a partition map can only be written as a whole");
            }
            if !is_hfs_signature(signature) {
                return Err("the disk has no partition map and no HFS signature");
            }
            Ok(())
        }
    }
}

/// True when a volume of `volumes` has its extent on `disk` (compared ASCII
/// case-insensitively, as `\\.\PhysicalDrive3`).
pub fn volume_on_disk(volumes: &[VolumeEntry], disk: &Path) -> bool {
    let Some(want) = disk.as_os_str().to_str() else {
        // A path that is not text cannot be matched: do not guess.
        return true;
    };
    // A volume whose disk is not known (one spanning several disks, or one
    // whose extents could not be read) may sit on this disk: fail closed.
    volumes.iter().any(|v| {
        v.disk
            .as_deref()
            .and_then(|d| d.as_os_str().to_str())
            .is_none_or(|d| d.eq_ignore_ascii_case(want))
    })
}

/// Reads `disk`'s partition map and signature through `source` (the disk,
/// read-only) and applies [`check_write_range`]. Refusals are
/// [`Error::ReadOnly`]; a read failure is passed on.
pub fn check_writable(
    source: &dyn BlockSource,
    disk: &Path,
    volumes: &[VolumeEntry],
    start: u64,
    len: u64,
) -> Result<()> {
    check_writable_with(source, disk, volumes, start, len, true)
}

/// [`check_writable`] with the choice of accepting an APFS partition. macOS
/// devices say `false`: macOS mounts and writes APFS disks itself (Y3 F3,
/// APFS design §8, images only).
pub fn check_writable_with(
    source: &dyn BlockSource,
    disk: &Path,
    volumes: &[VolumeEntry],
    start: u64,
    len: u64,
    allow_apfs: bool,
) -> Result<()> {
    let refuse = |reason: &'static str| Error::ReadOnly {
        reason: reason.into(),
    };
    let map = atlas_partition::read(source)
        .map_err(|_| refuse("the disk's partition map cannot be read"))?;
    let on_disk = volume_on_disk(volumes, disk);
    let decided = match &map {
        Some(map) => {
            let entries = map_entries(map);
            let layout = if map.damage.is_empty() {
                Layout::Map(&entries)
            } else {
                Layout::Damaged
            };
            // The partition's first bytes, for the kinds that need them: read
            // only when the range is exactly a partition of such a kind, and
            // never past the disk.
            let wants_head = entries.iter().any(|e| {
                e.start == start
                    && e.len == len
                    && matches!(e.kind, WriteKind::WindowsData | WriteKind::Apfs)
            });
            let mut head = [0u8; HEAD_LEN];
            let head_len = usize::try_from(len).map_or(HEAD_LEN, |l| l.min(HEAD_LEN));
            let in_disk = start
                .checked_add(len)
                .is_some_and(|end| end <= source.len());
            let head: &[u8] = match head.get_mut(..head_len) {
                Some(buf) if wants_head && in_disk => {
                    source.read_at(start, buf)?;
                    buf
                }
                _ => &[],
            };
            if !allow_apfs
                && entries
                    .iter()
                    .any(|e| e.start == start && e.len == len && e.kind == WriteKind::Apfs)
            {
                return Err(refuse(
                    "macOS writes APFS disks itself: use Finder or diskutil, not Disk Atlas",
                ));
            }
            check_write_range(
                layout,
                on_disk,
                source.sector_size(),
                source.len(),
                start,
                len,
                head,
            )
        }
        None => {
            let mut signature = [0u8; 2];
            if source.len() >= SIGNATURE_AT.saturating_add(2) {
                source.read_at(SIGNATURE_AT, &mut signature)?;
            }
            check_write_range(
                Layout::Bare { signature },
                on_disk,
                source.sector_size(),
                source.len(),
                start,
                len,
                &[],
            )
        }
    };
    decided.map_err(refuse)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use atlas_partition::gpt::testutil as gpt;
    use atlas_partition::mbr::testutil::put;

    use super::*;
    use crate::io::block::MemSource;

    const SS: u32 = 512;
    const DISK: u64 = 4096 * 512;

    fn hfs(start: u64, len: u64) -> MapEntry {
        MapEntry {
            start,
            len,
            kind: WriteKind::Hfs,
            truncated: false,
        }
    }

    fn check(entries: &[MapEntry], win: bool, start: u64, len: u64) -> Result<(), &'static str> {
        check_write_range(Layout::Map(entries), win, SS, DISK, start, len, &[])
    }

    #[test]
    fn exactly_one_apple_partition_is_accepted() {
        let map = [hfs(512 * 64, 512 * 1000), hfs(512 * 2000, 512 * 100)];
        assert_eq!(check(&map, false, 512 * 64, 512 * 1000), Ok(()));
        assert_eq!(check(&map, false, 512 * 2000, 512 * 100), Ok(()));
    }

    #[test]
    fn a_range_that_is_not_exactly_a_partition_is_refused() {
        let map = [hfs(512 * 64, 512 * 1000), hfs(512 * 1064, 512 * 100)];
        // Off by one sector at either end, inside, and covering both.
        for (s, l) in [
            (512 * 65, 512 * 1000),
            (512 * 63, 512 * 1000),
            (512 * 64, 512 * 999),
            (512 * 64, 512 * 1001),
            (512 * 64, 512 * 1100),
            (0, DISK),
        ] {
            assert!(check(&map, false, s, l).is_err(), "{s} {l}");
        }
    }

    #[test]
    fn unaligned_empty_and_out_of_disk_ranges_are_refused() {
        let map = [hfs(512 * 64, 512 * 1000)];
        assert!(check(&map, false, 512 * 64 + 1, 512 * 1000).is_err());
        assert!(check(&map, false, 512 * 64, 0).is_err());
        let past = [hfs(DISK - 512, 1024)];
        assert!(check(&past, false, DISK - 512, 1024).is_err());
        let wrap = [hfs(u64::MAX - 511, 512)];
        assert!(check(&wrap, false, u64::MAX - 511, 512).is_err());
        assert!(check_write_range(Layout::Map(&map), false, 0, DISK, 0, 512, &[]).is_err());
    }

    #[test]
    fn other_partitions_a_volume_on_the_disk_and_damaged_maps_are_refused() {
        let ntfs = MapEntry {
            kind: WriteKind::Other,
            ..hfs(512 * 64, 512 * 1000)
        };
        assert!(check(&[ntfs], false, 512 * 64, 512 * 1000).is_err());
        let map = [hfs(512 * 64, 512 * 1000)];
        assert!(check(&map, true, 512 * 64, 512 * 1000).is_err());
        let truncated = MapEntry {
            truncated: true,
            ..hfs(512 * 64, 512 * 1000)
        };
        assert!(check(&[truncated], false, 512 * 64, 512 * 1000).is_err());
        // Another entry overlapping the target, and a duplicate of it.
        let overlapping = [hfs(512 * 64, 512 * 1000), hfs(512 * 500, 512 * 100)];
        assert!(check(&overlapping, false, 512 * 64, 512 * 1000).is_err());
        let twice = [hfs(512 * 64, 512 * 1000), hfs(512 * 64, 512 * 1000)];
        assert!(check(&twice, false, 512 * 64, 512 * 1000).is_err());
    }

    #[test]
    fn a_disk_without_a_map_needs_a_signature_and_the_whole_disk() {
        let bare = |sig: &[u8; 2], s, l| {
            check_write_range(Layout::Bare { signature: *sig }, false, SS, DISK, s, l, &[])
        };
        assert_eq!(bare(b"H+", 0, DISK), Ok(()));
        assert_eq!(bare(b"HX", 0, DISK), Ok(()));
        assert_eq!(bare(b"BD", 0, DISK), Ok(()));
        assert!(bare(&[0, 0], 0, DISK).is_err());
        assert!(bare(b"NT", 0, DISK).is_err());
        assert!(bare(b"H+", 512, DISK - 512).is_err());
        assert!(bare(b"H+", 0, DISK - 512).is_err());
    }

    #[test]
    fn partition_types_that_count_as_apple_hfs() {
        assert!(is_apple_hfs(&PartitionType::Gpt(Guid::HFS_PLUS)));
        assert!(!is_apple_hfs(&PartitionType::Gpt(
            Guid::MICROSOFT_BASIC_DATA
        )));
        assert!(!is_apple_hfs(&PartitionType::Gpt(Guid::APFS)));
        assert!(is_apple_hfs(&PartitionType::Mbr(0xAF)));
        assert!(!is_apple_hfs(&PartitionType::Mbr(0x07)));
        assert!(is_apple_hfs(&PartitionType::Apm("Apple_HFS".into())));
        assert!(is_apple_hfs(&PartitionType::Apm("Apple_HFSX".into())));
        assert!(!is_apple_hfs(&PartitionType::Apm("Apple_Free".into())));
    }

    fn volume(disk: Option<&str>) -> VolumeEntry {
        VolumeEntry {
            guid_path: PathBuf::from(r"\\?\Volume{x}\"),
            mounts: Vec::new(),
            label: String::new(),
            fs_name: "NTFS".into(),
            disk: disk.map(PathBuf::from),
            extent: Some((0, 512)),
            bitlocker: super::super::BitLockerState::None,
        }
    }

    #[test]
    fn volumes_on_the_disk_are_found_case_insensitively() {
        let vols = [volume(Some(r"\\.\PhysicalDrive0"))];
        let d3 = Path::new(r"\\.\PhysicalDrive3");
        assert!(!volume_on_disk(&vols, d3));
        assert!(volume_on_disk(&vols, Path::new(r"\\.\physicaldrive0")));
        assert!(!volume_on_disk(&[], d3));
    }

    #[test]
    fn a_volume_on_an_unknown_disk_refuses_every_disk() {
        // A volume spanning disks (or with unread extents) may be on this one.
        let vols = [volume(Some(r"\\.\PhysicalDrive0")), volume(None)];
        assert!(volume_on_disk(&vols, Path::new(r"\\.\PhysicalDrive3")));
    }

    /// The whole path: map read from bytes, then the decision.
    #[test]
    fn real_maps_are_read_and_checked() {
        let disk = Path::new(r"\\.\PhysicalDrive3");
        let (start, len) = (512 * 64, 512 * 512);

        let mut mbr = vec![0u8; 4096 * 512];
        put(&mut mbr[..512], 0, 0x80, 0xAF, 64, 512);
        put(&mut mbr[..512], 1, 0x00, 0x07, 600, 100);
        let src = MemSource::new(mbr);
        assert!(check_writable(&src, disk, &[], start, len).is_ok());
        let ntfs = (600 * 512, 100 * 512);
        assert!(matches!(
            check_writable(&src, disk, &[], ntfs.0, ntfs.1),
            Err(Error::ReadOnly { .. })
        ));
        assert!(matches!(
            check_writable(
                &src,
                disk,
                &[volume(Some(r"\\.\PhysicalDrive3"))],
                start,
                len
            ),
            Err(Error::ReadOnly { .. })
        ));

        let gpt_bytes = gpt::build(
            512,
            4096,
            &[
                gpt::Spec {
                    type_guid: Guid::HFS_PLUS.0,
                    first: 64,
                    last: 575,
                    name: "Mac",
                },
                gpt::Spec {
                    type_guid: Guid::MICROSOFT_BASIC_DATA.0,
                    first: 600,
                    last: 699,
                    name: "Win",
                },
            ],
        );
        let src = MemSource::new(gpt_bytes);
        assert!(check_writable(&src, disk, &[], start, len).is_ok());
        assert!(check_writable(&src, disk, &[], 600 * 512, 100 * 512).is_err());

        // No map: a signature at 1024 decides.
        let mut bare = vec![0u8; 4096 * 512];
        bare[1024..1026].copy_from_slice(b"H+");
        assert!(check_writable(&MemSource::new(bare), disk, &[], 0, DISK).is_ok());
        let blank = MemSource::new(vec![0u8; 4096 * 512]);
        assert!(matches!(
            check_writable(&blank, disk, &[], 0, DISK),
            Err(Error::ReadOnly { .. })
        ));
        // A disk too short to hold a signature does not panic.
        let tiny = MemSource::new(vec![0u8; 1024]);
        assert!(check_writable(&tiny, disk, &[], 0, 1024).is_err());
    }

    /// A GPT disk with one HFS+ partition at sectors 64..=575 and one
    /// Windows partition at 600..=699.
    fn gpt_disk() -> Vec<u8> {
        gpt::build(
            512,
            4096,
            &[
                gpt::Spec {
                    type_guid: Guid::HFS_PLUS.0,
                    first: 64,
                    last: 575,
                    name: "Mac",
                },
                gpt::Spec {
                    type_guid: Guid::MICROSOFT_BASIC_DATA.0,
                    first: 600,
                    last: 699,
                    name: "Win",
                },
            ],
        )
    }

    /// A GPT disk with a partition of `type_guid` at sectors 64..=575 with
    /// `mark` written at byte `at` of it, and an HFS+ partition at 600..=699.
    fn typed_disk(type_guid: [u8; 16], at: usize, mark: &[u8]) -> Vec<u8> {
        let mut bytes = gpt::build(
            512,
            4096,
            &[
                gpt::Spec {
                    type_guid,
                    first: 64,
                    last: 575,
                    name: "Vol",
                },
                gpt::Spec {
                    type_guid: Guid::HFS_PLUS.0,
                    first: 600,
                    last: 699,
                    name: "Mac",
                },
            ],
        );
        let base = 64 * 512 + at;
        bytes[base..base + mark.len()].copy_from_slice(mark);
        bytes
    }

    #[test]
    fn ntfs_bitlocker_and_apfs_partitions_are_accepted_only_with_their_signature() {
        let disk = Path::new(r"\\.\PhysicalDrive3");
        let (start, len) = (64 * 512, 512 * 512);
        let check = |bytes: Vec<u8>| check_writable(&MemSource::new(bytes), disk, &[], start, len);
        // Accepted: the OEM ids and the container signature.
        let basic = Guid::MICROSOFT_BASIC_DATA.0;
        assert!(check(typed_disk(basic, 3, b"NTFS    ")).is_ok());
        assert!(check(typed_disk(basic, 3, b"-FVE-FS-")).is_ok());
        assert!(check(typed_disk(Guid::APFS.0, 32, b"NXSB")).is_ok());
        // Refused: FAT and exFAT in the same partition type, a blank
        // partition, a near miss, and a signature of the wrong kind.
        for mark in [
            &b"EXFAT   "[..],
            b"MSDOS5.0",
            b"NTFS   \0",
            b"ntfs    ",
            b"",
        ] {
            let result = check(typed_disk(basic, 3, mark));
            assert!(matches!(result, Err(Error::ReadOnly { .. })), "{mark:?}");
        }
        assert!(check(typed_disk(basic, 32, b"NXSB")).is_err());
        assert!(check(typed_disk(Guid::APFS.0, 3, b"NTFS    ")).is_err());
        assert!(check(typed_disk(Guid::APFS.0, 32, b"NXSA")).is_err());
        assert!(check(typed_disk(Guid::APFS.0, 31, b"NXSB")).is_err());
        // A type that is neither: never written, whatever it holds.
        assert!(check(typed_disk(Guid::LINUX_DATA.0, 3, b"NTFS    ")).is_err());
        // The HFS partition of the same disk is still accepted by type alone.
        let src = MemSource::new(typed_disk(basic, 3, b"NTFS    "));
        assert!(check_writable(&src, disk, &[], 600 * 512, 100 * 512).is_ok());
    }

    #[test]
    fn ntfs_partitions_follow_every_other_rule_of_the_guard() {
        let disk = Path::new(r"\\.\PhysicalDrive3");
        let (start, len) = (64 * 512, 512 * 512);
        let bytes = typed_disk(Guid::MICROSOFT_BASIC_DATA.0, 3, b"NTFS    ");
        let src = MemSource::new(bytes.clone());
        // Mounted by Windows: a volume on this disk, or on an unknown disk.
        assert!(
            check_writable(
                &src,
                disk,
                &[volume(Some(r"\\.\PhysicalDrive3"))],
                start,
                len
            )
            .is_err()
        );
        assert!(check_writable(&src, disk, &[volume(None)], start, len).is_err());
        // Another disk's volume does not matter.
        assert!(
            check_writable(
                &src,
                disk,
                &[volume(Some(r"\\.\PhysicalDrive0"))],
                start,
                len
            )
            .is_ok()
        );
        // A range that is not exactly the partition: a sector off, the whole
        // disk, and past the disk. None of them reads past the disk.
        for (s, l) in [
            (start + 512, len),
            (start, len - 512),
            (start, len + 512),
            (0, DISK),
            (DISK - 512, 1024),
            (u64::MAX - 511, 512),
        ] {
            assert!(check_writable(&src, disk, &[], s, l).is_err(), "{s} {l}");
        }
        // A damaged map refuses it too.
        let mut damaged = bytes;
        damaged[512 + 40] ^= 0xFF;
        let src = MemSource::new(damaged);
        assert!(check_writable(&src, disk, &[], start, len).is_err());
    }

    #[test]
    fn mbr_type_7_needs_the_signature_and_other_mbr_types_are_refused() {
        let disk = Path::new(r"\\.\PhysicalDrive3");
        let build = |kind: u8, oem: &[u8; 8]| {
            let mut mbr = vec![0u8; 4096 * 512];
            put(&mut mbr[..512], 0, 0x80, kind, 64, 512);
            mbr[64 * 512 + 3..64 * 512 + 11].copy_from_slice(oem);
            MemSource::new(mbr)
        };
        let (start, len) = (64 * 512, 512 * 512);
        assert!(check_writable(&build(0x07, b"NTFS    "), disk, &[], start, len).is_ok());
        assert!(check_writable(&build(0x07, b"-FVE-FS-"), disk, &[], start, len).is_ok());
        assert!(check_writable(&build(0x07, b"EXFAT   "), disk, &[], start, len).is_err());
        // FAT32 and Linux types are never written, even with an NTFS head.
        for kind in [0x0B, 0x0C, 0x83, 0xEE] {
            let src = build(kind, b"NTFS    ");
            assert!(
                check_writable(&src, disk, &[], start, len).is_err(),
                "type {kind:#x}"
            );
        }
    }

    #[test]
    fn the_content_checks_refuse_short_and_empty_heads() {
        assert!(!is_ntfs_or_bitlocker_head(&[]));
        assert!(!is_ntfs_or_bitlocker_head(b"\0\0\0NTFS   "));
        assert!(!is_apfs_head(&[0u8; 35]));
        let mut head = [0u8; HEAD_LEN];
        head[32..36].copy_from_slice(b"NXSB");
        assert!(is_apfs_head(&head));
        assert!(!is_apfs_head(&head[1..]));
        // An unread head refuses the kinds that need one.
        let basic = MapEntry {
            kind: WriteKind::WindowsData,
            ..hfs(512 * 64, 512 * 1000)
        };
        let apfs = MapEntry {
            kind: WriteKind::Apfs,
            ..basic
        };
        for entry in [basic, apfs] {
            assert!(
                check_write_range(
                    Layout::Map(&[entry]),
                    false,
                    SS,
                    DISK,
                    512 * 64,
                    512 * 1000,
                    &[]
                )
                .is_err()
            );
        }
        assert_eq!(write_kind(&PartitionType::Gpt(Guid::APFS)), WriteKind::Apfs);
        assert_eq!(
            write_kind(&PartitionType::Mbr(0x07)),
            WriteKind::WindowsData
        );
        assert_eq!(write_kind(&PartitionType::Mbr(0xAF)), WriteKind::Hfs);
        assert_eq!(write_kind(&PartitionType::Mbr(0x0C)), WriteKind::Other);
    }

    #[test]
    fn a_hybrid_mbr_never_beats_the_gpt_it_sits_in_front_of() {
        // A hybrid MBR: the protective entry plus an Apple (0xAF) entry that
        // disagrees with the GPT about where the HFS partition is.
        let disk_path = Path::new(r"\.\PhysicalDrive3");
        let mut bytes = gpt_disk();
        put(&mut bytes[..512], 0, 0x00, 0xEE, 1, 4095);
        put(&mut bytes[..512], 1, 0x00, 0xAF, 1000, 512);
        let src = MemSource::new(bytes);
        // The GPT's HFS partition is the one that is used...
        assert!(check_writable(&src, disk_path, &[], 64 * 512, 512 * 512).is_ok());
        // ...the MBR's 0xAF range is no partition of the disk...
        assert!(check_writable(&src, disk_path, &[], 1000 * 512, 512 * 512).is_err());
        // ...and neither is the area the protective entry covers.
        assert!(check_writable(&src, disk_path, &[], 512, 4095 * 512).is_err());
        assert!(check_writable(&src, disk_path, &[], 0, DISK).is_err());
    }

    #[test]
    fn a_protective_mbr_without_a_usable_gpt_writes_nothing() {
        let disk_path = Path::new(r"\.\PhysicalDrive3");
        let mut bytes = gpt_disk();
        // Both copies of the GPT header lose their signature.
        bytes[512..520].fill(0);
        let backup = bytes.len() - 512;
        bytes[backup..backup + 8].fill(0);
        put(&mut bytes[..512], 0, 0x00, 0xEE, 1, 4095);
        let src = MemSource::new(bytes);
        assert!(matches!(
            check_writable(&src, disk_path, &[], 64 * 512, 512 * 512),
            Err(Error::ReadOnly { .. })
        ));
    }

    #[test]
    fn a_damaged_gpt_header_copy_refuses_every_write() {
        let disk_path = Path::new(r"\.\PhysicalDrive3");
        // The primary header's CRC no longer matches: the reader falls back to
        // the backup and records damage. The range itself is still listed.
        let mut bytes = gpt_disk();
        bytes[512 + 40] ^= 0xFF;
        let src = MemSource::new(bytes);
        let map = atlas_partition::read(&src).unwrap().unwrap();
        assert!(!map.damage.is_empty());
        assert!(map.partitions.iter().any(|p| p.start == 64 * 512));
        assert!(matches!(
            check_writable(&src, disk_path, &[], 64 * 512, 512 * 512),
            Err(Error::ReadOnly { .. })
        ));
        // A damaged backup header with a good primary is not read at all, and
        // the write is clamped to the partition, so the backup is never touched.
        let mut bytes = gpt_disk();
        let backup = bytes.len() - 512;
        bytes[backup + 40] ^= 0xFF;
        let src = MemSource::new(bytes);
        assert!(check_writable(&src, disk_path, &[], 64 * 512, 512 * 512).is_ok());
        // The undamaged disk is fine.
        let src = MemSource::new(gpt_disk());
        assert!(check_writable(&src, disk_path, &[], 64 * 512, 512 * 512).is_ok());
    }
}
