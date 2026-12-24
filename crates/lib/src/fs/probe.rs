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

//! The probe registry: names what a source contains from its bytes alone,
//! and mounts the contents that have a reader.

use std::sync::Arc;

use crate::error::{Error, Result};
use crate::fs::{FileSystem, apfs, hfs, hfsplus};
use crate::io::block::BlockSource;

/// How many bytes from the start of a source the probes see. ISO 9660's
/// descriptor at byte 32769, the UDF recognition sequence and the Btrfs
/// superblock (4 KiB at 64 KiB) are inside it.
pub const PROBE_BYTES: usize = 64 * 1024 + 4096;

/// What a disk or partition contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Content {
    /// An APFS container.
    Apfs,
    /// An HFS+ volume.
    HfsPlus,
    /// An HFSX (case-sensitive HFS+) volume.
    Hfsx,
    /// An HFS+ volume inside an HFS wrapper.
    HfsWrapped,
    /// A classic HFS volume.
    Hfs,
    /// A Macintosh File System volume (400K floppies, before HFS). Detected
    /// and reported; there is no reader.
    Mfs,
    /// A Core Storage physical volume (FileVault 2 and Mac OS Extended
    /// (Journaled, Encrypted) on HFS+). Mounts as a container with one volume
    /// per logical volume, locked or ready.
    CoreStorage,
    /// An NTFS volume.
    Ntfs,
    /// An exFAT volume.
    ExFat,
    /// A FAT12, FAT16 or FAT32 volume.
    Fat,
    /// An ext2, ext3 or ext4 volume.
    Ext,
    /// An XFS volume.
    Xfs,
    /// An F2FS volume.
    F2fs,
    /// A Btrfs volume.
    Btrfs,
    /// A cramfs image (either byte order, also with the 512-byte pad).
    Cramfs,
    /// An EROFS image (Android and container read-only filesystem).
    Erofs,
    /// A SquashFS 4 image.
    Squashfs,
    /// A littlefs 2 volume (a microcontroller's flash).
    Littlefs,
    /// An Amiga OFS or FFS volume (an ADF floppy or an HDF hard disk image).
    Amiga,
    /// A LUKS1 or LUKS2 encrypted volume. Mounts as a container holding one
    /// locked volume.
    Luks,
    /// A BitLocker encrypted volume (Windows 7 and later). Mounts as a
    /// container holding one locked volume.
    BitLocker,
    /// A UDF volume.
    Udf,
    /// An ISO 9660 volume.
    Iso9660,
    /// Nothing but zeros (or no bytes at all).
    Empty,
    /// Bytes that no probe recognises.
    Unknown,
}

impl Content {
    /// The name the sidebar shows for a volume of this content once it is mounted. A few
    /// contents hold variants the probe cannot tell apart (FAT12, FAT16 and FAT32; the fast and
    /// the old Amiga file system), and Enable writing matches the writer rows by the exact name,
    /// so those take the name the mounted volume reports. Every other content keeps
    /// [`Content::format_name`].
    pub fn mounted_format_name(self, reported: Option<&'static str>) -> &'static str {
        match self {
            Self::Fat | Self::Amiga => reported.unwrap_or_else(|| self.format_name()),
            _ => self.format_name(),
        }
    }

    /// The name the sidebar shows. A wrapped HFS+ volume shows as "HFS+".
    pub fn format_name(self) -> &'static str {
        match self {
            Self::Apfs => "APFS",
            Self::HfsPlus | Self::HfsWrapped => "HFS+",
            Self::Hfsx => "HFSX",
            Self::Hfs => "HFS",
            Self::Mfs => "MFS",
            Self::CoreStorage => "Core Storage",
            Self::Ntfs => "NTFS",
            Self::ExFat => "exFAT",
            Self::Fat => "FAT",
            Self::Ext => "ext",
            Self::Xfs => "XFS",
            Self::F2fs => "F2FS",
            Self::Btrfs => "Btrfs",
            Self::Cramfs => "cramfs",
            Self::Erofs => "EROFS",
            Self::Squashfs => "SquashFS",
            Self::Littlefs => "littlefs",
            Self::Amiga => "Amiga FFS/OFS",
            Self::Luks => "LUKS",
            Self::BitLocker => "BitLocker",
            Self::Udf => "UDF",
            Self::Iso9660 => "ISO 9660",
            Self::Empty => "Empty",
            Self::Unknown => "Unknown",
        }
    }
}

/// One probe: a pure function over the first [`PROBE_BYTES`] of a source (or
/// fewer, if the source is smaller) and the source's length.
///
/// A check returns `None` when the bytes do not match or the buffer is too
/// short to hold the bytes it needs.
pub struct Probe {
    /// A short name for logs and tests.
    pub name: &'static str,
    /// The check itself.
    pub check: fn(&[u8], u64) -> Option<Content>,
}

/// Every probe, most specific first. The first match wins.
///
/// APFS, HFS+ and HFS come before ISO 9660 and UDF so that a hybrid Mac CD
/// (HFS at byte 1024, ISO 9660 at byte 32769) is named for its HFS side;
/// UDF comes before ISO 9660 because a UDF disc usually carries both.
pub static PROBES: &[Probe] = &[
    Probe {
        name: "apfs",
        check: check_apfs,
    },
    Probe {
        name: "hfs-plus",
        check: check_hfs_plus,
    },
    Probe {
        name: "hfs-wrapped",
        check: check_hfs_wrapped,
    },
    Probe {
        name: "hfs",
        check: check_hfs,
    },
    Probe {
        name: "mfs",
        check: check_mfs,
    },
    Probe {
        name: "core-storage",
        check: check_core_storage,
    },
    // Before NTFS and FAT: a BitLocker To Go volume can carry a FAT label.
    Probe {
        name: "bitlocker",
        check: check_bitlocker,
    },
    Probe {
        name: "ntfs",
        check: check_ntfs,
    },
    Probe {
        name: "exfat",
        check: check_exfat,
    },
    Probe {
        name: "fat",
        check: check_fat,
    },
    Probe {
        name: "ext",
        check: check_ext,
    },
    Probe {
        name: "xfs",
        check: check_xfs,
    },
    Probe {
        name: "f2fs",
        check: check_f2fs,
    },
    Probe {
        name: "btrfs",
        check: check_btrfs,
    },
    Probe {
        name: "luks",
        check: check_luks,
    },
    Probe {
        name: "udf",
        check: check_udf,
    },
    Probe {
        name: "iso9660",
        check: check_iso9660,
    },
    Probe {
        name: "cramfs",
        check: check_cramfs,
    },
    Probe {
        name: "erofs",
        check: check_erofs,
    },
    Probe {
        name: "squashfs",
        check: check_squashfs,
    },
    Probe {
        name: "littlefs",
        check: check_littlefs,
    },
    Probe {
        name: "amiga",
        check: check_amiga,
    },
];

/// Reads the first [`PROBE_BYTES`] of `source` (one read) and names its
/// content.
///
/// An empty source or an all-zero buffer is [`Content::Empty`]; bytes that
/// no probe recognises are [`Content::Unknown`]; a read failure is an error.
pub fn probe(source: &dyn BlockSource) -> Result<Content> {
    let len = source.len();
    let want = usize::try_from(len).unwrap_or(usize::MAX).min(PROBE_BYTES);
    let mut head = vec![0u8; want];
    source.read_at(0, &mut head)?;
    Ok(probe_bytes(&head, len))
}

/// The pure part of [`probe`], for callers that already hold the bytes.
/// `head` is the start of the source and `source_len` its full length.
pub fn probe_bytes(head: &[u8], source_len: u64) -> Content {
    if head.iter().all(|&b| b == 0) {
        return Content::Empty;
    }
    PROBES
        .iter()
        .find_map(|probe| (probe.check)(head, source_len))
        .unwrap_or(Content::Unknown)
}

/// What mounting a source gave.
///
/// Most formats put one volume in a partition. A container format (APFS)
/// puts several in one, sharing its space; they come back together so the
/// app can show them as one segment of the disk.
#[non_exhaustive]
pub enum Mount {
    /// One volume that has the source to itself.
    Volume(Arc<dyn FileSystem>),
    /// Several volumes sharing the source, in the container's own order.
    /// May be empty: a container with no volumes.
    Container(Vec<ContainerVolume>),
}

impl Mount {
    /// The filesystem of a single-volume mount. `None` for a container.
    pub fn into_volume(self) -> Option<Arc<dyn FileSystem>> {
        match self {
            Self::Volume(fs) => Some(fs),
            Self::Container(_) => None,
        }
    }
}

pub use crate::fs::{ContainerVolume, LockedVolume, VolumeRole, VolumeState};

/// Mounts `source` as what `content` names (from [`probe`]).
///
/// `Ok(None)` when there is no reader for that content yet. `Err` when
/// there is one and the source cannot be mounted at all; a container whose
/// volumes fail one by one is `Ok` with each failure in its
/// [`VolumeState`].
pub fn mount(source: Arc<dyn BlockSource>, content: Content) -> Result<Option<Mount>> {
    match content {
        Content::HfsPlus | Content::Hfsx | Content::HfsWrapped => {
            Ok(Some(Mount::Volume(Arc::new(hfsplus::mount(source)?))))
        }
        Content::Hfs => Ok(Some(Mount::Volume(Arc::new(hfs::mount(source)?)))),
        Content::ExFat => Ok(Some(Mount::Volume(Arc::new(crate::fs::exfat::mount(
            source,
        )?)))),
        Content::Iso9660 => Ok(Some(Mount::Volume(Arc::new(crate::fs::iso9660::mount(
            source,
        )?)))),
        Content::Fat => Ok(Some(Mount::Volume(Arc::new(crate::fs::fat::mount(
            source,
        )?)))),
        Content::Udf => Ok(Some(Mount::Volume(Arc::new(crate::fs::udf::mount(
            source,
        )?)))),
        Content::Ext => Ok(Some(Mount::Volume(Arc::new(crate::fs::ext::mount(
            source,
        )?)))),
        Content::Xfs => Ok(Some(Mount::Volume(Arc::new(crate::fs::xfs::mount(
            source,
        )?)))),
        Content::F2fs => Ok(Some(Mount::Volume(Arc::new(crate::fs::f2fs::mount(
            source,
        )?)))),
        Content::Btrfs => Ok(Some(Mount::Volume(Arc::new(crate::fs::btrfs::mount(
            source,
        )?)))),
        Content::Cramfs => Ok(Some(Mount::Volume(Arc::new(crate::fs::cramfs::mount(
            source,
        )?)))),
        Content::Erofs => Ok(Some(Mount::Volume(Arc::new(crate::fs::erofs::mount(
            source,
        )?)))),
        Content::Squashfs => Ok(Some(Mount::Volume(Arc::new(crate::fs::squashfs::mount(
            source,
        )?)))),
        Content::Littlefs => Ok(Some(Mount::Volume(Arc::new(crate::fs::littlefs::mount(
            source,
        )?)))),
        Content::Amiga => Ok(Some(Mount::Volume(Arc::new(crate::fs::affs::mount(
            source,
        )?)))),
        Content::Apfs => Ok(Some(Mount::Container(apfs::mount(source)?))),
        Content::Luks => Ok(Some(Mount::Container(crate::crypt::luks::mount(
            source,
            mount_inside_luks,
        )?))),
        Content::BitLocker => Ok(Some(Mount::Container(crate::crypt::bitlocker::mount(
            source,
            mount_inside_bitlocker,
        )?))),
        Content::Ntfs => {
            let fs = crate::fs::ntfs::mount(source)?;
            crate::fs::efs::attach(&fs);
            Ok(Some(Mount::Volume(Arc::new(fs))))
        }
        Content::CoreStorage => Ok(Some(Mount::Container(atlas_corestorage::mount(
            source,
            mount_inside_core_storage,
        )?))),
        Content::Mfs | Content::Empty | Content::Unknown => Ok(None),
    }
}

/// The mounter the LUKS reader runs on a volume it has unlocked.
fn mount_inside_luks(payload: Arc<dyn BlockSource>) -> Result<Arc<dyn FileSystem>> {
    mount_unlocked(payload, "LUKS")
}

/// The mounter the BitLocker reader runs on a volume it has unlocked.
fn mount_inside_bitlocker(payload: Arc<dyn BlockSource>) -> Result<Arc<dyn FileSystem>> {
    mount_unlocked(payload, "BitLocker")
}

/// The mounter the Core Storage reader runs on a logical volume it has opened.
pub(crate) fn mount_inside_core_storage(
    payload: Arc<dyn BlockSource>,
) -> Result<Arc<dyn FileSystem>> {
    mount_unlocked(payload, "Core Storage")
}

/// What an unlocked volume turned out to hold.
pub enum Unlocked {
    /// One filesystem.
    Volume(Arc<dyn FileSystem>),
    /// A member of a RAID, LVM or other set (LVM inside LUKS is how Ubuntu and Debian encrypt a
    /// disk), with the decrypted bytes it is read from.
    Member(Box<crate::layer::Member>, Arc<dyn BlockSource>),
    /// An XFS filesystem that keeps files on a realtime device of `bytes` bytes, which is mounted
    /// again with that device once it is picked, from the decrypted bytes `data`.
    Realtime {
        /// The filesystem without its realtime device.
        fs: Arc<dyn FileSystem>,
        /// The decrypted bytes it is read from.
        data: Arc<dyn BlockSource>,
        /// The size of its realtime section.
        bytes: u64,
    },
    /// No files of its own: an ext journal device, or data no reader knows, which may be the
    /// second device of another volume (an XFS realtime device carries no superblock).
    Raw {
        /// The decrypted bytes.
        data: Arc<dyn BlockSource>,
        /// For an ext journal device: the UUID its volume names it by.
        journal: Option<[u8; 16]>,
    },
}

/// Unlocks `locked`, a `container` ("LUKS", "BitLocker") volume, with `password` and says what is
/// inside. Blocking; fails as [`LockedVolume::unlock`] does.
pub fn unlock(locked: &dyn LockedVolume, password: &str, container: &str) -> Result<Unlocked> {
    let Some(payload) = locked.unlock_payload(password) else {
        return locked.unlock(password).map(Unlocked::Volume);
    };
    let payload = payload?;
    let content = probe(&*payload)?;
    // A device of a Btrfs filesystem over several reads as Btrfs. Sets are put together from
    // members inside LUKS only.
    if matches!(content, Content::Unknown | Content::Empty | Content::Btrfs)
        && let Ok(Some(member)) = crate::layer::probe(&payload)
        && (content != Content::Btrfs || matches!(member, crate::layer::Member::Btrfs(_)))
    {
        if container == "LUKS" {
            return Ok(Unlocked::Member(Box::new(member), payload));
        }
    } else if matches!(content, Content::Unknown | Content::Empty) {
        return Ok(Unlocked::Raw {
            data: payload,
            journal: None,
        });
    }
    if content == Content::Ext
        && let Ok(Some(uuid)) = atlas_ext::journal_device(&*payload)
    {
        return Ok(Unlocked::Raw {
            data: payload,
            journal: Some(uuid),
        });
    }
    if content == Content::Xfs {
        let fs = crate::fs::xfs::mount(Arc::clone(&payload))?;
        return Ok(match fs.realtime_bytes() {
            Some(bytes) => Unlocked::Realtime {
                fs: Arc::new(fs),
                data: payload,
                bytes,
            },
            None => Unlocked::Volume(Arc::new(fs)),
        });
    }
    mount_unlocked(payload, container).map(Unlocked::Volume)
}

/// Probes and mounts what an unlocked `container` ("LUKS", "BitLocker") volume
/// holds: one filesystem, not another container.
fn mount_unlocked(payload: Arc<dyn BlockSource>, container: &str) -> Result<Arc<dyn FileSystem>> {
    let content = probe(&*payload)?;
    // A RAID, LVM, ZFS or other set member reads as unknown data to the filesystem probe:
    // say what it is (LVM inside LUKS is how many Linux distributions encrypt a disk).
    if matches!(content, Content::Unknown | Content::Empty)
        && let Ok(Some(member)) = crate::layer::probe(&payload)
    {
        return Err(Error::unsupported(format!(
            "the unlocked volume is part of a {} set, which cannot be opened inside a {container} volume yet",
            member.kind().member_format()
        )));
    }
    match mount(payload, content)? {
        Some(Mount::Volume(fs)) => Ok(fs),
        Some(_) => Err(Error::unsupported(format!(
            "the unlocked volume holds a container ({}) that cannot be opened inside a {container} volume yet",
            content.format_name()
        ))),
        None => Err(Error::unsupported(format!(
            "the unlocked volume holds {}, which has no reader",
            match content {
                Content::Empty => "nothing",
                Content::Unknown => "data in a format that is not recognised",
                other => other.format_name(),
            }
        ))),
    }
}

/// `len` bytes at `offset`, or `None` when the buffer is too short.
fn bytes_at(head: &[u8], offset: usize, len: usize) -> Option<&[u8]> {
    head.get(offset..offset.checked_add(len)?)
}

/// True when `needle` is at `offset`.
fn has(head: &[u8], offset: usize, needle: &[u8]) -> bool {
    bytes_at(head, offset, needle.len()) == Some(needle)
}

fn be16(head: &[u8], offset: usize) -> Option<u16> {
    let b = bytes_at(head, offset, 2)?;
    Some(u16::from_be_bytes(b.try_into().ok()?))
}

fn le16(head: &[u8], offset: usize) -> Option<u16> {
    let b = bytes_at(head, offset, 2)?;
    Some(u16::from_le_bytes(b.try_into().ok()?))
}

/// APFS: `NXSB` right after the 32-byte object header of the container
/// superblock.
fn check_apfs(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 32, b"NXSB").then_some(Content::Apfs)
}

/// HFS+ (`H+`, version 4) and HFSX (`HX`, version 5): the volume header at
/// byte 1024.
fn check_hfs_plus(head: &[u8], _len: u64) -> Option<Content> {
    let signature = be16(head, 1024)?;
    let version = be16(head, 1026)?;
    match (signature, version) {
        (0x482B, 4) => Some(Content::HfsPlus),
        (0x4858, 5) => Some(Content::Hfsx),
        _ => None,
    }
}

/// An HFS master directory block (`BD`) whose `drEmbedSigWord`, at offset
/// 0x7C of the block, is `H+`.
fn check_hfs_wrapped(head: &[u8], _len: u64) -> Option<Content> {
    (be16(head, 1024)? == 0x4244 && be16(head, 1024 + 0x7C)? == 0x482B)
        .then_some(Content::HfsWrapped)
}

/// A classic HFS master directory block: `BD` at byte 1024.
fn check_hfs(head: &[u8], _len: u64) -> Option<Content> {
    (be16(head, 1024)? == 0x4244).then_some(Content::Hfs)
}

/// A Macintosh File System master directory block: `D2 D7` at byte 1024.
fn check_mfs(head: &[u8], _len: u64) -> Option<Content> {
    (be16(head, 1024)? == 0xD2D7).then_some(Content::Mfs)
}

/// Core Storage physical volume header: format version 1 at byte 8, block
/// type 0x0010 at byte 10 (both little-endian) and `CS` at byte 88.
fn check_core_storage(head: &[u8], _len: u64) -> Option<Content> {
    (has(head, 88, b"CS") && le16(head, 8)? == 1 && le16(head, 10)? == 0x0010)
        .then_some(Content::CoreStorage)
}

/// NTFS: the OEM ID of the boot sector.
fn check_ntfs(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 3, b"NTFS    ").then_some(Content::Ntfs)
}

/// exFAT: the `FileSystemName` field of the main boot sector.
fn check_exfat(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 3, b"EXFAT   ").then_some(Content::ExFat)
}

/// FAT12/16/32: boot signature, a filesystem type label and a plausible
/// bytes-per-sector value. The label is informational and not trustworthy
/// on its own, so the boot signature and the BPB field are required too.
fn check_fat(head: &[u8], _len: u64) -> Option<Content> {
    if !has(head, 510, &[0x55, 0xAA]) {
        return None;
    }
    let label = has(head, 54, b"FAT") || has(head, 82, b"FAT32");
    let sector = matches!(le16(head, 11)?, 512 | 1024 | 2048 | 4096);
    (label && sector).then_some(Content::Fat)
}

/// ext2/3/4: `s_magic` at offset 56 of the superblock, which starts at 1024.
fn check_ext(head: &[u8], _len: u64) -> Option<Content> {
    (le16(head, 1024 + 56)? == 0xEF53).then_some(Content::Ext)
}

/// F2FS: the superblock at byte 1024 starts with the magic 0xF2F52010 (little-endian).
fn check_f2fs(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 1024, &[0x10, 0x20, 0xF5, 0xF2]).then_some(Content::F2fs)
}

/// XFS: the superblock at byte 0 starts with "XFSB".
fn check_xfs(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 0, b"XFSB").then_some(Content::Xfs)
}

/// Btrfs: the superblock at byte 65536 holds "_BHRfS_M" at its offset 0x40.
fn check_btrfs(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 0x10040, b"_BHRfS_M").then_some(Content::Btrfs)
}

/// LUKS: `LUKS\xba\xbe` and a version of 1 or 2 (big-endian) at byte 0.
fn check_luks(head: &[u8], _len: u64) -> Option<Content> {
    crate::crypt::luks::is_luks(head).then_some(Content::Luks)
}

/// BitLocker: `-FVE-FS-` at byte 3 of the boot sector, or a To Go `MSWIN4.1`
/// boot sector that carries the FVE metadata GUID.
fn check_bitlocker(head: &[u8], _len: u64) -> Option<Content> {
    crate::crypt::bitlocker::is_bitlocker(head).then_some(Content::BitLocker)
}

/// UDF: a Volume Recognition Sequence of 2048-byte descriptors from byte
/// 32768, with `NSR02` or `NSR03` as the identifier (byte 1) of one of them.
fn check_udf(head: &[u8], _len: u64) -> Option<Content> {
    (0..8usize)
        .filter_map(|k| k.checked_mul(2048)?.checked_add(32768)?.checked_add(1))
        .any(|at| has(head, at, b"NSR02") || has(head, at, b"NSR03"))
        .then_some(Content::Udf)
}

/// cramfs: its magic in either byte order and `Compressed ROMFS` at byte 16, at
/// byte 0 or (padded) byte 512.
fn check_cramfs(head: &[u8], _len: u64) -> Option<Content> {
    [0, 512]
        .into_iter()
        .any(|at| {
            (has(head, at, &[0x45, 0x3d, 0xcd, 0x28]) || has(head, at, &[0x28, 0xcd, 0x3d, 0x45]))
                && has(head, at.saturating_add(16), b"Compressed ROMFS")
        })
        .then_some(Content::Cramfs)
}

/// EROFS: the little-endian magic `0xE0F5E1E2` at byte 1024 (the superblock).
fn check_erofs(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 1024, &[0xe2, 0xe1, 0xf5, 0xe0]).then_some(Content::Erofs)
}

/// Amiga: `DOS` and a type byte 0 to 7 at byte 0 of the boot block (the volume itself is checked when it is mounted: a tiny
/// source fails there with an error).
fn check_amiga(head: &[u8], _len: u64) -> Option<Content> {
    (has(head, 0, b"DOS") && head.get(3).is_some_and(|t| *t <= 7)).then_some(Content::Amiga)
}

/// littlefs: the superblock entry (name tag `0x0ff`, then `littlefs`) at byte 4 of block 0 or of
/// block 1, whose size is not known yet, so every power of two the probe bytes reach is tried.
fn check_littlefs(head: &[u8], _len: u64) -> Option<Content> {
    let named = |at: usize| {
        has(head, at.saturating_add(8), b"littlefs")
            && bytes_at(head, at.saturating_add(4), 4) == Some(&[0xf0, 0x0f, 0xff, 0xf7][..])
    };
    let mut block = 128usize;
    (named(0) || {
        let mut found = false;
        while block <= head.len() {
            found |= named(block);
            block = block.saturating_mul(2);
        }
        found
    })
    .then_some(Content::Littlefs)
}

/// SquashFS: `hsqs` at byte 0 and version 4 at byte 28.
fn check_squashfs(head: &[u8], _len: u64) -> Option<Content> {
    (has(head, 0, b"hsqs") && has(head, 28, &[4, 0])).then_some(Content::Squashfs)
}

/// ISO 9660: `CD001` at byte 1 of the first volume descriptor (byte 32768).
fn check_iso9660(head: &[u8], _len: u64) -> Option<Content> {
    has(head, 32769, b"CD001").then_some(Content::Iso9660)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{Error, IoContext};
    use crate::io::block::MemSource;

    /// A zero buffer holding each `bytes` at its `offset`, just long enough.
    fn fixture(parts: &[(usize, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        for (offset, bytes) in parts {
            put(&mut buf, *offset, bytes);
        }
        buf
    }

    fn put(buf: &mut Vec<u8>, offset: usize, bytes: &[u8]) {
        let end = offset + bytes.len();
        if buf.len() < end {
            buf.resize(end, 0);
        }
        buf[offset..end].copy_from_slice(bytes);
    }

    #[test]
    fn a_set_member_inside_an_unlocked_volume_is_named_not_called_unknown() {
        let pvs = [
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ];
        let text = atlas_lvm::testing::text(1, pvs, 2, 1);
        let pv = atlas_lvm::testing::pv(pvs[0], &text, 2 << 20, 0);
        let error = mount_inside_luks(Arc::new(MemSource::new(pv)))
            .err()
            .expect("a physical volume does not mount");
        let message = error.to_string();
        assert!(
            message.contains("LVM set") && message.contains("LUKS volume"),
            "{message}"
        );
    }

    fn fat_fixture() -> Vec<u8> {
        fixture(&[(11, &[0x00, 0x02]), (54, b"FAT"), (510, &[0x55, 0xAA])])
    }

    /// Smallest buffer per content, and the probe that must claim it.
    fn fixtures() -> Vec<(Content, &'static str, Vec<u8>)> {
        vec![
            (Content::Apfs, "apfs", fixture(&[(32, b"NXSB")])),
            (
                Content::HfsPlus,
                "hfs-plus",
                fixture(&[(1024, b"H+"), (1026, &[0, 4])]),
            ),
            (
                Content::Hfsx,
                "hfs-plus",
                fixture(&[(1024, b"HX"), (1026, &[0, 5])]),
            ),
            (
                Content::HfsWrapped,
                "hfs-wrapped",
                fixture(&[(1024, b"BD"), (1148, b"H+")]),
            ),
            (Content::Hfs, "hfs", fixture(&[(1024, b"BD")])),
            (Content::Mfs, "mfs", fixture(&[(1024, &[0xD2, 0xD7])])),
            (
                Content::CoreStorage,
                "core-storage",
                fixture(&[(8, &[1, 0, 0x10, 0]), (88, b"CS")]),
            ),
            (
                Content::BitLocker,
                "bitlocker",
                fixture(&[(3, b"-FVE-FS-")]),
            ),
            (Content::Ntfs, "ntfs", fixture(&[(3, b"NTFS    ")])),
            (Content::ExFat, "exfat", fixture(&[(3, b"EXFAT   ")])),
            (Content::Fat, "fat", fat_fixture()),
            (Content::Ext, "ext", fixture(&[(1080, &[0x53, 0xEF])])),
            (Content::Xfs, "xfs", fixture(&[(0, b"XFSB")])),
            (
                Content::F2fs,
                "f2fs",
                fixture(&[(1024, &[0x10, 0x20, 0xF5, 0xF2])]),
            ),
            (Content::Btrfs, "btrfs", fixture(&[(0x10040, b"_BHRfS_M")])),
            (
                Content::Luks,
                "luks",
                fixture(&[(0, b"LUKS\xba\xbe"), (6, &[0, 2])]),
            ),
            (Content::Udf, "udf", fixture(&[(32769, b"NSR02")])),
            (Content::Iso9660, "iso9660", fixture(&[(32769, b"CD001")])),
            (
                Content::Cramfs,
                "cramfs",
                fixture(&[(0, &[0x45, 0x3d, 0xcd, 0x28]), (16, b"Compressed ROMFS")]),
            ),
            (
                Content::Erofs,
                "erofs",
                fixture(&[(1024, &[0xe2, 0xe1, 0xf5, 0xe0])]),
            ),
            (
                Content::Squashfs,
                "squashfs",
                fixture(&[(0, b"hsqs"), (28, &[4, 0])]),
            ),
            (
                Content::Littlefs,
                "littlefs",
                fixture(&[(4, &[0xf0, 0x0f, 0xff, 0xf7]), (8, b"littlefs")]),
            ),
            (Content::Amiga, "amiga", fixture(&[(0, b"DOS\x03")])),
        ]
    }

    #[test]
    fn one_fixture_per_content() {
        for (content, name, buf) in fixtures() {
            assert_eq!(probe_bytes(&buf, buf.len() as u64), content, "{name}");
            let probe = PROBES.iter().find(|p| p.name == name).unwrap();
            assert_eq!((probe.check)(&buf, 0), Some(content), "{name}");
        }
    }

    #[test]
    fn every_probe_has_a_fixture_and_a_unique_name() {
        for probe in PROBES {
            assert!(fixtures().iter().any(|(_, n, _)| *n == probe.name));
            assert_eq!(PROBES.iter().filter(|p| p.name == probe.name).count(), 1);
        }
    }

    #[test]
    fn too_short_buffers_return_none() {
        for (_, name, buf) in fixtures() {
            let probe = PROBES.iter().find(|p| p.name == name).unwrap();
            let short = &buf[..buf.len() - 1];
            assert_eq!((probe.check)(short, 0), None, "{name}");
            assert_eq!((probe.check)(&[], 0), None, "{name}");
        }
    }

    #[test]
    fn near_misses_do_not_match() {
        // HFS+ and HFSX with the other's version.
        let buf = fixture(&[(1024, b"H+"), (1026, &[0, 5])]);
        assert_eq!(check_hfs_plus(&buf, 0), None);
        let buf = fixture(&[(1024, b"HX"), (1026, &[0, 4])]);
        assert_eq!(check_hfs_plus(&buf, 0), None);
        // A wrapper without the embedded signature is plain HFS.
        let buf = fixture(&[(1024, b"BD"), (1148, b"XX")]);
        assert_eq!(probe_bytes(&buf, 0), Content::Hfs);
        // "CS" alone is not Core Storage.
        assert_eq!(check_core_storage(&fixture(&[(88, b"CS")]), 0), None);
        // FAT: bad bytes per sector, missing boot signature, no label.
        let mut buf = fat_fixture();
        put(&mut buf, 11, &[0x01, 0x02]);
        assert_eq!(check_fat(&buf, 0), None);
        let mut buf = fat_fixture();
        put(&mut buf, 510, &[0, 0]);
        assert_eq!(check_fat(&buf, 0), None);
        let mut buf = fat_fixture();
        put(&mut buf, 54, b"   ");
        assert_eq!(check_fat(&buf, 0), None);
        // LUKS: version 3 and a secondary-header signature are not volumes.
        assert_eq!(
            check_luks(&fixture(&[(0, b"LUKS\xba\xbe"), (6, &[0, 3])]), 0),
            None
        );
        assert_eq!(
            check_luks(&fixture(&[(0, b"SKUL\xba\xbe"), (6, &[0, 2])]), 0),
            None
        );
        assert_eq!(check_luks(&fixture(&[(0, b"LUKS\xba\xbe")]), 0), None);
        // BitLocker: `MSWIN4.1` alone is a plain FAT boot sector; with the FVE
        // GUID (at 160 or at 424) it is BitLocker To Go, which wins over a FAT label.
        let guid = [
            0x3b, 0xd6, 0x67, 0x49, 0x29, 0x2e, 0xd8, 0x4a, 0x83, 0x99, 0xf6, 0xa3, 0x39, 0xe3,
            0xd0, 0x01,
        ];
        assert_eq!(check_bitlocker(&fixture(&[(3, b"MSWIN4.1")]), 0), None);
        assert_eq!(check_bitlocker(&fixture(&[(3, b"-FVE-FS")]), 0), None);
        for at in [160, 424] {
            let mut buf = fixture(&[(3, b"MSWIN4.1"), (11, &[0x00, 0x02]), (82, b"FAT32   ")]);
            put(&mut buf, 510, &[0x55, 0xAA]);
            put(&mut buf, at, &guid);
            assert_eq!(probe_bytes(&buf, 0), Content::BitLocker);
        }
        // UDF: the descriptor is only BEA01.
        assert_eq!(check_udf(&fixture(&[(32769, b"BEA01")]), 0), None);
    }

    #[test]
    fn fat32_label_and_other_sector_sizes() {
        let buf = fixture(&[(11, &[0x00, 0x02]), (82, b"FAT32   "), (510, &[0x55, 0xAA])]);
        assert_eq!(check_fat(&buf, 0), Some(Content::Fat));
        for sector in [[0x00, 0x04], [0x00, 0x08], [0x00, 0x10]] {
            let mut buf = fat_fixture();
            put(&mut buf, 11, &sector);
            assert_eq!(check_fat(&buf, 0), Some(Content::Fat));
        }
    }

    #[test]
    fn udf_descriptor_can_be_any_of_the_first_eight() {
        for k in 0..8usize {
            let at = 32768 + k * 2048 + 1;
            assert_eq!(
                probe_bytes(&fixture(&[(at, b"NSR03")]), 0),
                Content::Udf,
                "k={k}"
            );
        }
        assert_eq!(
            probe_bytes(&fixture(&[(32768 + 8 * 2048 + 1, b"NSR03")]), 0),
            Content::Unknown
        );
    }

    #[test]
    fn udf_beats_iso9660() {
        let buf = fixture(&[(32769, b"CD001"), (32768 + 2048 * 2 + 1, b"NSR02")]);
        assert_eq!(probe_bytes(&buf, 0), Content::Udf);
    }

    #[test]
    fn hybrid_mac_cd_is_named_for_its_hfs_side() {
        let hfs = fixture(&[(1024, b"BD"), (32769, b"CD001")]);
        assert_eq!(probe_bytes(&hfs, 0), Content::Hfs);
        let hfsplus = fixture(&[(1024, b"H+"), (1026, &[0, 4]), (32769, b"CD001")]);
        assert_eq!(probe_bytes(&hfsplus, 0), Content::HfsPlus);
        let wrapped = fixture(&[(1024, b"BD"), (1148, b"H+"), (32769, b"CD001")]);
        assert_eq!(probe_bytes(&wrapped, 0), Content::HfsWrapped);
    }

    #[test]
    fn empty_and_unknown() {
        assert_eq!(probe_bytes(&[], 0), Content::Empty);
        assert_eq!(
            probe_bytes(&vec![0u8; PROBE_BYTES], 1 << 30),
            Content::Empty
        );
        let noise: Vec<u8> = (0..PROBE_BYTES)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8 | 0x01)
            .collect();
        assert_eq!(probe_bytes(&noise, 0), Content::Unknown);
        // Non-zero but unrecognised.
        assert_eq!(probe_bytes(&[0, 0, 1], 3), Content::Unknown);
    }

    #[test]
    fn format_names() {
        let names = [
            (Content::Apfs, "APFS"),
            (Content::HfsPlus, "HFS+"),
            (Content::Hfsx, "HFSX"),
            (Content::HfsWrapped, "HFS+"),
            (Content::Hfs, "HFS"),
            (Content::Mfs, "MFS"),
            (Content::CoreStorage, "Core Storage"),
            (Content::Ntfs, "NTFS"),
            (Content::ExFat, "exFAT"),
            (Content::Fat, "FAT"),
            (Content::Ext, "ext"),
            (Content::Xfs, "XFS"),
            (Content::F2fs, "F2FS"),
            (Content::Btrfs, "Btrfs"),
            (Content::Luks, "LUKS"),
            (Content::BitLocker, "BitLocker"),
            (Content::Udf, "UDF"),
            (Content::Iso9660, "ISO 9660"),
            (Content::Cramfs, "cramfs"),
            (Content::Erofs, "EROFS"),
            (Content::Squashfs, "SquashFS"),
            (Content::Littlefs, "littlefs"),
            (Content::Amiga, "Amiga FFS/OFS"),
            (Content::Empty, "Empty"),
            (Content::Unknown, "Unknown"),
        ];
        for (content, name) in names {
            assert_eq!(content.format_name(), name);
        }
    }

    #[test]
    fn probe_reads_a_source_smaller_than_the_probe_buffer() {
        let mut bytes = vec![0u8; 4096];
        bytes[1024..1026].copy_from_slice(b"H+");
        bytes[1026..1028].copy_from_slice(&[0, 4]);
        let source = MemSource::new(bytes);
        assert_eq!(probe(&source).unwrap(), Content::HfsPlus);
    }

    #[test]
    fn probe_reads_only_the_first_probe_bytes() {
        let mut bytes = vec![0u8; PROBE_BYTES * 2];
        bytes[PROBE_BYTES + 32..PROBE_BYTES + 36].copy_from_slice(b"NXSB");
        assert_eq!(probe(&MemSource::new(bytes)).unwrap(), Content::Empty);
    }

    #[test]
    fn probe_of_an_empty_source_is_empty() {
        assert_eq!(probe(&MemSource::new(Vec::new())).unwrap(), Content::Empty);
    }

    struct Failing;

    impl BlockSource for Failing {
        fn len(&self) -> u64 {
            4096
        }
        fn sector_size(&self) -> u32 {
            512
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
            Err(Error::io(
                IoContext::Read {
                    offset,
                    len: buf.len() as u64,
                },
                std::io::Error::other("boom"),
            ))
        }
    }

    #[test]
    fn probe_passes_io_errors_through() {
        assert!(matches!(probe(&Failing), Err(Error::Io { .. })));
    }

    /// A locked volume whose decrypted bytes are these.
    struct Holds(Arc<dyn BlockSource>);

    impl LockedVolume for Holds {
        fn hint(&self) -> Option<String> {
            None
        }

        fn unlock(&self, _: &str) -> Result<Arc<dyn FileSystem>> {
            Err(Error::WrongPassword)
        }

        fn unlock_payload(&self, _: &str) -> Option<Result<Arc<dyn BlockSource>>> {
            Some(Ok(Arc::clone(&self.0)))
        }
    }

    #[test]
    fn an_unlocked_volume_keeps_what_a_second_device_will_need() {
        // A device of a Btrfs volume of two is a member; one on its own is a volume.
        let member = unlock(
            &Holds(atlas_btrfs::test_image::multi("raid1", 1)),
            "",
            "LUKS",
        )
        .unwrap();
        assert!(matches!(member, Unlocked::Member(member, _)
            if member.kind() == crate::layer::LayerKind::Btrfs));
        let alone = unlock(&Holds(atlas_btrfs::test_image::load("tiny")), "", "LUKS").unwrap();
        assert!(matches!(alone, Unlocked::Volume(_)));
        // XFS with a realtime section keeps its decrypted bytes and the section's size.
        let (data, _) = atlas_xfs::test_image::realtime_images();
        let opened = unlock(&Holds(data), "", "BitLocker").unwrap();
        assert!(matches!(opened, Unlocked::Realtime { bytes, .. } if bytes > 0));
        // Data no reader knows, and an ext journal device, keep their bytes to be picked.
        for data in [vec![0u8; 1 << 16], vec![0x5A; 1 << 16]] {
            let opened = unlock(&Holds(Arc::new(MemSource::new(data))), "", "VeraCrypt").unwrap();
            assert!(matches!(opened, Unlocked::Raw { journal: None, .. }));
        }
        let journal = Arc::new(MemSource::new(atlas_ext::test_image::fixture("xjj")));
        let opened = unlock(&Holds(journal), "", "LUKS").unwrap();
        assert!(matches!(
            opened,
            Unlocked::Raw {
                journal: Some(_),
                ..
            }
        ));
    }
}
