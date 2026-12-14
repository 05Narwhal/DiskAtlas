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
//! or the whole disk when the disk has no map and holds a volume a writer
//! exists for, and when Windows has no volume on the disk. The kinds (Y3 F2,
//! widened in Y4 F5 to every format with a writer):
//!
//! - Apple HFS, by the partition's type alone (X9 C6);
//! - a data partition (GPT basic data or Linux filesystem data, MBR `0x01`,
//!   `0x04`, `0x06`, `0x07`, `0x0B`, `0x0C`, `0x0E` or `0x83`) **whose content
//!   says it holds a volume with a writer**: NTFS or BitLocker by the OEM id
//!   at byte 3 (`NTFS    `, `-FVE-FS-`), or anything the content probe names
//!   that has a row in `fs::writable` (FAT, exFAT, ext, XFS, Btrfs, UDF, ...)
//!   or is BitLocker To Go, LUKS or Core Storage (Y4 C6: a container whose own
//!   signature says what it is; the app writes inside it only after the secret
//!   opened it). APFS never counts here: it has its own type;
//! - APFS: the GPT APFS type **whose first bytes carry the container
//!   signature** `NXSB` (at byte 32).
//!
//! The EFI System Partition (GPT `C12A7328-…`, MBR `0xEF`), Microsoft
//! Reserved, recovery, swap and every other type are never written, whatever
//! they hold.
//!
//! That a kind is accepted here does not make it writable: the app offers
//! writing only for the formats in `writable_formats`, and the engine mounts
//! writable only what has a writer. [`check_write_range`] is the pure
//! decision; [`check_writable`] gathers its inputs.

use std::path::Path;

use atlas_partition::{Guid, PartitionMap, PartitionType};

use super::VolumeEntry;
use crate::error::{Error, Result};
use crate::fs::probe::{Content, PROBE_BYTES, probe_bytes};
use crate::io::block::BlockSource;

/// Byte offset of the volume header (HFS+, HFSX) and of the master directory
/// block (HFS): both sit 1024 bytes into the volume.
const SIGNATURE_AT: u64 = 1024;

/// Bytes of a volume's start the content check looks at: what the content
/// probe reads (ext's superblock at 1024, Btrfs's at 65536, UDF's volume
/// recognition sequence from 32768).
pub const HEAD_LEN: usize = PROBE_BYTES;

/// True when the content probe's answer names a volume Disk Atlas can write
/// inside a data partition or on a bare disk: a format with a writer row, or
/// BitLocker (whose writer carries NTFS, FAT or exFAT), LUKS or Core Storage (Y4 C6: the writer is inside the
/// container, reached after the secret opened it). APFS is not one: it
/// is written only in its own partition type.
pub fn is_writable_content(content: Content) -> bool {
    content != Content::Apfs
        && (matches!(
            content,
            Content::BitLocker | Content::Luks | Content::CoreStorage
        ) || crate::fs::writable::has_writer(content))
}

/// True when `head` (the start of a volume whose full length is `len`) holds
/// a volume of a format with a writer (see [`is_writable_content`]), or an
/// NTFS or BitLocker boot sector.
fn head_is_writable(head: &[u8], len: u64) -> bool {
    is_ntfs_or_bitlocker_head(head) || is_writable_content(probe_bytes(head, len))
}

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
    /// A type that holds file systems of several formats (GPT basic data and
    /// Linux filesystem data, MBR FAT, NTFS/exFAT and Linux types): the
    /// content decides.
    Data,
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
        PartitionType::Gpt(guid)
            if *guid == Guid::MICROSOFT_BASIC_DATA
                || *guid == Guid::LINUX_DATA
                || *guid == Guid::CORE_STORAGE =>
        {
            WriteKind::Data
        }
        PartitionType::Gpt(guid) if *guid == Guid::APFS => WriteKind::Apfs,
        // FAT12, FAT16 (<32 MiB, CHS, LBA), NTFS/exFAT, FAT32 (CHS, LBA), Linux.
        PartitionType::Mbr(0x01 | 0x04 | 0x06 | 0x07 | 0x0B | 0x0C | 0x0E | 0x83) => {
            WriteKind::Data
        }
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

/// True when `entries` can be a VeraCrypt system drive: at least one data partition, every other entry a data,
/// system or reserved partition (never an HFS or APFS one: a Mac disk is not system-encrypted by VeraCrypt), none
/// cut off by the end of the disk, no two overlapping.
fn is_system_drive_map(entries: &[MapEntry]) -> bool {
    entries.iter().any(|e| e.kind == WriteKind::Data)
        && entries
            .iter()
            .all(|e| matches!(e.kind, WriteKind::Data | WriteKind::Other) && !e.truncated)
        && entries.iter().enumerate().all(|(i, a)| {
            entries
                .iter()
                .skip(i.saturating_add(1))
                .all(|b| !overlaps((a.start, a.len), (b.start, b.len)))
        })
}

/// Decides whether `len` bytes at `start` of a disk may be opened for
/// writing. `Err` carries the reason, in words for the user.
///
/// `windows_volume_on_disk` is true when any Windows volume has an extent on
/// this disk. `disk_size` is the disk's size in bytes; `sector_size` its
/// logical sector size. `head` is the first bytes (at most [`HEAD_LEN`]) of
/// the range asked for, read by the caller; the data and APFS kinds and a
/// disk without a map look at it, and an empty `head` refuses them (a bare
/// disk with an HFS signature excepted). Pure: no I/O.
pub fn check_write_range(
    layout: Layout<'_>,
    windows_volume_on_disk: bool,
    sector_size: u32,
    disk_size: u64,
    start: u64,
    len: u64,
    head: &[u8],
) -> std::result::Result<(), &'static str> {
    check_write_range_with(
        layout,
        windows_volume_on_disk,
        sector_size,
        disk_size,
        start,
        len,
        head,
        false,
    )
}

/// [`check_write_range`] for a range whose encrypted volume the host already opened with its secret
/// (`container`, Y4 C6): the content test is skipped for a data partition or a disk without a map, because
/// VeraCrypt has no signature to find. Everything else (exactly one partition of a data kind, the whole map-less
/// disk, the sector rules, no Windows volume, an undamaged map) is checked as before; an ESP, a system or
/// reserved partition and an APFS or HFS partition are decided by their kind, never by this flag.
#[allow(clippy::too_many_arguments)]
pub fn check_write_range_with(
    layout: Layout<'_>,
    windows_volume_on_disk: bool,
    sector_size: u32,
    disk_size: u64,
    start: u64,
    len: u64,
    head: &[u8],
    container: bool,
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
                // A VeraCrypt system drive is opened whole (its header sits in the boot track, outside the
                // partition): only for a container the caller proved, and only for a disk that holds data
                // partitions alone. What is written still goes through the container's data area.
                if container && start == 0 && len == disk_size && is_system_drive_map(entries) {
                    return Ok(());
                }
                return Err("the range is not exactly one partition of the disk");
            };
            if exact.next().is_some() {
                return Err("the disk's partition map lists this partition twice");
            }
            match entry.kind {
                WriteKind::Hfs => {}
                WriteKind::Data if container || head_is_writable(head, len) => {}
                WriteKind::Data => {
                    return Err("this partition does not hold a volume Disk Atlas can write");
                }
                WriteKind::Apfs if is_apfs_head(head) => {}
                WriteKind::Apfs => {
                    return Err("this partition does not hold an APFS container");
                }
                WriteKind::Other => {
                    return Err(
                        "this partition's type is not one Disk Atlas writes (a system, reserved or unknown partition)",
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
            if !container && !is_hfs_signature(signature) && !head_is_writable(head, len) {
                return Err(
                    "the disk has no partition map and holds no volume Disk Atlas can write",
                );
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
    check_writable_full(source, disk, volumes, start, len, allow_apfs, false)
}

/// [`check_writable_with`] for a range whose encrypted volume the host opened with its secret (`container`:
/// see [`check_write_range_with`]).
pub fn check_writable_full(
    source: &dyn BlockSource,
    disk: &Path,
    volumes: &[VolumeEntry],
    start: u64,
    len: u64,
    allow_apfs: bool,
    container: bool,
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
                    && matches!(e.kind, WriteKind::Data | WriteKind::Apfs)
            });
            let head = if wants_head {
                read_head(source, start, len)?
            } else {
                Vec::new()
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
            check_write_range_with(
                layout,
                on_disk,
                source.sector_size(),
                source.len(),
                start,
                len,
                &head,
                container,
            )
        }
        None => {
            let mut signature = [0u8; 2];
            if source.len() >= SIGNATURE_AT.saturating_add(2) {
                source.read_at(SIGNATURE_AT, &mut signature)?;
            }
            // Only the whole disk can be written when it has no map.
            let head = if start == 0 && len == source.len() {
                read_head(source, start, len)?
            } else {
                Vec::new()
            };
            check_write_range_with(
                Layout::Bare { signature },
                on_disk,
                source.sector_size(),
                source.len(),
                start,
                len,
                &head,
                container,
            )
        }
    };
    decided.map_err(refuse)
}

/// The first [`HEAD_LEN`] bytes of the range (fewer when the range is
/// shorter); empty when the range does not lie inside the disk, so nothing is
/// read past its end.
fn read_head(source: &dyn BlockSource, start: u64, len: u64) -> Result<Vec<u8>> {
    let in_disk = start
        .checked_add(len)
        .is_some_and(|end| end <= source.len());
    if !in_disk {
        return Ok(Vec::new());
    }
    let head_len = usize::try_from(len).map_or(HEAD_LEN, |l| l.min(HEAD_LEN));
    let mut head = vec![0u8; head_len];
    source.read_at(start, &mut head)?;
    Ok(head)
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
    fn a_system_encrypted_drive_opens_whole_only_as_a_proven_container() {
        let entry = |start: u64, len: u64, kind| MapEntry {
            start,
            len,
            kind,
            truncated: false,
        };
        let data = [
            entry(512 * 64, 512 * 1000, WriteKind::Data),
            entry(512 * 2000, 512 * 500, WriteKind::Data),
        ];
        let whole = |entries: &[MapEntry], container| {
            check_write_range_with(
                Layout::Map(entries),
                false,
                SS,
                DISK,
                0,
                DISK,
                &[],
                container,
            )
        };
        assert_eq!(whole(&data, true), Ok(()));
        // Not without the proof, not with a Windows volume on it, not as a part of the disk.
        assert!(whole(&data, false).is_err());
        assert!(
            check_write_range_with(Layout::Map(&data), true, SS, DISK, 0, DISK, &[], true).is_err()
        );
        assert!(
            check_write_range_with(
                Layout::Map(&data),
                false,
                SS,
                DISK,
                0,
                DISK - 512,
                &[],
                true
            )
            .is_err()
        );
        // A system partition beside the data is fine; a Mac partition, a truncated or overlapping one, or no
        // data partition at all is not.
        let with_system = [
            entry(512 * 8, 512 * 50, WriteKind::Other),
            entry(512 * 64, 512 * 1000, WriteKind::Data),
        ];
        assert_eq!(whole(&with_system, true), Ok(()));
        let mac = [
            entry(512 * 64, 512 * 1000, WriteKind::Data),
            entry(512 * 2000, 512 * 500, WriteKind::Hfs),
        ];
        assert!(whole(&mac, true).is_err());
        let only_system = [entry(512 * 8, 512 * 50, WriteKind::Other)];
        assert!(whole(&only_system, true).is_err());
        let overlapping = [
            entry(512 * 64, 512 * 1000, WriteKind::Data),
            entry(512 * 500, 512 * 100, WriteKind::Data),
        ];
        assert!(whole(&overlapping, true).is_err());
        let cut = [MapEntry {
            truncated: true,
            ..entry(512 * 64, 512 * 1000, WriteKind::Data)
        }];
        assert!(whole(&cut, true).is_err());
        assert!(whole(&[], true).is_err());
    }

    #[test]
    fn an_encrypted_container_is_writable_only_by_its_own_signature() {
        // Y4 C6: a LUKS or Core Storage volume on a disk, whole or in a data partition, is a volume
        // with a writer inside; bytes that look like neither are not.
        let mut luks = vec![0u8; HEAD_LEN];
        luks[..6].copy_from_slice(b"LUKS\xba\xbe");
        luks[6..8].copy_from_slice(&[0, 2]);
        let mut core_storage = vec![0u8; HEAD_LEN];
        core_storage[8..10].copy_from_slice(&1u16.to_le_bytes());
        core_storage[10..12].copy_from_slice(&0x0010u16.to_le_bytes());
        core_storage[88..90].copy_from_slice(b"CS");
        let noise = vec![0x5Au8; HEAD_LEN];
        for head in [&luks, &core_storage] {
            assert!(head_is_writable(head, DISK));
            assert_eq!(
                check_write_range(
                    Layout::Bare { signature: [0, 0] },
                    false,
                    SS,
                    DISK,
                    0,
                    DISK,
                    head
                ),
                Ok(())
            );
            let one = [MapEntry {
                start: 512 * 64,
                len: 512 * 1000,
                kind: WriteKind::Data,
                truncated: false,
            }];
            assert_eq!(
                check_write_range(
                    Layout::Map(&one),
                    false,
                    SS,
                    DISK,
                    512 * 64,
                    512 * 1000,
                    head
                ),
                Ok(())
            );
        }
        assert!(!head_is_writable(&noise, DISK));
        assert!(
            check_write_range(
                Layout::Bare { signature: [0, 0] },
                false,
                SS,
                DISK,
                0,
                DISK,
                &noise
            )
            .is_err()
        );
        // A volume the host opened with its secret (VeraCrypt has no signature): the content test is
        // skipped and nothing else is.
        let one = |kind| {
            [MapEntry {
                start: 512 * 64,
                len: 512 * 1000,
                kind,
                truncated: false,
            }]
        };
        let proven = |layout: Layout<'_>, windows, s, l| {
            check_write_range_with(layout, windows, SS, DISK, s, l, &noise, true)
        };
        assert_eq!(
            proven(
                Layout::Map(&one(WriteKind::Data)),
                false,
                512 * 64,
                512 * 1000
            ),
            Ok(())
        );
        assert_eq!(
            proven(Layout::Bare { signature: [0, 0] }, false, 0, DISK),
            Ok(())
        );
        // Still refused: a system, reserved or unknown partition type, a range that is not exactly the
        // partition or the whole map-less disk, a Windows volume on the disk, a damaged map.
        assert!(
            proven(
                Layout::Map(&one(WriteKind::Other)),
                false,
                512 * 64,
                512 * 1000
            )
            .is_err()
        );
        assert!(
            proven(
                Layout::Map(&one(WriteKind::Data)),
                false,
                512 * 64,
                512 * 500
            )
            .is_err()
        );
        assert!(
            proven(
                Layout::Map(&one(WriteKind::Data)),
                true,
                512 * 64,
                512 * 1000
            )
            .is_err()
        );
        assert!(proven(Layout::Bare { signature: [0, 0] }, false, 512, DISK - 512).is_err());
        assert!(proven(Layout::Damaged, false, 0, DISK).is_err());
        // The Core Storage partition type is a data partition: the content decides.
        assert_eq!(
            write_kind(&PartitionType::Gpt(Guid::CORE_STORAGE)),
            WriteKind::Data
        );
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
        // exFAT has a writer since Y4 F3: the content probe names it.
        assert!(check(typed_disk(basic, 3, b"EXFAT   ")).is_ok());
        // Refused: a FAT OEM id with no boot sector behind it, a blank
        // partition, a near miss, and a signature of the wrong kind.
        for mark in [&b"MSDOS5.0"[..], b"NTFS   \0", b"ntfs    ", b""] {
            let result = check(typed_disk(basic, 3, mark));
            assert!(matches!(result, Err(Error::ReadOnly { .. })), "{mark:?}");
        }
        assert!(check(typed_disk(basic, 32, b"NXSB")).is_err());
        assert!(check(typed_disk(Guid::APFS.0, 3, b"NTFS    ")).is_err());
        assert!(check(typed_disk(Guid::APFS.0, 32, b"NXSA")).is_err());
        assert!(check(typed_disk(Guid::APFS.0, 31, b"NXSB")).is_err());
        // A type that is neither: never written, whatever it holds.
        assert!(check(typed_disk(Guid::EFI_SYSTEM.0, 3, b"NTFS    ")).is_err());
        assert!(check(typed_disk(Guid::EFI_SYSTEM.0, 3, b"EXFAT   ")).is_err());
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
    fn mbr_data_types_need_a_writable_head_and_other_mbr_types_are_refused() {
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
        // The FAT and Linux types are data types too (Y4 F5): the head decides.
        for kind in [0x01, 0x04, 0x06, 0x0B, 0x0C, 0x0E, 0x83] {
            assert!(check_writable(&build(kind, b"NTFS    "), disk, &[], start, len).is_ok());
            assert!(check_writable(&build(kind, b"EXFAT   "), disk, &[], start, len).is_ok());
            assert!(check_writable(&build(kind, b"MSDOS5.0"), disk, &[], start, len).is_err());
        }
        // The EFI System Partition, the GPT protective type, swap and hidden
        // FAT are never written, even with a head that would pass.
        for kind in [0xEF, 0xEE, 0x82, 0x1B, 0x00] {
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
            kind: WriteKind::Data,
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
        assert_eq!(write_kind(&PartitionType::Mbr(0x07)), WriteKind::Data);
        assert_eq!(write_kind(&PartitionType::Mbr(0x0C)), WriteKind::Data);
        assert_eq!(write_kind(&PartitionType::Mbr(0x83)), WriteKind::Data);
        assert_eq!(
            write_kind(&PartitionType::Gpt(Guid::LINUX_DATA)),
            WriteKind::Data
        );
        assert_eq!(write_kind(&PartitionType::Mbr(0xAF)), WriteKind::Hfs);
        assert_eq!(write_kind(&PartitionType::Mbr(0xEF)), WriteKind::Other);
        assert_eq!(
            write_kind(&PartitionType::Gpt(Guid::EFI_SYSTEM)),
            WriteKind::Other
        );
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

    /// The start of a FAT32 volume as `mkfs.fat` lays it out, enough for the
    /// content probe: jump, OEM id, 512-byte sectors, the type label at 82,
    /// boot code text where an MBR would keep its table, and `55 AA`.
    fn fat32_head() -> Vec<u8> {
        let mut head = vec![0u8; 4096];
        head[..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        head[3..11].copy_from_slice(b"mkfs.fat");
        head[11..13].copy_from_slice(&512u16.to_le_bytes());
        head[13] = 8;
        head[14..16].copy_from_slice(&32u16.to_le_bytes());
        head[16] = 2;
        head[21] = 0xF8;
        head[66] = 0x29;
        head[82..90].copy_from_slice(b"FAT32   ");
        let text = b"This is not a bootable disk.  Please insert a bootable floppy and\r\npress any key to try again ... \r\n";
        head[0x78..0x78 + text.len()].copy_from_slice(text);
        head[510..512].copy_from_slice(&[0x55, 0xAA]);
        head
    }

    /// `mark` written at byte `at` of an otherwise blank head.
    fn marked(at: usize, mark: &[u8]) -> Vec<u8> {
        let mut head = vec![0u8; HEAD_LEN];
        head[at..at + mark.len()].copy_from_slice(mark);
        head
    }

    #[test]
    fn data_partitions_accept_every_format_with_a_writer_by_its_content() {
        let entry = |kind| MapEntry {
            kind,
            ..hfs(512 * 64, 512 * 1000)
        };
        let decide = |kind, head: &[u8]| {
            check_write_range(
                Layout::Map(&[entry(kind)]),
                false,
                SS,
                DISK,
                512 * 64,
                512 * 1000,
                head,
            )
        };
        let writable = [
            ("FAT32", fat32_head()),
            ("exFAT", marked(3, b"EXFAT   ")),
            ("NTFS", marked(3, b"NTFS    ")),
            ("BitLocker", marked(3, b"-FVE-FS-")),
            ("ext", marked(1024 + 56, &0xEF53u16.to_le_bytes())),
            ("XFS", marked(0, b"XFSB")),
            ("Btrfs", marked(0x10040, b"_BHRfS_M")),
        ];
        for (name, head) in &writable {
            assert_eq!(decide(WriteKind::Data, head), Ok(()), "{name}");
            // The same content in a type that is never written: refused.
            assert!(decide(WriteKind::Other, head).is_err(), "{name}");
        }
        // Not a writable volume: blank, noise, an APFS container (its own
        // type only), a near-miss FAT sector without its boot signature.
        let mut no_sig = fat32_head();
        no_sig[510] = 0;
        for (name, head) in [
            ("blank", vec![0u8; HEAD_LEN]),
            (
                "noise",
                (0..HEAD_LEN).map(|i| (i * 31 % 251) as u8).collect(),
            ),
            ("APFS", marked(32, b"NXSB")),
            ("FAT without 55AA", no_sig),
            ("empty", Vec::new()),
        ] {
            assert!(decide(WriteKind::Data, &head).is_err(), "{name}");
        }
        // A short head (a tiny partition) is read as far as it goes.
        assert!(decide(WriteKind::Data, &fat32_head()[..511]).is_err());
    }

    #[test]
    fn a_disk_without_a_map_may_hold_any_volume_with_a_writer() {
        let bare = |head: &[u8], s, l| {
            check_write_range(
                Layout::Bare { signature: [0, 0] },
                false,
                SS,
                DISK,
                s,
                l,
                head,
            )
        };
        assert_eq!(bare(&fat32_head(), 0, DISK), Ok(()));
        assert_eq!(bare(&marked(3, b"EXFAT   "), 0, DISK), Ok(()));
        assert_eq!(
            bare(&marked(1024 + 56, &0xEF53u16.to_le_bytes()), 0, DISK),
            Ok(())
        );
        // Only as a whole, and never with nothing writable on it.
        assert!(bare(&fat32_head(), 512, DISK - 512).is_err());
        assert!(bare(&fat32_head(), 0, DISK - 512).is_err());
        assert!(bare(&marked(32, b"NXSB"), 0, DISK).is_err());
        assert!(bare(&[], 0, DISK).is_err());
        // Windows has a volume on it: refused whatever it holds.
        assert!(
            check_write_range(
                Layout::Bare { signature: [0, 0] },
                true,
                SS,
                DISK,
                0,
                DISK,
                &fat32_head()
            )
            .is_err()
        );
    }

    #[test]
    fn a_superfloppy_fat_stick_is_read_as_a_bare_disk_and_accepted_whole() {
        let disk = Path::new("/dev/sdb");
        let mut bytes = vec![0u8; 4096 * 512];
        bytes[..4096].copy_from_slice(&fat32_head());
        let src = MemSource::new(bytes);
        // The boot sector's `55 AA` does not make it a partition map.
        assert!(atlas_partition::read(&src).unwrap().is_none());
        assert!(check_writable(&src, disk, &[], 0, DISK).is_ok());
        assert!(check_writable(&src, disk, &[], 512 * 64, 512 * 1000).is_err());
    }

    #[test]
    fn linux_and_fat_partitions_of_real_maps_are_judged_by_their_content() {
        let disk = Path::new("/dev/sdb");
        let (start, len) = (64 * 512, 512 * 512);
        let check = |bytes: Vec<u8>| check_writable(&MemSource::new(bytes), disk, &[], start, len);
        let ext = 0xEF53u16.to_le_bytes();
        assert!(check(typed_disk(Guid::LINUX_DATA.0, 1024 + 56, &ext)).is_ok());
        assert!(check(typed_disk(Guid::MICROSOFT_BASIC_DATA.0, 1024 + 56, &ext)).is_ok());
        assert!(check(typed_disk(Guid::LINUX_DATA.0, 0, &fat32_head())).is_ok());
        // The EFI System Partition holds a valid FAT volume and is refused.
        assert!(check(typed_disk(Guid::EFI_SYSTEM.0, 0, &fat32_head())).is_err());
        // A blank Linux partition and one holding an APFS container: refused.
        assert!(check(typed_disk(Guid::LINUX_DATA.0, 0, &[])).is_err());
        assert!(check(typed_disk(Guid::LINUX_DATA.0, 32, b"NXSB")).is_err());
        // An MBR stick with one FAT32 (LBA) partition holding FAT32.
        let mut mbr = vec![0u8; 4096 * 512];
        put(&mut mbr[..512], 0, 0x00, 0x0C, 64, 512);
        mbr[64 * 512..64 * 512 + 4096].copy_from_slice(&fat32_head());
        assert!(check_writable(&MemSource::new(mbr), disk, &[], start, len).is_ok());
    }
}
