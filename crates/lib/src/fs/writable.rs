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
//! [`open_image_writable`] makes the target for a raw disk image, a fixed VHD or a raw UDIF DMG. A writable
//! target must not be wrapped in a read cache (it would hide the writes).
//!
//! Formats with no writer, and writable formats in a shape the writer
//! refuses (an HFS wrapper, a volume that needs First Aid), fail with
//! [`Error::ReadOnly`] and a reason for the user.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, Weak};

/// Mounts a volume of one format for writing. The offset is what
/// [`mount_writable`] was given.
type OpenWritable = fn(Arc<dyn BlockTarget>, i32) -> Result<Arc<dyn FileSystem>>;

/// One format that has a writer.
pub struct WriterRow {
    /// The name the mounted volume gives its format, which Settings lists.
    pub format: &'static str,
    /// What [`probe`](super::probe) finds on such a volume. Several rows may
    /// share it (the sizes of one format); the first one mounts.
    pub content: Content,
    /// Mounts the volume for writing.
    open_writable: OpenWritable,
    /// What the writer has not been checked against yet, for a person who is
    /// deciding whether to turn writing on. `None` when nothing is owed.
    pub experimental_note: Option<&'static str>,
}

/// Every format with a writer, one row each: a new writer adds its row here
/// and nothing else in this module. NTFS is here from Y3 S5 (Windows' chkdsk
/// and System log accept what the writer makes), APFS from Y3 A7.
pub const WRITERS: &[WriterRow] = &[
    WriterRow {
        format: "HFS",
        content: Content::Hfs,
        open_writable: open_hfs,
        experimental_note: None,
    },
    WriterRow {
        format: "HFS+",
        content: Content::HfsPlus,
        open_writable: open_hfs_plus,
        experimental_note: None,
    },
    WriterRow {
        format: "HFSX",
        content: Content::Hfsx,
        open_writable: open_hfs_plus,
        experimental_note: None,
    },
    WriterRow {
        format: "NTFS",
        content: Content::Ntfs,
        open_writable: open_ntfs,
        experimental_note: None,
    },
    WriterRow {
        format: "APFS",
        content: Content::Apfs,
        open_writable: open_apfs,
        experimental_note: Some("Apple's own check has not run on what this writes"),
    },
    WriterRow {
        format: "Btrfs",
        content: Content::Btrfs,
        open_writable: open_btrfs,
        experimental_note: None,
    },
    // Y4 X3: the Linux kernel mounts what the writer leaves (also after a cut during a write,
    // which its log replays) and xfs_repair -n accepts it. Only version 5 volumes without
    // quotas, a realtime section or an external log are opened; the others stay read-only.
    WriterRow {
        format: "XFS",
        content: Content::Xfs,
        open_writable: open_xfs,
        experimental_note: None,
    },
    // Y4 X6: the Linux kernel mounts what the writer leaves read-write and fsck.f2fs accepts it,
    // also after a write cut off at any point (the checkpoint pack is the commit). Y4 X8: files in
    // a folder that compresses are written as the kernel does (LZO, LZ4, zstd, LZO-RLE clusters).
    // Y4 X9: names in casefold folders are hashed and compared by their fold, as the kernel does.
    // Volumes the kernel did not unmount, casefold folders of another Unicode table, encrypted and
    // released-compressed files, and several segments per section, zoned or several devices stay
    // read-only.
    WriterRow {
        format: "F2FS",
        content: Content::F2fs,
        open_writable: open_f2fs,
        experimental_note: None,
    },
    // Y4 E5: e2fsck and the Linux kernel accept what the writer leaves on the test images (also
    // after a write cut off at any point); the volumes of real disks are still to be tried.
    WriterRow {
        format: "ext",
        content: Content::Ext,
        open_writable: open_ext,
        experimental_note: Some(
            "Linux's e2fsck has been run on test images only, not on real disks",
        ),
    },
    // Y4 X4, X7: UDF 1.02 to 2.60 on rewritable media and images, sparable (CD-RW, DVD-RW) images
    // included, written a whole packet at a time. Write-once (VAT) volumes, strategy 4096 and a volume another system left open stay read-only here.
    WriterRow {
        format: "UDF",
        content: Content::Udf,
        open_writable: open_udf,
        experimental_note: Some(
            "A power cut while a file is being renamed or moved can leave it under both names. The next change to the volume keeps one of them; to choose, delete the other name first",
        ),
    },
    // Y4 F2: fsck.fat and Windows' chkdsk accept what the writer leaves on mkfs.fat images and on
    // Windows-made volumes, also after a write cut off at any point (the leftovers a cut makes
    // are put right by the checkers' own repair). The probe finds one content for the three sizes;
    // the first row mounts.
    WriterRow {
        format: "FAT12",
        content: Content::Fat,
        open_writable: open_fat,
        experimental_note: None,
    },
    WriterRow {
        format: "FAT16",
        content: Content::Fat,
        open_writable: open_fat,
        experimental_note: None,
    },
    WriterRow {
        format: "FAT32",
        content: Content::Fat,
        open_writable: open_fat,
        experimental_note: None,
    },
    // Y4 B6: littlefs-python (the reference implementation) mounts, reads and walks what the writer
    // leaves, also after a write cut off at any point. Every pair is written whole to its older
    // block, so a cut leaves the old pair or the new one.
    WriterRow {
        format: "littlefs",
        content: Content::Littlefs,
        open_writable: open_littlefs,
        experimental_note: Some(
            "littlefs-python has read the images of the test volumes, not those of real devices",
        ),
    },
    // Y4 B6: xdftool's `fsck`, `unpack` and fstool read what the writer leaves, also after a write
    // cut off at any point (a leaked block at worst, put right by the next writable mount). The
    // volume reports `AFFS` for fast file system volumes and `OFS` for the old ones. Hard links,
    // directory caches (DOS\4, DOS\5) and blocks over 512 bytes are refused (Julian, 2026-12-13).
    WriterRow {
        format: "AFFS",
        content: Content::Amiga,
        open_writable: open_amiga,
        experimental_note: Some(
            "xdftool has read the images of the test volumes, not those of a real Amiga",
        ),
    },
    WriterRow {
        format: "OFS",
        content: Content::Amiga,
        open_writable: open_amiga,
        experimental_note: Some(
            "xdftool has read the images of the test volumes, not those of a real Amiga",
        ),
    },
    // Y4 F3: fsck.exfat and Windows' chkdsk (after chkdsk /f for a cut) accept what the writer
    // leaves, on mkfs.exfat images and on Windows-made volumes.
    WriterRow {
        format: "exFAT",
        content: Content::ExFat,
        open_writable: open_exfat,
        experimental_note: None,
    },
];

fn open_hfs(target: Arc<dyn BlockTarget>, utc_offset_secs: i32) -> Result<Arc<dyn FileSystem>> {
    let mut opts = hfs::write::WriteOptions::new(utc_offset_secs);
    opts.repair = crate::fs::repair::journal();
    Ok(Arc::new(hfs::write::mount_writable(target, opts)?))
}

fn open_hfs_plus(
    target: Arc<dyn BlockTarget>,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let mut opts = hfsplus::write::WriteOptions::new(utc_offset_secs);
    opts.repair = crate::fs::repair::journal();
    Ok(Arc::new(hfsplus::write::mount_writable(target, opts)?))
}

/// The NTFS writer's options, with the journal that lets it repair ([`crate::fs::repair`]).
fn ntfs_options(opts: atlas_ntfs::write::WriteOptions) -> atlas_ntfs::write::WriteOptions {
    match crate::fs::repair::journal() {
        Some(journal) => opts.with_repair(journal),
        None => opts,
    }
}

fn open_ntfs(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    let opts = ntfs_options(atlas_ntfs::write::WriteOptions::default());
    let fs = atlas_ntfs::write::mount_writable(target, opts)?;
    crate::fs::efs::attach_write(&fs);
    Ok(Arc::new(fs))
}

fn open_fat(target: Arc<dyn BlockTarget>, utc_offset_secs: i32) -> Result<Arc<dyn FileSystem>> {
    let opts = fat_options(atlas_fat::write::WriteOptions::new(utc_offset_secs));
    Ok(Arc::new(atlas_fat::write::mount_writable(target, opts)?))
}

/// The FAT writer's options, with the journal that lets it repair ([`crate::fs::repair`]).
fn fat_options(opts: atlas_fat::write::WriteOptions) -> atlas_fat::write::WriteOptions {
    match crate::fs::repair::journal() {
        Some(journal) => opts.with_repair(journal),
        None => opts,
    }
}

fn open_exfat(target: Arc<dyn BlockTarget>, utc_offset_secs: i32) -> Result<Arc<dyn FileSystem>> {
    let opts = exfat_options(atlas_exfat::write::WriteOptions::new(utc_offset_secs));
    Ok(Arc::new(atlas_exfat::write::mount_writable(target, opts)?))
}

/// The exFAT writer's options, with the journal that lets it repair ([`crate::fs::repair`]).
fn exfat_options(opts: atlas_exfat::write::WriteOptions) -> atlas_exfat::write::WriteOptions {
    match crate::fs::repair::journal() {
        Some(journal) => opts.with_repair(journal),
        None => opts,
    }
}

fn open_btrfs(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    Ok(Arc::new(crate::fs::btrfs::mount_writable(target)?))
}

fn open_littlefs(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    Ok(Arc::new(crate::fs::littlefs::mount_writable(target)?))
}

fn open_amiga(target: Arc<dyn BlockTarget>, utc_offset_secs: i32) -> Result<Arc<dyn FileSystem>> {
    // An Amiga volume keeps local time: the writer stamps the host's clock east of UTC.
    let opts = crate::fs::affs::MountOptions {
        utc_offset_secs,
        ..Default::default()
    };
    Ok(Arc::new(crate::fs::affs::mount_writable_with(
        target, opts,
    )?))
}

fn open_ext(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    let opts = ext_options(atlas_ext::WriteOptions::default());
    Ok(Arc::new(atlas_ext::mount_writable(target, opts)?))
}

/// The ext writer's options, with the journal that lets it repair ([`crate::fs::repair`]).
fn ext_options(opts: atlas_ext::WriteOptions) -> atlas_ext::WriteOptions {
    match crate::fs::repair::journal() {
        Some(journal) => opts.with_repair(journal),
        None => opts,
    }
}

/// [`mount_writable`] for an ext volume whose journal is on a device of its own, `journal`,
/// which is written too: the same writer, over both. Refuses a device that is not this volume's.
pub fn mount_ext_writable_with_journal(
    target: Arc<dyn BlockTarget>,
    journal: Arc<dyn BlockTarget>,
) -> Result<Arc<dyn FileSystem>> {
    let opts = ext_options(atlas_ext::WriteOptions::default());
    Ok(Arc::new(atlas_ext::mount_writable_with_journal(
        target, journal, opts,
    )?))
}

fn open_udf(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    Ok(Arc::new(atlas_udf::mount_writable(target)?))
}

fn open_f2fs(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    let opts = f2fs_options(atlas_f2fs::WriteOptions::default());
    Ok(Arc::new(atlas_f2fs::mount_writable_with(target, opts)?))
}

/// The F2FS writer's options, with the journal that lets it repair ([`crate::fs::repair`]).
fn f2fs_options(opts: atlas_f2fs::WriteOptions) -> atlas_f2fs::WriteOptions {
    match crate::fs::repair::journal() {
        Some(journal) => opts.with_repair(journal),
        None => opts,
    }
}

fn open_xfs(target: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    let opts = xfs_options(atlas_xfs::WriteOptions::default());
    Ok(Arc::new(atlas_xfs::mount_writable(target, opts)?))
}

/// The XFS writer's options, with the journal that lets it repair ([`crate::fs::repair`]).
fn xfs_options(opts: atlas_xfs::WriteOptions) -> atlas_xfs::WriteOptions {
    match crate::fs::repair::journal() {
        Some(journal) => opts.with_repair(journal),
        None => opts,
    }
}

/// An APFS container has one writer for all its volumes, so one volume cannot
/// be opened this way.
fn open_apfs(_: Arc<dyn BlockTarget>, _: i32) -> Result<Arc<dyn FileSystem>> {
    Err(Error::ReadOnly {
        reason:
            "an APFS container is opened with mount_apfs_writable, one writer for all its volumes"
                .into(),
    })
}

#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)] // `at` is below WRITERS.len(), the array's length
const FORMAT_NAMES: [&str; WRITERS.len()] = {
    let mut names = [""; WRITERS.len()];
    let mut at = 0;
    while at < WRITERS.len() {
        names[at] = WRITERS[at].format;
        at += 1;
    }
    names
};

/// The volume formats that have a writer, by the names the mounted volumes
/// give them (the rows of [`WRITERS`]). The Experimental setting lists these.
#[must_use]
pub fn writable_formats() -> &'static [&'static str] {
    &FORMAT_NAMES
}

/// True when a row of [`WRITERS`] writes what the probe calls `content`. The
/// device write guard asks this of a data partition's content (Y4 F5).
#[must_use]
pub fn has_writer(content: Content) -> bool {
    WRITERS.iter().any(|row| row.content == content)
}

pub use atlas_apfs::{ApfsWrite, WriteVolume as ApfsWriteVolume};

/// Opens the APFS container in `target` for writing: one writer for every volume in it
/// (`y3-apfs-write.md` section 2). Volumes come from [`ApfsWrite::volume`]. Nothing is written
/// by the mount. A container that must stay read-only is [`Error::ReadOnly`] with the reason.
pub fn mount_apfs_writable(target: Arc<dyn BlockTarget>) -> Result<ApfsWrite> {
    atlas_apfs::mount_writable(target, atlas_apfs::WriteOptions::default())
}

/// Which volume of an APFS container a sidebar entry named `label` is. The sidebar carries the
/// volume's name (or, for a volume with no name, the partition's), so the match is by name;
/// two volumes with one name cannot be told apart and none is chosen
/// ([`Error::ReadOnly`] with the reason), because writing the wrong one is the worst outcome.
pub fn apfs_pick_volume(volumes: &[ApfsWriteVolume], label: &str) -> Result<usize> {
    let label = label.trim();
    let named: Vec<usize> = volumes
        .iter()
        .enumerate()
        .filter(|(_, v)| v.name.trim() == label)
        .map(|(i, _)| i)
        .collect();
    let candidates = if named.is_empty() {
        volumes
            .iter()
            .enumerate()
            .filter(|(_, v)| v.name.trim().is_empty())
            .map(|(i, _)| i)
            .collect()
    } else {
        named
    };
    match candidates.as_slice() {
        [one] => Ok(*one),
        [] => Err(Error::ReadOnly {
            reason: "this volume is not in the container any more".into(),
        }),
        _ => Err(Error::ReadOnly {
            reason: "two volumes of this container have the same name: rename one on a Mac".into(),
        }),
    }
}

/// What the writer says about the APFS container in `source` and each volume (in the order of
/// [`ApfsWrite::volumes`]), by reading only. For the question before writing is enabled.
pub fn apfs_write_check(
    source: Arc<dyn crate::io::block::BlockSource>,
) -> Result<Vec<ApfsWriteVolume>> {
    atlas_apfs::write_check(source)
}

/// A view of a source that refuses every write, to run the Btrfs writer's own refusals
/// without any chance of a write.
struct NoWrites(Arc<dyn crate::io::block::BlockSource>);

impl crate::io::block::BlockSource for NoWrites {
    fn len(&self) -> u64 {
        self.0.len()
    }
    fn sector_size(&self) -> u32 {
        self.0.sector_size()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.0.read_at(offset, buf)
    }
}

impl BlockTarget for NoWrites {
    fn write_at(&self, _: u64, _: &[u8]) -> Result<()> {
        Err(Error::ReadOnly {
            reason: "this view only reads".into(),
        })
    }
    fn flush(&self) -> Result<()> {
        Ok(())
    }
}

/// Why the Btrfs volume in `source` cannot be written (the writer's own refusals: quotas,
/// mixed block groups, no skinny metadata, the free space cache v1, a seeding volume and the
/// rest), by reading only. `Ok` when writing can be turned on.
pub fn btrfs_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    crate::fs::btrfs::mount_writable(Arc::new(NoWrites(source))).map(|_| ())
}

/// Why the Amiga volume in `source` cannot be written (a directory cache, blocks of more than 512
/// bytes, hard links, a damaged volume), by reading only. `Ok` when writing can be turned on.
pub fn affs_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    crate::fs::affs::write_check(source)
}

/// One logical volume of a Core Storage physical volume, as the question before writing is
/// turned on sees it (Y4 C4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreStorageWriteVolume {
    /// The logical volume's name.
    pub name: String,
    /// True when a passphrase or recovery key is needed to read or write it.
    pub encrypted: bool,
    /// Why it cannot be written, or `None` when it can (once unlocked): its map has holes
    /// (writes never map new space), reaches into the format's own metadata or overlaps another
    /// volume, or it is a kind this reader does not open.
    pub refusal: Option<String>,
}

/// The index of the logical volume called `label` in `volumes` (from [`corestorage_write_check`]),
/// the way [`apfs_pick_volume`] picks an APFS volume: by name, or the one unnamed volume.
pub fn corestorage_pick_volume(volumes: &[CoreStorageWriteVolume], label: &str) -> Result<usize> {
    let label = label.trim();
    let named: Vec<usize> = volumes
        .iter()
        .enumerate()
        .filter(|(_, v)| v.name.trim() == label)
        .map(|(i, _)| i)
        .collect();
    let candidates: Vec<usize> = if !named.is_empty() {
        named
    } else if volumes.len() == 1 {
        // The row took the file system's own name when it unlocked, which may differ from the
        // logical volume's: a physical volume with one volume has nothing to pick between.
        vec![0]
    } else {
        volumes
            .iter()
            .enumerate()
            .filter(|(_, v)| v.name.trim().is_empty())
            .map(|(i, _)| i)
            .collect()
    };
    match candidates.as_slice() {
        [one] => Ok(*one),
        [] => Err(Error::ReadOnly {
            reason: "this volume is not in the physical volume any more".into(),
        }),
        _ => Err(Error::ReadOnly {
            reason: "two volumes of this disk have the same name".into(),
        }),
    }
}

/// The decrypted bytes of logical volume `index` of the Core Storage physical volume in `source`,
/// for reading, when `secret` opens it (the read view a volume under write returns to when writing is
/// turned off, and the proof of the secret before anything is opened for writing).
pub fn corestorage_unlock_source(
    source: Arc<dyn crate::io::block::BlockSource>,
    index: usize,
    secret: Option<&str>,
) -> Result<Arc<dyn crate::io::block::BlockSource>> {
    let cs = atlas_corestorage::open(source)?;
    let volume = cs.volumes().get(index).ok_or_else(|| Error::ReadOnly {
        reason: "this volume is not in the physical volume any more".into(),
    })?;
    let lv = match volume.kind() {
        atlas_corestorage::VolumeKind::Encrypted => {
            volume.unlock(secret.ok_or(Error::WrongPassword)?)?
        }
        _ => volume.open_plain()?,
    };
    Ok(Arc::new(lv))
}

/// What can be written in the Core Storage physical volume in `source` ("Mac OS Extended
/// (Journaled, Encrypted)" and FileVault 2 volumes), one entry per logical volume in the order
/// the volume lists them, by reading only.
pub fn corestorage_write_check(
    source: Arc<dyn crate::io::block::BlockSource>,
) -> Result<Vec<CoreStorageWriteVolume>> {
    let cs = atlas_corestorage::open_writable(Arc::new(NoWrites(source)))?;
    Ok(cs
        .volumes()
        .iter()
        .map(|v| CoreStorageWriteVolume {
            name: v.name().to_owned(),
            encrypted: v.kind() == &atlas_corestorage::VolumeKind::Encrypted,
            refusal: v.write_refusal(),
        })
        .collect())
}

/// Opens logical volume `index` of the Core Storage physical volume in `target` for writing:
/// its bytes, decrypted as they are read and encrypted as they are written, as a target the HFS+
/// writer runs on unchanged. `secret` is the passphrase or recovery key of an encrypted volume
/// (`None` for a plain one). Nothing is written. [`Error::WrongPassword`] for a secret that
/// opens nothing, [`Error::ReadOnly`] with a reason when the volume must not be written (see
/// [`CoreStorageWriteVolume::refusal`]).
pub fn unlock_corestorage_writable(
    target: Arc<dyn BlockTarget>,
    index: usize,
    secret: Option<&str>,
) -> Result<Arc<dyn BlockTarget>> {
    let cs = atlas_corestorage::open_writable(target)?;
    let volume = cs.volumes().get(index).ok_or_else(|| Error::ReadOnly {
        reason: "this volume is not in the physical volume any more".into(),
    })?;
    let lv = match volume.kind() {
        atlas_corestorage::VolumeKind::Encrypted => {
            volume.unlock_writable(secret.ok_or(Error::WrongPassword)?)?
        }
        _ => volume.open_plain_writable()?,
    };
    Ok(Arc::new(lv))
}

/// Mounts the HFS+ volume inside logical volume `index` of the Core Storage physical volume in
/// `target` for writing: [`unlock_corestorage_writable`], then the HFS+ writer on the decrypted
/// target. A logical volume that holds anything else is [`Error::ReadOnly`]. Nothing is written
/// by the mount.
pub fn mount_corestorage_writable(
    target: Arc<dyn BlockTarget>,
    index: usize,
    secret: Option<&str>,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let inner = unlock_corestorage_writable(target, index, secret)?;
    let content = crate::fs::probe::probe(&*inner)?;
    match content {
        Content::HfsPlus | Content::Hfsx => mount_writable(inner, content, utc_offset_secs),
        other => Err(Error::ReadOnly {
            reason: format!(
                "writing to {} inside Core Storage is not supported",
                other.format_name()
            )
            .into(),
        }),
    }
}
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::fs::probe::Content;
use crate::fs::{FileSystem, hfs, hfsplus};
use crate::image::{self, ImageFormat};
use crate::io::block::{BlockSource, BlockTarget, WritableSlice};
use crate::io::file::{FileSource, FileTarget};

/// A BitLocker volume unlocked for writing (Y3 F4): the decrypted volume as a
/// writable target, and what BitLocker keeps in it.
pub struct UnlockedWritable {
    /// The decrypted volume. Writes are encrypted with the volume key;
    /// a write into [`UnlockedWritable::reserved`] is refused and fails the
    /// target.
    pub target: Arc<dyn BlockTarget>,
    /// Byte ranges of the decrypted volume that BitLocker owns (its three
    /// metadata blocks and the stored copy of the first sectors). The file
    /// system inside must have them marked used: for NTFS, mount it over
    /// `target` and call `Ntfs::check_writable_under_bitlocker(&reserved)`
    /// instead of `check_writable` (it accepts the all-`0x57` backup boot
    /// sector BitLocker leaves and checks the reserved space), and refuse
    /// writing when it fails.
    pub reserved: Vec<std::ops::Range<u64>>,
}

/// Unlocks the BitLocker volume in `target` with a password or a recovery
/// password and returns it writable.
///
/// Nothing is written. [`Error::ReadOnly`] (with a reason for the user) when
/// the volume must stay read-only: not fully encrypted (a conversion is in
/// progress or paused), or a layout this writer does not know.
/// [`Error::WrongPassword`] for a secret that opens nothing. The caller has
/// already passed the helper's guard for the device or the image's
/// `image_write_check`: a volume that is not writable there never gets a
/// target.
pub fn unlock_bitlocker_writable(
    target: Arc<dyn BlockTarget>,
    secret: &str,
) -> Result<UnlockedWritable> {
    unlock_bitlocker_writable_with_limits(
        target,
        secret,
        crate::crypt::bitlocker::Limits::default(),
    )
}

/// [`unlock_bitlocker_writable`] with other key-stretch [`Limits`](crate::crypt::bitlocker::Limits)
/// (a test volume stretches 16 rounds, Windows 1,048,576).
pub fn unlock_bitlocker_writable_with_limits(
    target: Arc<dyn BlockTarget>,
    secret: &str,
    limits: crate::crypt::bitlocker::Limits,
) -> Result<UnlockedWritable> {
    let volume = crate::crypt::bitlocker::open_writable_with_limits(target, limits)?;
    // The ranges from the header the volume is read with: one that does not say its sector
    // size (To Go on exFAT) is resolved at unlock.
    let (target, reserved) = volume.unlock_target_with_ranges(secret)?;
    Ok(UnlockedWritable { target, reserved })
}

/// Mounts the NTFS volume inside an unlocked BitLocker volume for writing:
/// the writer's preflight runs under BitLocker (the all-`0x57` backup boot
/// sector is accepted and BitLocker's reserved space must be in use).
/// Writes go through the encrypting target. Nothing is written by the mount.
pub fn mount_bitlocker_writable(unlocked: UnlockedWritable) -> Result<Arc<dyn FileSystem>> {
    let opts = atlas_ntfs::write::WriteOptions {
        under_bitlocker: Some(unlocked.reserved),
        ..atlas_ntfs::write::WriteOptions::default()
    };
    let fs = atlas_ntfs::write::mount_writable(unlocked.target, ntfs_options(opts))?;
    crate::fs::efs::attach_write(&fs);
    Ok(Arc::new(fs))
}

/// [`mount_bitlocker_writable`] for the volume inside BitLocker that `content` names: NTFS, or the FAT
/// or exFAT that BitLocker To Go encrypts on a removable drive. BitLocker's reserved ranges must be in
/// use in the file system inside (Windows chains them in the FAT or marks them in the bitmap, with no
/// file owning them); the FAT and exFAT writers refuse a volume where one is free, never allocate
/// them, and do not call them lost in `check`. `utc_offset_secs` is as for [`mount_writable`].
pub fn mount_bitlocker_writable_as(
    unlocked: UnlockedWritable,
    content: Content,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    match content {
        Content::Ntfs => mount_bitlocker_writable(unlocked),
        Content::Fat => {
            let opts = fat_options(
                atlas_fat::write::WriteOptions::new(utc_offset_secs)
                    .under_bitlocker(unlocked.reserved),
            );
            Ok(Arc::new(atlas_fat::write::mount_writable(
                unlocked.target,
                opts,
            )?))
        }
        Content::ExFat => {
            let opts = exfat_options(
                atlas_exfat::write::WriteOptions::new(utc_offset_secs)
                    .under_bitlocker(unlocked.reserved),
            );
            Ok(Arc::new(atlas_exfat::write::mount_writable(
                unlocked.target,
                opts,
            )?))
        }
        other => Err(Error::ReadOnly {
            reason: format!(
                "writing to {} volumes inside BitLocker is not supported",
                other.format_name()
            )
            .into(),
        }),
    }
}

/// Why the LUKS volume in `source` must not be written even once unlocked (its payload would
/// overlap the header or key slots), or `None` when it may be, by reading only. A volume the
/// reader cannot open (integrity, re-encryption, another cipher) is the open's error.
pub fn luks_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<Option<String>> {
    Ok(crate::crypt::luks::open_writable(Arc::new(NoWrites(source)))?.write_refusal())
}

/// Unlocks the LUKS1 or LUKS2 volume in `target` with `password` and returns its payload as a
/// target that encrypts what is written to it (Y4 C5). Only the payload is ever written, never
/// the header or a key slot. Nothing is written by the unlock. [`Error::WrongPassword`] for a
/// password that opens no key slot, [`Error::ReadOnly`] with a reason for a layout that must
/// not be written ([`luks_write_check`]).
pub fn unlock_luks_writable(
    target: Arc<dyn BlockTarget>,
    password: &str,
) -> Result<Arc<dyn BlockTarget>> {
    unlock_luks_writable_with_limits(target, password, crate::crypt::luks::Limits::default())
}

/// [`unlock_luks_writable`] with other key-derivation [`Limits`](crate::crypt::luks::Limits).
pub fn unlock_luks_writable_with_limits(
    target: Arc<dyn BlockTarget>,
    password: &str,
    limits: crate::crypt::luks::Limits,
) -> Result<Arc<dyn BlockTarget>> {
    crate::crypt::luks::open_writable_with_limits(target, limits)?.unlock_target(password)
}

/// Mounts the file system inside the LUKS volume in `target` for writing: [`unlock_luks_writable`],
/// then [`probe`](super::probe::probe) and [`mount_writable`] on the decrypted target, so every
/// format with a writer row writes through the encryption unchanged (FAT, exFAT, ext, NTFS,
/// XFS, Btrfs, HFS+ and the others) and the rest keep their refusal. Nothing is written by the
/// mount.
pub fn mount_luks_writable(
    target: Arc<dyn BlockTarget>,
    password: &str,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let inner = unlock_luks_writable(target, password)?;
    let content = crate::fs::probe::probe(&*inner)?;
    mount_writable(inner, content, utc_offset_secs)
}

/// Mounts the volume in `target` for writing, as what `content` names (from
/// [`probe`](super::probe::probe) on the same bytes).
///
/// `utc_offset_secs` is seconds to add to UTC for local time; classic HFS
/// stores local time (see [`local_utc_offset_secs`]). HFS+ and HFSX store
/// UTC and ignore it. Nothing is written to `target` by the mount.
///
/// A format with no row in [`WRITERS`] fails with [`Error::ReadOnly`], and so
/// does APFS (see [`mount_apfs_writable`]). The writer's own refusals (see its
/// mount) pass through as the same error.
pub fn mount_writable(
    target: Arc<dyn BlockTarget>,
    content: Content,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    if let Some(row) = WRITERS.iter().find(|row| row.content == content) {
        return (row.open_writable)(target, utc_offset_secs);
    }
    match content {
        Content::HfsWrapped => Err(Error::ReadOnly {
            reason: "the volume is inside an HFS wrapper: writing to it is not supported".into(),
        }),
        Content::CoreStorage => Err(Error::ReadOnly {
            reason: "a Core Storage volume is opened with mount_corestorage_writable, one logical volume at a time"
                .into(),
        }),
        Content::Luks => Err(Error::ReadOnly {
            reason: "a LUKS volume is unlocked for writing with mount_luks_writable".into(),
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

/// True for the image formats [`open_image_writable`] can open: raw images,
/// fixed VHDs, qcow2 images, UDIF DMGs (raw chunks in place, compressed or checksummed
/// ones by appending), sparse images and sparse bundles. The app asks this
/// before it opens anything; the open itself can still refuse one image of
/// these formats (a dynamic VHD, a sparse image that needs more than its
/// first band table) with its own reason.
#[must_use]
pub fn image_format_writable(format: ImageFormat) -> bool {
    matches!(
        format,
        ImageFormat::Raw
            | ImageFormat::Vhd
            | ImageFormat::Qcow2
            | ImageFormat::Udif
            | ImageFormat::SparseImage
            | ImageFormat::SparseBundle
    )
}

/// How a UDIF image is written: raw chunks in place, or by appending.
enum UdifMode {
    /// Every chunk raw, no checksum: [`UdifTarget`](image::udif::UdifTarget).
    InPlace,
    /// Anything else the engine can store again: [`UdifWriter`](image::udif::UdifWriter).
    Append(image::udif::Facts),
}

/// The format of the image at `path` as the writers see it: [`image::detect`], except that a
/// file that looks raw but ends in the zeros of a UDIF save that was cut off after the file grew
/// is a UDIF image (a raw writer would destroy it). The zero-tail look reads up to 512 MiB, about
/// 0.4 s for a raw image that ends in free space, so only the write path pays it.
fn write_format(path: &Path) -> Result<ImageFormat> {
    let format = image::detect(path)?;
    if format == ImageFormat::Raw && image::udif::is_udif(&FileSource::open(path)?) {
        return Ok(ImageFormat::Udif);
    }
    Ok(format)
}

/// Decides how the UDIF image in `file` is written, or why it is refused.
fn udif_mode(file: Arc<dyn BlockSource>) -> Result<UdifMode> {
    match image::udif::UdifTarget::check(file.clone()) {
        Ok(()) => Ok(UdifMode::InPlace),
        Err(Error::ReadOnly { .. }) => image::udif::UdifWriter::check(file).map(UdifMode::Append),
        Err(other) => Err(other),
    }
}

/// What the confirmation should add for the image at `path`, beyond the
/// volume's own text: how the image is saved when that is not what a person
/// expects (a compressed DMG appends and never reuses space; a signed one
/// loses its signature). `None` when there is nothing to add or the image
/// cannot be written. Opens for reading only.
#[must_use]
pub fn image_write_note(path: &Path) -> Option<String> {
    let format = write_format(path).ok()?;
    if format == ImageFormat::Qcow2 {
        return Some(
            "This is a QEMU disk image (qcow2): the file grows as parts of the disk are written \
             for the first time, and a backing file, if there is one, is never changed."
                .to_owned(),
        );
    }
    if format != ImageFormat::Udif {
        return None;
    }
    let file: Arc<dyn BlockSource> = Arc::new(FileSource::open(path).ok()?);
    let UdifMode::Append(facts) = udif_mode(file).ok()? else {
        return None;
    };
    let mut note = format!(
        "This disk image is stored {}: each save writes the changed parts again at the end of the \
         file and does not reuse the old space, so the file grows with every save.",
        if facts.method == "uncompressed" {
            "with checksums".to_owned()
        } else {
            format!("compressed ({})", facts.method)
        }
    );
    if facts.signed {
        note.push_str(" Saving removes the image\u{2019}s code signature.");
    }
    Some(note)
}

/// Says whether [`open_image_writable`] would accept the image at `path`, and
/// returns its format; the refusal is the error it would return. Opens the
/// file for reading only, so the app can ask before the user is asked to
/// confirm, and so an image that is refused never gets a write handle.
pub fn image_write_check(path: &Path) -> Result<ImageFormat> {
    let format = write_format(path)?;
    match format {
        ImageFormat::Raw => {}
        ImageFormat::Vhd => {
            image::vhd::VhdTarget::check(&FileSource::open(path)?)?;
        }
        ImageFormat::Qcow2 => {
            image::qcow2::Qcow2::check_writable(&FileSource::open(path)?)?;
        }
        ImageFormat::Udif => {
            udif_mode(Arc::new(FileSource::open(path)?))?;
        }
        ImageFormat::SparseImage => {
            image::sparseimage::SparseImageTarget::check(Arc::new(FileSource::open(path)?))?;
        }
        ImageFormat::SparseBundle => {
            image::sparsebundle::SparseBundleTarget::check(path)?;
        }
        _ => {
            return Err(Error::ReadOnly {
                reason: "this image format is read-only".into(),
            });
        }
    }
    Ok(format)
}

/// Opens the disk image at `path` for writing, and returns the `len` bytes
/// at `start` of its disk (the whole disk when `start` is 0 and `len` is its
/// length, a [`WritableSlice`] otherwise). Offsets of the result start at 0
/// at `start`.
///
/// Writable images (Y3 F2):
///
/// - a raw image: the file is the disk, with or without a partition map;
/// - a fixed VHD: the data area before the footer; the footer is never
///   reachable ([`VhdTarget`](image::vhd::VhdTarget));
/// - a UDIF DMG whose chunks are all raw and that carries no checksum: the
///   property list and the trailer are never written
///   ([`UdifTarget`](image::udif::UdifTarget));
/// - any other UDIF DMG the engine can store again (zlib, bzip2, LZFSE or LZMA chunks, CRC-32
///   checksums, a code signature, which is removed): a save writes the changed chunks after the
///   old data and the new trailer last, so a cut leaves the old image or the new one
///   ([`UdifWriter`](image::udif::UdifWriter), Y4 F6);
/// - a sparse image whose disk fits its first band table: bands in place, a new band's table
///   entry written after its data ([`SparseImageTarget`](image::sparseimage::SparseImageTarget));
/// - a sparse bundle: band files in place, a new one made as long as the band
///   ([`SparseBundleTarget`](image::sparsebundle::SparseBundleTarget)); its folder is not opened
///   as one file;
/// - a qcow2 image (version 2 or 3, Y4 E6): clusters are allocated on write and counted before
///   they are used, so a cut leaves leaked space at worst
///   ([`Qcow2`](image::qcow2::Qcow2)); the backing files are read only.
///
/// Every other image fails with [`Error::ReadOnly`] and a reason ("this image
/// format is read-only" for a format with no writer). The file is opened with
/// a read-only share mode on Windows, so no other handle can write it.
pub fn open_image_writable(path: &Path, start: u64, len: u64) -> Result<Arc<dyn BlockTarget>> {
    // Read-only first: no write handle exists for an image that is refused.
    let format = image_write_check(path)?;
    if matches!(format, ImageFormat::Raw | ImageFormat::Vhd) {
        return open_in_place(path, format, start, len);
    }
    // A bundle is a folder of band files: it has no one file to open.
    let disk: Arc<dyn BlockTarget> = if format == ImageFormat::SparseBundle {
        Arc::new(image::sparsebundle::SparseBundleTarget::new(path)?)
    } else if format == ImageFormat::Qcow2 {
        // The image opens its own file and its backing files (read only).
        Arc::new(image::qcow2::open_for_writing(path)?)
    } else {
        let file: Arc<dyn BlockTarget> = Arc::new(FileTarget::open(path)?);
        match format {
            ImageFormat::Udif => match udif_mode(Arc::new(FileSource::open(path)?))? {
                UdifMode::InPlace => Arc::new(image::udif::UdifTarget::new(file)?),
                UdifMode::Append(_) => Arc::new(image::udif::UdifWriter::new(file)?),
            },
            ImageFormat::SparseImage => Arc::new(image::sparseimage::SparseImageTarget::new(file)?),
            _ => file,
        }
    };
    if start == 0 && len == disk.len() {
        return Ok(disk);
    }
    Ok(Arc::new(WritableSlice::new(disk, start, len)?))
}

/// A raw image or fixed VHD open for writing. Nothing in one ever moves, so the writers of its
/// partitions share one handle, each with bytes no other writer has.
struct InPlace {
    path: PathBuf,
    disk: Arc<dyn BlockTarget>,
    taken: Mutex<Vec<Range<u64>>>,
}

/// The open ones. A second handle on the same file is refused by Windows.
static IN_PLACE: Mutex<Vec<Weak<InPlace>>> = Mutex::new(Vec::new());

/// One writer's part of an [`InPlace`] image, given back when dropped.
struct Taken {
    image: Arc<InPlace>,
    range: Range<u64>,
    bytes: Arc<dyn BlockTarget>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open_in_place(
    path: &Path,
    format: ImageFormat,
    start: u64,
    len: u64,
) -> Result<Arc<dyn BlockTarget>> {
    // One file under two spellings gets one handle. Under two hard links it gets two, and the
    // operating system decides.
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Held until the range is taken, so two callers do not both open the file.
    let mut open = locked(&IN_PLACE);
    open.retain(|image| image.strong_count() > 0);
    let image = match open
        .iter()
        .filter_map(Weak::upgrade)
        .find(|image| image.path == key)
    {
        Some(image) => image,
        None => {
            let file: Arc<dyn BlockTarget> = Arc::new(FileTarget::open(path)?);
            let disk: Arc<dyn BlockTarget> = if format == ImageFormat::Vhd {
                Arc::new(image::vhd::VhdTarget::new(file)?)
            } else {
                file
            };
            let image = Arc::new(InPlace {
                path: key,
                disk,
                taken: Mutex::new(Vec::new()),
            });
            open.push(Arc::downgrade(&image));
            image
        }
    };
    // The whole disk may also change its length, so it is shared with nobody.
    let whole = start == 0 && len == image.disk.len();
    let range = if whole {
        0..u64::MAX
    } else {
        start..start.saturating_add(len)
    };
    let bytes: Arc<dyn BlockTarget> = if whole {
        Arc::clone(&image.disk)
    } else {
        Arc::new(WritableSlice::new(Arc::clone(&image.disk), start, len)?)
    };
    {
        let mut taken = locked(&image.taken);
        if taken
            .iter()
            .any(|other| range.start < other.end && other.start < range.end)
        {
            return Err(Error::unsupported(
                "writing to bytes of this image that are already being written",
            ));
        }
        taken.push(range.clone());
    }
    Ok(Arc::new(Taken {
        image,
        range,
        bytes,
    }))
}

impl Drop for Taken {
    fn drop(&mut self) {
        let mut taken = locked(&self.image.taken);
        if let Some(at) = taken.iter().position(|range| *range == self.range) {
            taken.swap_remove(at);
        }
    }
}

impl BlockSource for Taken {
    fn len(&self) -> u64 {
        self.bytes.len()
    }
    fn sector_size(&self) -> u32 {
        self.bytes.sector_size()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.bytes.read_at(offset, buf)
    }
    fn read_bulk(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.bytes.read_bulk(offset, buf)
    }
}

impl BlockTarget for Taken {
    fn write_at(&self, offset: u64, buf: &[u8]) -> Result<()> {
        self.bytes.write_at(offset, buf)
    }
    fn flush(&self) -> Result<()> {
        self.bytes.flush()
    }
    fn set_len(&self, len: u64) -> Result<()> {
        self.bytes.set_len(len)
    }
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

/// Why the F2FS volume in `source` cannot be written (a checkpoint flag or layout the writer does
/// not write, orphan inodes, an `fsync` chain that cannot be taken whole, a crashed volume that
/// fails its check, more than 2 TiB), by reading only. `Ok` when writing can be turned on.
pub fn f2fs_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    atlas_f2fs::mount_writable(Arc::new(NoWrites(source))).map(|_| ())
}

/// Why the XFS volume in `source` cannot be written (version 4, unknown features, quotas, a
/// realtime section, an external log), by reading only. `Ok` when writing can be turned on. A
/// log that still holds changes is replayed by the real mount, which writes; over this view
/// that is refused, so a volume that was not unmounted cleanly says so here.
pub fn xfs_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    atlas_xfs::mount_writable(
        Arc::new(NoWrites(source)),
        atlas_xfs::WriteOptions::default(),
    )
    .map(|_| ())
}

/// Why the ext volume in `source` cannot be written (unknown features, quota files that do not
/// read right, multi-mount protection held by another system, an external journal, errors the
/// kernel marked, unfinished deletions that cannot be finished), by reading only. `Ok` when
/// writing can be turned on; a journal that holds changes is replayed by the real mount, which
/// writes.
pub fn ext_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    atlas_ext::write_check(source)
}

/// [`ext_write_check`] for a volume whose journal is on the device in `journal`.
pub fn ext_write_check_with_journal(
    source: Arc<dyn crate::io::block::BlockSource>,
    journal: Arc<dyn crate::io::block::BlockSource>,
) -> Result<()> {
    atlas_ext::write_check_with_journal(source, journal)
}

/// Why the UDF volume in `source` cannot be written (write-once media, an unknown
/// revision, a volume another system left open, damage the writer cannot account for), by
/// reading only: mounting writes nothing. `Ok(true)` when writing can be turned on but the
/// volume was left open by Disk Atlas (a cut during a write), so it is repaired before the first
/// change; `Ok(false)` when it is clean.
pub fn udf_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<bool> {
    atlas_udf::mount_writable(Arc::new(NoWrites(source)))?.write_check()
}

/// Why the FAT12, FAT16 or FAT32 volume in `source` cannot be written (not removed cleanly, a
/// FAT32 version the writer does not know, a second FAT kept as the active one, a medium shorter
/// than the volume, damage the whole-volume check finds), by reading only: the mark the real mount
/// writes is not written. `Ok` when writing can be turned on. It runs the check the mount runs
/// (with the repair journal, as the mount has it), so a volume the mount would refuse as damaged is
/// not offered for writing.
pub fn fat_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    atlas_fat::write::write_check_with(source, fat_options(atlas_fat::write::WriteOptions::new(0)))
}

/// Why the exFAT volume in `source` cannot be written (not removed cleanly or a medium failure,
/// TexFAT, a damaged up-case table, a medium shorter than the volume, damage the whole-volume check
/// finds), by reading only. `Ok` when writing can be turned on. It runs the check the mount runs,
/// with the repair journal the mount has (a volume whose only fault is clusters that files own
/// marked free is refused without one and allowed with one).
pub fn exfat_write_check(source: Arc<dyn crate::io::block::BlockSource>) -> Result<()> {
    atlas_exfat::write::write_check_with(
        source,
        exfat_options(atlas_exfat::write::WriteOptions::new(0)),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ext_preflight_passes_a_volume_with_a_journal_to_replay_and_refuses_a_checked_one() {
        use crate::io::block::{BlockSource, MemSource};
        let pending: Arc<dyn BlockSource> =
            Arc::new(MemSource::new(atlas_ext::test_image::fixture("dirty4")));
        super::ext_write_check(pending)
            .expect("a journal that holds changes is replayed by the mount");
        let clean: Arc<dyn BlockSource> =
            Arc::new(MemSource::new(atlas_ext::test_image::fixture("j4k")));
        super::ext_write_check(clean).expect("a clean ext volume can be written");
        // The kernel's "errors found" mark.
        let mut image = atlas_ext::test_image::fixture("p2");
        image[1024 + 58] |= 2;
        let marked: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
        let error = super::ext_write_check(marked).expect_err("errors are refused");
        assert!(error.to_string().contains("errors"), "{error}");
    }

    #[test]
    fn the_udf_preflight_reads_only_and_names_what_it_refuses() {
        let image =
            zstd::decode_all(&include_bytes!("fixtures/udf-hd201-2048.img.zst")[..]).unwrap();
        let before = image.clone();
        let source = Arc::new(MemTarget::new(image));
        // A clean volume passes without repair, and nothing was written.
        assert!(!super::udf_write_check(source.clone()).unwrap());
        assert_eq!(source.snapshot(), before);
        // A volume without a space bitmap (the reader's test builder makes none) is refused.
        let bare = atlas_udf::test_image::build(&[], &atlas_udf::test_image::Opts::default());
        assert!(super::udf_write_check(Arc::new(crate::io::block::MemSource::new(bare))).is_err());
    }

    #[test]
    fn the_f2fs_preflight_passes_clean_and_crashed_volumes() {
        super::f2fs_write_check(atlas_f2fs::test_image::load("x5-plain"))
            .expect("a volume the kernel unmounted can be written");
        super::f2fs_write_check(atlas_f2fs::test_image::load("x5-dirty"))
            .expect("a volume copied while mounted is its last checkpoint");
        // A crashed volume with files `fsync` saved is taken: the first change writes them first.
        let crashed = atlas_f2fs::test_image::crashed("crash-a").0;
        super::f2fs_write_check(crashed).expect("what fsync saved is written before anything else");
        assert!(writable_formats().contains(&"F2FS"));
    }

    #[test]
    fn the_xfs_preflight_passes_a_clean_v5_volume_and_names_the_old_format() {
        let clean = atlas_xfs::test_image::load("v5_tiny");
        super::xfs_write_check(clean).expect("a clean version 5 volume can be written");
        let old = atlas_xfs::test_image::load("v4_tiny");
        let error = super::xfs_write_check(old).expect_err("version 4 is refused");
        assert!(
            error.to_string().to_lowercase().contains("older xfs"),
            "{error}"
        );
    }

    /// The lines the journal of the test below wrote.
    static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    /// CRC-32C as ext and XFS start it (from all ones), without the final inversion.
    fn crc32c(bytes: &[u8]) -> u32 {
        bytes.iter().fold(!0u32, |mut crc, &byte| {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0x82F6_3B78 & 0u32.wrapping_sub(crc & 1));
            }
            crc
        })
    }

    /// What an ext, XFS and F2FS writer repairs inside a write is kept by the app's own journal
    /// when the volume is opened the way the app opens it.
    #[test]
    fn repairs_inside_a_write_reach_the_apps_journal() {
        use crate::fs::repair::{FileJournal, MAGIC, set_journal};
        use crate::io::block::MemTarget;

        // ext: the superblock's free totals are stale.
        let mut ext = atlas_ext::test_image::fixture("j4k");
        for at in [1024 + 0x0C, 1024 + 0x10] {
            let was = u32::from_le_bytes(ext[at..at + 4].try_into().unwrap());
            ext[at..at + 4].copy_from_slice(&(was - 3).to_le_bytes());
        }
        if ext[1024 + 0x65] & 0x04 != 0 {
            let sum = crc32c(&ext[1024..1024 + 0x3FC]);
            ext[1024 + 0x3FC..1024 + 0x400].copy_from_slice(&sum.to_le_bytes());
        }
        // XFS: the superblock's free block count is stale (`sb_fdblocks`, byte 144).
        let mut xfs = atlas_xfs::test_image::load("v5_tiny").head(usize::MAX);
        let was = u64::from_be_bytes(xfs[144..152].try_into().unwrap());
        xfs[144..152].copy_from_slice(&(was - 3).to_be_bytes());
        let sector = usize::from(u16::from_be_bytes(xfs[102..104].try_into().unwrap()));
        xfs[224..228].fill(0);
        let sum = !crc32c(&xfs[..sector]);
        xfs[224..228].copy_from_slice(&sum.to_le_bytes());
        // F2FS: the spare checkpoint pack (the older of the two) does not check out.
        let mut f2fs = atlas_f2fs::test_image::load("x5-plain").head(usize::MAX);
        let start = u32::from_le_bytes(f2fs[1024 + 76..1024 + 80].try_into().unwrap()) as usize;
        let version = |at: usize| u64::from_le_bytes(f2fs[at..at + 8].try_into().unwrap());
        let (one, two) = (start * 4096, (start + 512) * 4096);
        let spare = if version(one) < version(two) {
            one
        } else {
            two
        };
        f2fs[spare + 24] ^= 0xff;

        let dir = std::env::temp_dir().join(format!("disk-atlas-journal-{}", std::process::id()));
        set_journal(Some(Arc::new(FileJournal::new(dir.clone(), |line| {
            LINES.lock().unwrap().push(line.to_owned());
        }))));
        for (image, content, volume) in [
            (ext, Content::Ext, "ext"),
            (xfs, Content::Xfs, "xfs"),
            (f2fs, Content::F2fs, "f2fs"),
        ] {
            let target = Arc::new(MemTarget::new(image));
            let fs = mount_writable(target, content, 0).expect(volume);
            let before = LINES.lock().unwrap().len();
            fs.writer()
                .expect("a writer")
                .create_dir(fs.root(), "made", &crate::fs::NewTimes::default())
                .expect(volume);
            let lines = LINES.lock().unwrap();
            assert!(
                lines[before..]
                    .iter()
                    .any(|line| line.starts_with("repair backup written: ")),
                "{volume}: {lines:?}"
            );
        }
        set_journal(None);
        let backups: Vec<Vec<u8>> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
            .collect();
        assert!(backups.len() >= 3, "{}", backups.len());
        assert!(backups.iter().all(|backup| backup.starts_with(MAGIC)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    use std::path::PathBuf;

    use super::*;

    fn apfs_volumes(names: &[&str]) -> Vec<ApfsWriteVolume> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| ApfsWriteVolume {
                name: (*name).to_owned(),
                oid: 1026 + i as u64,
                refusal: None,
                locked: false,
            })
            .collect()
    }

    #[test]
    fn an_apfs_volume_is_picked_by_name_and_never_guessed() {
        let volumes = apfs_volumes(&["Macintosh HD", "Data", "", "Data"]);
        assert_eq!(apfs_pick_volume(&volumes, "Macintosh HD").unwrap(), 0);
        assert_eq!(apfs_pick_volume(&volumes, " Macintosh HD ").unwrap(), 0);
        // A nameless volume takes the partition's label, when it is the only nameless one.
        assert_eq!(apfs_pick_volume(&volumes, "Disk 3 partition 2").unwrap(), 2);
        // Two volumes called Data: neither is chosen.
        assert!(matches!(
            apfs_pick_volume(&volumes, "Data"),
            Err(Error::ReadOnly { .. })
        ));
        assert!(apfs_pick_volume(&[], "x").is_err());
        let two_unnamed = apfs_volumes(&["", ""]);
        assert!(apfs_pick_volume(&two_unnamed, "x").is_err());
    }
    use crate::io::block::MemTarget;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("disk-atlas-writable-{}-{name}", std::process::id()))
    }

    #[test]
    fn other_formats_and_wrapped_volumes_are_refused_with_a_reason() {
        for content in [
            Content::Iso9660,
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
    fn a_fat_or_exfat_volume_left_dirty_is_refused_in_words_and_a_clean_one_passes() {
        use crate::io::block::MemSource;
        // Mounting for writing marks the volume dirty; a closed volume is clean again.
        let fat =
            MemTarget::new(atlas_fat::test_volume::standard(atlas_fat::boot::FatKind::Fat32).image);
        let fat = Arc::new(fat);
        let mounted = open_fat(fat.clone(), 0).unwrap();
        let exfat = Arc::new(MemTarget::new(atlas_exfat::test_volume::blank(4096, 2048)));
        let exfat_mounted = open_exfat(exfat.clone(), 0).unwrap();
        for (target, check, name) in [
            (fat.clone(), fat_write_check as fn(_) -> Result<()>, "FAT"),
            (exfat.clone(), exfat_write_check, "exFAT"),
        ] {
            let dirty = Arc::new(MemSource::new(target.snapshot()));
            let error = check(dirty).expect_err(name);
            let text = error.to_string();
            assert!(text.contains("disk check"), "{name}: {text}");
        }
        mounted.writer().unwrap().close().unwrap();
        exfat_mounted.writer().unwrap().close().unwrap();
        for (target, check, name) in [
            (fat, fat_write_check as fn(_) -> Result<()>, "FAT"),
            (exfat, exfat_write_check, "exFAT"),
        ] {
            let clean = Arc::new(MemSource::new(target.snapshot()));
            check(clean).unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }

    #[test]
    fn the_writer_rows_are_the_listed_formats_and_each_one_is_dispatched() {
        assert_eq!(
            writable_formats(),
            [
                "HFS", "HFS+", "HFSX", "NTFS", "APFS", "Btrfs", "XFS", "F2FS", "ext", "UDF",
                "FAT12", "FAT16", "FAT32", "littlefs", "AFFS", "OFS", "exFAT"
            ]
        );
        for row in WRITERS {
            let target: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(vec![0; 4096]));
            let Err(error) = mount_writable(target, row.content, 0) else {
                panic!("{}: a volume of zeros mounted", row.format);
            };
            // The row's own writer answered, not the fallback for formats without one.
            assert!(
                !error.to_string().contains("not supported yet"),
                "{}: {error}",
                row.format
            );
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

    /// Two partitions of one raw image are written at once through one handle; bytes a writer
    /// holds are not handed out again.
    #[test]
    fn parts_of_a_raw_image_or_fixed_vhd_are_written_side_by_side() {
        let raw = temp_path("parts.img");
        std::fs::write(&raw, vec![0u8; 8192]).unwrap();
        let vhd = temp_path("parts.vhd");
        std::fs::write(&vhd, fixed_vhd(&[0; 8192])).unwrap();
        for path in [raw, vhd] {
            let first = open_image_writable(&path, 0, 4096).unwrap();
            let second = open_image_writable(&path, 4096, 4096).unwrap();
            first.write_at(10, b"one").unwrap();
            second.write_at(10, b"two").unwrap();
            first.flush().unwrap();
            second.flush().unwrap();
            for (start, len) in [(0, 4096), (512, 512), (4095, 2), (0, 8192)] {
                assert!(
                    open_image_writable(&path, start, len).is_err(),
                    "{start}+{len}"
                );
            }
            drop(first);
            open_image_writable(&path, 0, 4096).unwrap();
            drop(second);
            // With every writer gone the file is closed, and the whole disk can be taken.
            drop(FileTarget::open(&path).unwrap());
            let whole = open_image_writable(&path, 0, 8192).unwrap();
            assert!(open_image_writable(&path, 4096, 4096).is_err());
            drop(whole);
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(&bytes[10..13], b"one");
            assert_eq!(&bytes[4106..4109], b"two");
            std::fs::remove_file(&path).unwrap();
        }
    }

    /// The data and the footer of a fixed VHD.
    fn fixed_vhd(data: &[u8]) -> Vec<u8> {
        let mut footer = [0u8; 512];
        footer[..8].copy_from_slice(b"conectix");
        footer[8..12].copy_from_slice(&2u32.to_be_bytes());
        footer[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        footer[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        footer[40..48].copy_from_slice(&(data.len() as u64).to_be_bytes());
        footer[48..56].copy_from_slice(&(data.len() as u64).to_be_bytes());
        footer[60..64].copy_from_slice(&2u32.to_be_bytes());
        let sum = !footer.iter().map(|&b| u32::from(b)).sum::<u32>();
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        [data, &footer].concat()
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

    /// A VHD footer (big-endian) of `disk_type` for a disk of `size` bytes,
    /// with a valid checksum.
    fn vhd_footer(size: u64, disk_type: u32) -> Vec<u8> {
        let mut f = vec![0u8; 512];
        f[..8].copy_from_slice(b"conectix");
        f[8..12].copy_from_slice(&2u32.to_be_bytes());
        f[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        f[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        f[40..48].copy_from_slice(&size.to_be_bytes());
        f[48..56].copy_from_slice(&size.to_be_bytes());
        f[60..64].copy_from_slice(&disk_type.to_be_bytes());
        let sum = !f.iter().fold(0u32, |s, b| s.wrapping_add(u32::from(*b)));
        f[64..68].copy_from_slice(&sum.to_be_bytes());
        f
    }

    #[test]
    fn a_fixed_vhd_is_written_through_and_its_footer_is_never_touched() {
        use crate::fs::hfsplus::test_blank::{Blank, blank};
        use atlas_fs_core::fs::NewTimes;

        let volume = blank(&Blank::default());
        let mut file = volume.clone();
        let footer = vhd_footer(volume.len() as u64, 2);
        file.extend_from_slice(&footer);
        let path = temp_path("fixed.vhd");
        std::fs::write(&path, &file).unwrap();

        let target = open_image_writable(&path, 0, volume.len() as u64).unwrap();
        assert_eq!(target.len(), volume.len() as u64);
        // The disk is the data area: a write at its end is refused.
        assert!(target.write_at(target.len() - 1, b"xy").is_err());
        let fs = mount_writable(target, Content::HfsPlus, 0).unwrap();
        let writer = fs.writer().unwrap();
        writer
            .create_dir(fs.root(), "in-a-vhd", &NewTimes::default())
            .unwrap();
        writer.close().unwrap();
        drop(fs);

        let after = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(after.len(), file.len());
        assert_eq!(after[volume.len()..], footer[..], "the footer changed");
        assert_ne!(
            after[..volume.len()],
            volume[..],
            "the volume was not written"
        );
    }

    /// A folder made through `path` in an HFS+ volume that lies inside the image: written with
    /// the volume's own writer, then found again by a fresh read of the image.
    fn hfs_plus_through_an_image(path: &Path, volume_len: u64, name: &str) {
        use crate::fs::hfsplus;
        use atlas_fs_core::fs::NewTimes;

        let target = open_image_writable(path, 0, volume_len).unwrap();
        let fs = mount_writable(target, Content::HfsPlus, 0).unwrap();
        let writer = fs.writer().unwrap();
        let dir = writer
            .create_dir(fs.root(), name, &NewTimes::default())
            .unwrap();
        writer
            .create_dir(dir, "inner", &NewTimes::default())
            .unwrap();
        writer.close().unwrap();
        drop(fs);
        let image = image::open(path).unwrap();
        let fresh = hfsplus::mount(image.source).unwrap();
        let found = fresh
            .lookup(fresh.root(), name)
            .unwrap()
            .expect("the folder");
        assert!(fresh.lookup(found, "inner").unwrap().is_some());
    }

    #[test]
    fn an_hfs_plus_volume_is_written_inside_each_new_image_kind() {
        use crate::fs::hfsplus::test_blank::{Blank, blank};
        use atlas_dmg::udif::tests::{Block, ChunkSpec, build};

        let volume = blank(&Blank::default());
        let len = volume.len() as u64;
        // Compressed DMG (zlib).
        let dmg = build(
            &[Block {
                first: 0,
                chunks: vec![ChunkSpec::zlib(0, volume.clone())],
            }],
            len / 512,
        );
        let path = temp_path("hfs-zlib.dmg");
        std::fs::write(&path, &dmg.bytes).unwrap();
        hfs_plus_through_an_image(&path, len, "in-a-dmg");
        std::fs::remove_file(&path).unwrap();

        // Sparse image: 64 KiB bands, only the bands with data stored.
        let band = 64 * 1024usize;
        let bands = volume.len().div_ceil(band);
        assert!(bands <= 1008, "{bands}");
        let mut image = vec![0u8; 4096];
        image[..4].copy_from_slice(b"sprs");
        image[4..8].copy_from_slice(&3u32.to_be_bytes());
        image[8..12].copy_from_slice(&((band / 512) as u32).to_be_bytes());
        image[16..20].copy_from_slice(&((volume.len() / 512) as u32).to_be_bytes());
        let mut slot = 0usize;
        for (i, chunk) in volume.chunks(band).enumerate() {
            if chunk.iter().all(|b| *b == 0) {
                continue;
            }
            image[64 + slot * 4..68 + slot * 4].copy_from_slice(&(i as u32 + 1).to_be_bytes());
            let mut full = chunk.to_vec();
            full.resize(band, 0);
            image.extend_from_slice(&full);
            slot += 1;
        }
        let path = temp_path("hfs.sparseimage");
        std::fs::write(&path, &image).unwrap();
        hfs_plus_through_an_image(&path, len, "in-a-sparseimage");
        std::fs::remove_file(&path).unwrap();

        // Sparse bundle: 64 KiB bands, only the bands with data present.
        use atlas_sparsebundle::sparsebundle::tests::plist_xml;
        let dir = temp_path("hfs.sparsebundle");
        std::fs::create_dir_all(dir.join("bands")).unwrap();
        std::fs::write(
            dir.join("Info.plist"),
            plist_xml(&[
                (
                    "diskimage-bundle-type",
                    "<string>com.apple.diskimage.sparsebundle</string>",
                ),
                ("bundle-backingstore-version", "<integer>1</integer>"),
                ("band-size", &format!("<integer>{band}</integer>")),
                ("size", &format!("<integer>{}</integer>", volume.len())),
            ]),
        )
        .unwrap();
        std::fs::write(dir.join("token"), b"").unwrap();
        for (i, chunk) in volume.chunks(band).enumerate() {
            if chunk.iter().any(|b| *b != 0) {
                std::fs::write(dir.join("bands").join(format!("{i:x}")), chunk).unwrap();
            }
        }
        hfs_plus_through_an_image(&dir, len, "in-a-sparsebundle");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// How much a compressed DMG grows per folder made inside it, when each folder is its own
    /// save (the journal flushes on close). Printed, not asserted: it is a measurement for
    /// the design notes.
    #[test]
    #[ignore = "a measurement, prints"]
    #[allow(clippy::print_stderr)]
    fn a_compressed_dmg_grows_by_this_much_per_save() {
        use crate::fs::hfsplus::test_blank::{Blank, blank};
        use atlas_dmg::udif::tests::{Block, ChunkSpec, build};
        use atlas_fs_core::fs::NewTimes;

        let volume = blank(&Blank::default());
        let len = volume.len() as u64;
        let dmg = build(
            &[Block {
                first: 0,
                chunks: vec![ChunkSpec::zlib(0, volume)],
            }],
            len / 512,
        );
        let path = temp_path("growth.dmg");
        std::fs::write(&path, &dmg.bytes).unwrap();
        let start = dmg.bytes.len() as u64;
        eprintln!("volume {len} bytes, dmg {start} bytes");
        for save in 1..=100u32 {
            let target = open_image_writable(&path, 0, len).unwrap();
            let fs = mount_writable(target, Content::HfsPlus, 0).unwrap();
            let writer = fs.writer().unwrap();
            writer
                .create_dir(fs.root(), &format!("folder-{save}"), &NewTimes::default())
                .unwrap();
            writer.close().unwrap();
            drop(fs);
            if matches!(save, 1 | 2 | 10 | 50 | 100) {
                let now = std::fs::metadata(&path).unwrap().len();
                eprintln!(
                    "after {save} saves: {now} bytes ({} per save)",
                    (now - start) / u64::from(save)
                );
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn dynamic_vhds_and_a_vhd_with_a_wrong_size_are_refused() {
        let data = vec![0u8; 4096];
        for (name, size, disk_type) in [
            ("dyn.vhd", 4096, 3),
            ("big.vhd", 8192, 2),
            ("odd.vhd", 4095, 2),
        ] {
            let mut file = data.clone();
            file.extend_from_slice(&vhd_footer(size, disk_type));
            let path = temp_path(name);
            std::fs::write(&path, &file).unwrap();
            assert!(open_image_writable(&path, 0, 4096).is_err(), "{name}");
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn a_raw_chunk_dmg_is_written_through_and_a_compressed_one_is_saved_by_appending() {
        use atlas_dmg::udif::tests::{Block, ChunkSpec, build, pattern};

        let raw = build(
            &[Block {
                first: 0,
                chunks: vec![
                    ChunkSpec::raw(0, pattern(4 * 512, 1)),
                    ChunkSpec::raw(4, pattern(4 * 512, 2)),
                ],
            }],
            8,
        );
        let path = temp_path("raw.dmg");
        std::fs::write(&path, &raw.bytes).unwrap();
        let target = open_image_writable(&path, 0, 8 * 512).unwrap();
        target.write_at(4 * 512 - 2, b"WXYZ").unwrap();
        target.flush().unwrap();
        drop(target);
        // A partition-sized slice of the disk works too.
        let slice = open_image_writable(&path, 4 * 512, 4 * 512).unwrap();
        let mut got = [0u8; 2];
        slice.read_at(0, &mut got).unwrap();
        assert_eq!(&got, b"YZ");
        drop(slice);
        let after = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut want = raw.bytes.clone();
        want[4 * 512 - 2..4 * 512 + 2].copy_from_slice(b"WXYZ");
        assert_eq!(after, want, "only the four bytes changed");

        let zlib = build(
            &[Block {
                first: 0,
                chunks: vec![ChunkSpec::zlib(0, pattern(4 * 512, 3))],
            }],
            4,
        );
        let path = temp_path("zlib.dmg");
        std::fs::write(&path, &zlib.bytes).unwrap();
        let note = image_write_note(&path).expect("a compressed image has a note");
        assert!(note.contains("zlib") && note.contains("grows"), "{note}");
        assert_eq!(image_write_note(&temp_path("raw.dmg")), None);
        let target = open_image_writable(&path, 0, 4 * 512).unwrap();
        target.write_at(100, b"changed").unwrap();
        target.flush().unwrap();
        drop(target);
        // The saved image reads back as the disk it was, with the change.
        let image = image::open(&path).unwrap();
        let mut disk = vec![0u8; 4 * 512];
        image.source.read_at(0, &mut disk).unwrap();
        let mut want = pattern(4 * 512, 3);
        want[100..107].copy_from_slice(b"changed");
        assert_eq!(disk, want);
        // A save that was cut off after the file grew is still a UDIF image, not a raw one.
        let mut cut = std::fs::read(&path).unwrap();
        cut.resize(cut.len() + 5000, 0);
        std::fs::write(&path, &cut).unwrap();
        assert_eq!(
            image::detect(&path).unwrap(),
            ImageFormat::Raw,
            "the reader's sniff stays cheap"
        );
        assert_eq!(image_write_check(&path).unwrap(), ImageFormat::Udif);
        let target = open_image_writable(&path, 0, 4 * 512).unwrap();
        drop(target);
        assert_eq!(
            std::fs::read(&path).unwrap().len() + 5000,
            cut.len(),
            "cut back to the last trailer"
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn only_raw_vhd_and_udif_images_count_as_writable_formats() {
        for (format, writable) in [
            (ImageFormat::Raw, true),
            (ImageFormat::Vhd, true),
            (ImageFormat::Udif, true),
            (ImageFormat::SparseImage, true),
            (ImageFormat::SparseBundle, true),
            (ImageFormat::Qcow2, true),
            (ImageFormat::Vhdx, false),
        ] {
            assert_eq!(image_format_writable(format), writable, "{format:?}");
        }
    }

    #[test]
    fn a_sparse_image_is_written_and_one_with_a_second_band_table_is_refused() {
        // 4 bands of 1 KiB; band 2 stored.
        let mut bytes = vec![0u8; 4096];
        bytes[..4].copy_from_slice(b"sprs");
        bytes[4..8].copy_from_slice(&3u32.to_be_bytes());
        bytes[8..12].copy_from_slice(&2u32.to_be_bytes());
        bytes[16..20].copy_from_slice(&8u32.to_be_bytes());
        bytes[64..68].copy_from_slice(&2u32.to_be_bytes());
        bytes.extend(std::iter::repeat_n(0x11u8, 1024));
        let path = temp_path("w.sparseimage");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(image_write_check(&path).unwrap(), ImageFormat::SparseImage);
        let target = open_image_writable(&path, 0, 4096).unwrap();
        target.write_at(3000, b"new band").unwrap();
        target.write_at(1030, b"in place").unwrap();
        target.flush().unwrap();
        drop(target);
        let image = image::open(&path).unwrap();
        let mut disk = vec![0u8; 4096];
        image.source.read_at(0, &mut disk).unwrap();
        assert_eq!(&disk[3000..3008], b"new band");
        assert_eq!(&disk[1030..1038], b"in place");
        assert_eq!(disk[1100], 0x11);
        // More bands than the first header holds.
        bytes[16..20].copy_from_slice(&(2048u32 * 1009).to_be_bytes());
        std::fs::write(&path, &bytes).unwrap();
        let Err(Error::ReadOnly { reason }) = image_write_check(&path) else {
            panic!("a sparse image of two band tables was not refused with ReadOnly");
        };
        assert!(reason.contains("first header"), "{reason}");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_sparse_bundle_is_written_through_its_folder() {
        use atlas_sparsebundle::sparsebundle::tests::plist_xml;
        let dir = temp_path("w.sparsebundle");
        std::fs::create_dir_all(dir.join("bands")).unwrap();
        let info = plist_xml(&[
            (
                "diskimage-bundle-type",
                "<string>com.apple.diskimage.sparsebundle</string>",
            ),
            ("bundle-backingstore-version", "<integer>1</integer>"),
            ("band-size", "<integer>4096</integer>"),
            ("size", "<integer>16384</integer>"),
        ]);
        std::fs::write(dir.join("Info.plist"), &info).unwrap();
        std::fs::write(dir.join("token"), b"").unwrap();
        assert_eq!(image_write_check(&dir).unwrap(), ImageFormat::SparseBundle);
        let target = open_image_writable(&dir, 0, 16384).unwrap();
        target.write_at(5000, b"band one").unwrap();
        target.flush().unwrap();
        drop(target);
        let image = image::open(&dir).unwrap();
        let mut got = [0u8; 8];
        image.source.read_at(5000, &mut got).unwrap();
        assert_eq!(&got, b"band one");
        assert_eq!(
            std::fs::read(dir.join("Info.plist")).unwrap(),
            info.as_bytes()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Y4 E6: an ext volume inside a qcow2 image, written through the same stack the app uses.
    /// Driven from WSL (`X:/disk-atlas-testing/y4-e/e6/e2e.sh`): the image is made by `qemu-img`,
    /// this test writes into it, `qemu-img check` and `e2fsck` judge it afterwards.
    #[test]
    #[ignore = "needs an ext volume in a qcow2 image: set DISK_ATLAS_QCOW2_EXT to its path"]
    fn an_ext_volume_in_a_qcow2_image_is_written_through_the_image_stack() {
        use atlas_fs_core::fs::NewTimes;
        use std::ops::ControlFlow;

        let path = PathBuf::from(std::env::var("DISK_ATLAS_QCOW2_EXT").unwrap());
        assert_eq!(image_write_check(&path).unwrap(), ImageFormat::Qcow2);
        let len = image::open(&path).unwrap().source.len();
        let target = open_image_writable(&path, 0, len).unwrap();
        let fs = mount_writable(target, Content::Ext, 0).unwrap();
        let writer = fs.writer().unwrap();
        let dir = writer
            .create_dir(fs.root(), "from-the-app", &NewTimes::default())
            .unwrap();
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        writer
            .create_file(
                dir,
                "big.bin",
                &mut &data[..],
                data.len() as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
        writer.close().unwrap();
    }

    /// Y4 E6, rule 5: how long `DISK_ATLAS_SPEED_MB` MiB take to copy into the ext volume of the
    /// image in `DISK_ATLAS_QCOW2_EXT` (any image kind), printed. Timing only.
    #[test]
    #[ignore = "timing: set DISK_ATLAS_QCOW2_EXT and DISK_ATLAS_SPEED_MB"]
    #[allow(clippy::print_stderr)]
    fn timing_of_a_large_copy_into_an_ext_volume_in_an_image() {
        use atlas_fs_core::fs::NewTimes;
        use std::ops::ControlFlow;

        let path = PathBuf::from(std::env::var("DISK_ATLAS_QCOW2_EXT").unwrap());
        let megabytes: u64 = std::env::var("DISK_ATLAS_SPEED_MB")
            .unwrap()
            .parse()
            .unwrap();
        let len = image::open(&path).unwrap().source.len();
        let target = open_image_writable(&path, 0, len).unwrap();
        let fs = mount_writable(target, Content::Ext, 0).unwrap();
        let writer = fs.writer().unwrap();
        let total = megabytes << 20;
        let started = std::time::Instant::now();
        struct Gen(u64);
        impl std::io::Read for Gen {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let take = (buf.len() as u64).min(self.0) as usize;
                for (i, b) in buf[..take].iter_mut().enumerate() {
                    *b = (i as u8) | 1;
                }
                self.0 -= take as u64;
                Ok(take)
            }
        }
        writer
            .create_file(
                fs.root(),
                "speed.bin",
                &mut Gen(total),
                total,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
        writer.close().unwrap();
        let secs = started.elapsed().as_secs_f64();
        eprintln!(
            "SPEED {megabytes} MiB in {secs:.2} s = {:.0} MiB/s",
            megabytes as f64 / secs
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
