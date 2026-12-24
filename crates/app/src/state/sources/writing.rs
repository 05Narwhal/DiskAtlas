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

//! Turning writing on and off for a volume of a disk or image (X9 C6b, `x9-hfs-write.md`
//! section 9, rule 1).
//!
//! A volume opens read-only. "Enable writing" (after the user's confirmation) opens the bytes
//! again for writing on the background executor, mounts the volume writable and swaps the
//! source's filesystem for it: one object then reads and writes, and the read mount is let go.
//! "Turn writing off" closes the writer, mounts the volume read-only again the way
//! [`mount_volume`] did at first and swaps back. Ejecting a disk and quitting close the writers
//! first. Nothing here runs on the UI thread except the bookkeeping.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use disk_atlas_lib::crypt::bitlocker;
use disk_atlas_lib::fs::pending::PendingFs;
use disk_atlas_lib::fs::rebuild::RebuildFormat;
use disk_atlas_lib::fs::writable::{
    ApfsWrite, apfs_pick_volume, apfs_write_check, corestorage_pick_volume,
    corestorage_unlock_source, corestorage_write_check, local_utc_offset_secs, mount_apfs_writable,
    mount_bitlocker_writable_as, mount_corestorage_writable, mount_writable, open_image_writable,
    unlock_bitlocker_writable, unlock_luks_writable,
};
use disk_atlas_lib::io::block::{BlockTarget, Slice, WritableSlice};
use disk_atlas_lib::layer::LayerKind;
use gpui::App;

use crate::platform::guarded::SpawnCaught;
use crate::state::hfs_writer::ReadHold;

use super::second_device;
use super::sets::{self, SetTarget};

use super::{
    Arc, Availability, BlockSource, Content, Context, DeviceAccess, Disk, DiskId, EngineResult,
    Error, FileSystem, HelperSession, Navigation, PathBuf, PortableWriter, SharedString, SidecarFs,
    Source, SourceGroup, SourceId, SourceKind, Sources, SourcesEvent, Task, VolumePlan, cached,
    device, image, mount_volume, open_through_helper, probe_content,
};

use disk_atlas_lib::fs::bin::{BinContext, BinHost};
use disk_atlas_lib::fs::writable;
use disk_atlas_lib::fs::writable::writable_formats;

/// What a volume under write carries besides its source.
pub(super) struct Writing {
    /// The write side; the same object as the source's filesystem.
    pub(super) writer: PortableWriter,
    /// What the bytes held when writing was turned on, to mount them read-only again.
    pub(super) content: Content,
    /// Volumes the host had mounted that were unmounted to write the disk (Linux, macOS), to
    /// mount again when writing is turned off.
    remount: Vec<PathBuf>,
    /// The APFS container this volume is written through (one writer for all its volumes).
    pub(super) container: Option<Arc<ContainerHandle>>,
    /// See [`Closer`].
    counted: Arc<std::sync::atomic::AtomicBool>,
    /// BitLocker: the decrypted volume, read-only, with its own keys. Turning writing off
    /// mounts it again, so the volume stays unlocked without the password.
    reader: Option<Arc<dyn BlockSource>>,
    /// SquashFS and cramfs: the pending view whose changes Apply rebuilds the image with
    /// (`y4-writers.md` 8.3, `super::rebuild`).
    pub(super) rebuild: Option<Arc<PendingFs>>,
}

/// An APFS container open for writing (Y3 A7, `y3-apfs-write.md` section 2): one writer for
/// all the volumes of the container, shared by the sources that have writing on.
pub(super) struct ContainerHandle {
    pub(super) write: ApfsWrite,
    /// Volumes with writing on; the container is closed when the last one is turned off.
    open: AtomicUsize,
    /// Host volumes unmounted to write the disk (Linux, macOS), mounted again after the close.
    remount: Mutex<Vec<PathBuf>>,
    /// Sibling volumes that read through the writer meanwhile, to go back to a read mount.
    siblings: Mutex<Vec<SourceId>>,
}

impl ContainerHandle {
    /// Commits what the open transaction holds if it has been open long enough.
    pub(super) fn commit_if_due(&self) -> EngineResult<()> {
        self.write.commit_if_due().map(|_| ())
    }

    fn unlocked<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Quiet time after which an NTFS, FAT or exFAT volume under write is marked clean again (their
/// writers mark it dirty again at the next write).
const NTFS_IDLE_CLOSE: std::time::Duration = std::time::Duration::from_secs(2);

/// The formats whose writer takes a write after a close and marks the volume dirty again: a disk
/// pulled out without ejecting, once the last write is a few seconds old, is then not "not removed
/// cleanly" (FAT and exFAT refuse such a disk until Windows' disk check has run).
fn closes_when_idle(content: Content) -> bool {
    matches!(content, Content::Ntfs | Content::Fat | Content::ExFat)
}

/// How a volume under write is closed: its own writer, then the container's when it was the
/// last volume with writing on.
#[derive(Clone)]
pub(crate) struct Closer {
    writer: PortableWriter,
    container: Option<Arc<ContainerHandle>>,
    /// The volume has been taken off the container's count (a retry must not count it twice).
    counted: Arc<std::sync::atomic::AtomicBool>,
}

impl Closer {
    /// Writes everything out. Blocking.
    pub(crate) fn close(&self) -> EngineResult<()> {
        self.writer.close()?;
        let Some(container) = &self.container else {
            return Ok(());
        };
        if self.counted.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        if container.open.fetch_sub(1, Ordering::AcqRel) == 1
            && let Err(error) = container.write.finish()
        {
            container.open.fetch_add(1, Ordering::AcqRel);
            self.counted.store(false, Ordering::Release);
            return Err(error);
        }
        Ok(())
    }
}

impl Writing {
    fn closer(&self) -> Closer {
        Closer {
            writer: self.writer.clone(),
            container: self.container.clone(),
            counted: Arc::clone(&self.counted),
        }
    }
}

/// True while the "Experimental features" setting is on (it gates every write path).
pub fn experimental_on(cx: &App) -> bool {
    cx.try_global::<crate::state::settings::Settings>()
        .is_some_and(|settings| settings.bool_of("experimental.enabled"))
}

impl WriteTarget {
    /// True when the device's write guard cannot recognise this volume by a signature of its own and the
    /// caller already proved the secret on a read-only view (Y4 C6): VeraCrypt volumes only. The helper
    /// and the direct open are then told to skip the content test, and nothing else.
    fn proven_container(&self) -> bool {
        matches!(
            self.encryption,
            Some(Encryption::VeraCrypt | Encryption::VeraCryptSystem)
        )
    }
}

/// Where the bytes of the volume `source` (on `disk`) are, for opening them for writing. `None`
/// for anything that is not a writable volume of a device or image, and **always `None` for a
/// disc**: it has no device path to open for writing; its change list is `disc.rs`'s, and the
/// drive is opened for writing at Burn only (`y4-writers.md` section 10).
fn volume_target(
    source: &Source,
    disk: &Disk,
    format: Option<&str>,
    encryption: Option<Encryption>,
) -> Option<WriteTarget> {
    let SourceKind::Volume { start, len, .. } = source.kind else {
        return None;
    };
    if disk.optical {
        return None;
    }
    // A set is assembled in memory: its volume's bytes are opened again from its members.
    let (group, start, set) = match &disk.set {
        None => (disk.group, start, None),
        Some(set) => {
            let (target, offset) = sets::write_in(set, start, format, encryption.is_some()).ok()?;
            (SourceGroup::DiskImages, offset, Some(Box::new(target)))
        }
    };
    let format = writable_formats()
        .iter()
        .copied()
        .chain([RebuildFormat::Squashfs, RebuildFormat::Cramfs].map(RebuildFormat::name))
        .find(|name| format == Some(*name))?;
    Some(WriteTarget {
        path: disk.path.clone(),
        group,
        start,
        len,
        label: source.label.clone(),
        format,
        system: source.system,
        // A set on members inside LUKS is written through LUKS: the password is asked for.
        encryption: match &set {
            Some(set) if set.sealed() => Some(Encryption::Luks),
            _ => encryption,
        },
        set,
        journal: None,
    })
}

/// Where the bytes of the ext journal device `source` (on `disk`) are, for opening them for
/// writing beside their volume.
pub(super) fn journal_target(source: &Source, disk: &Disk) -> Option<WriteTarget> {
    volume_target(source, disk, Some("ext"), None)
}

/// Who is deleting and which owner the Linux formats' trash gets: the signed-in account (its SID
/// on Windows, its user ID on Linux) and the settings "User ID / Group ID for new files on Linux
/// formats". Cheap: reads settings and, on Linux, one `/proc` line.
pub fn bin_context(cx: &App) -> BinContext {
    let mut context = BinContext::default();
    if let Some(settings) = cx.try_global::<crate::state::settings::Settings>() {
        let id = |key: &str| u32::try_from(settings.int_of(key)).unwrap_or(1000);
        context.linux_owner = (id("linux_owner.uid"), id("linux_owner.gid"));
    }
    if cfg!(windows) {
        context.host = BinHost::Windows {
            sid: crate::platform::device_helper::current_user_sid(),
        };
    } else if let Some((uid, gid)) = linux_ids().filter(|_| cfg!(target_os = "linux")) {
        context.host = BinHost::Linux { uid, gid };
    }
    context
}

/// The running user's and group's IDs from `/proc/self/status`; `None` when it cannot be read.
fn linux_ids() -> Option<(u32, u32)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|id| id.parse::<u32>().ok())
    };
    Some((field("Uid:")?, field("Gid:")?))
}

/// True for the formats writing can go through BitLocker for: NTFS, and the FAT and exFAT that
/// BitLocker To Go encrypts on removable drives.
pub(super) fn bitlocker_writes(format: &str) -> bool {
    bitlocker_content(format).is_some()
}

/// The content a volume inside BitLocker has, by its format name.
fn bitlocker_content(format: &str) -> Option<Content> {
    match format {
        "NTFS" => Some(Content::Ntfs),
        "FAT12" | "FAT16" | "FAT32" => Some(Content::Fat),
        "exFAT" => Some(Content::ExFat),
        _ => None,
    }
}

/// The encryption an unlocked volume sits in. Writing goes through the volume's own key, so the
/// password is asked once more (nothing keeps it) and what is written is encrypted (Y4 C6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    /// BitLocker, on NTFS, and BitLocker To Go on FAT and exFAT.
    BitLocker,
    /// LUKS1 and LUKS2.
    Luks,
    /// Core Storage ("Mac OS Extended (Journaled, Encrypted)", FileVault 2).
    CoreStorage,
    /// APFS (Encrypted).
    Apfs,
    /// VeraCrypt and TrueCrypt (the person said the volume is one: it has no signature).
    VeraCrypt,
    /// A system-encrypted drive (VeraCrypt's pre-boot authentication, Windows on it): the header sits in the boot
    /// track, so the volume is opened through the **whole drive**.
    VeraCryptSystem,
}

impl Encryption {
    /// The encryption of a locked row whose format reads `format`.
    pub(super) fn of_container(format: &str) -> Option<Self> {
        match format {
            "BitLocker" => Some(Self::BitLocker),
            "LUKS" => Some(Self::Luks),
            "Core Storage" => Some(Self::CoreStorage),
            "APFS" => Some(Self::Apfs),
            "VeraCrypt" => Some(Self::VeraCrypt),
            VERACRYPT_SYSTEM => Some(Self::VeraCryptSystem),
            _ => None,
        }
    }

    /// The format a writer can be reached through this encryption for, when the volume inside
    /// reads `inside`: the name writing is offered for (APFS volumes are written as themselves).
    pub(super) fn writes(self, inside: &'static str) -> Option<&'static str> {
        let known = writable_formats().contains(&inside);
        match self {
            Self::BitLocker => bitlocker_writes(inside).then_some(inside),
            Self::Luks | Self::VeraCrypt | Self::VeraCryptSystem => known.then_some(inside),
            Self::CoreStorage => (known && matches!(inside, "HFS+" | "HFSX")).then_some(inside),
            Self::Apfs => (inside == "APFS").then_some(inside),
        }
    }

    /// What the confirmation adds: the disk stays encrypted.
    fn note(self) -> &'static str {
        match self {
            Self::BitLocker => BITLOCKER_NOTE,
            Self::VeraCrypt => VERACRYPT_NOTE,
            Self::VeraCryptSystem => VERACRYPT_SYSTEM_NOTE,
            _ => ENCRYPTED_NOTE,
        }
    }
}

/// What the question adds for an encrypted volume that is not BitLocker (`y4-crypto-images.md` 6).
const ENCRYPTED_NOTE: &str = "Writes are encrypted with this volume\u{2019}s key. The disk stays \
     encrypted, and the password is asked once more before writing starts.";

/// The VeraCrypt question: the encryption note, and what a hidden volume risks (design 4: "Protect hidden volume").
const VERACRYPT_NOTE: &str = "Writes are encrypted with this volume\u{2019}s key. The disk stays \
     encrypted, and the password is asked once more before writing starts. If this volume holds a \
     hidden volume, writing can destroy it unless you give the hidden volume\u{2019}s password in \
     the next step, which protects it.";

/// The row format of a volume the person opened as a VeraCrypt system drive.
pub(super) const VERACRYPT_SYSTEM: &str = "VeraCrypt system";

/// The system-drive question: it names a Windows system partition and says what keeps the Windows session safe.
const VERACRYPT_SYSTEM_NOTE: &str = "This is a system drive encrypted by VeraCrypt (a Windows system partition). \
     Writes are encrypted with its key, and the boot loader, the header and everything outside the encrypted \
     partition stay untouched. The password is asked once more before writing starts. Windows must be shut \
     down, not hibernated or fast-started: a volume left that way is refused.";

/// What the volume menu offers for writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOffer {
    /// "Enable writing…".
    Enable,
    /// The same item, greyed; the text is its tooltip.
    Blocked(String),
    /// "Turn writing off".
    TurnOff,
}

/// What [`write_offer`] needs to know of a volume.
pub struct OfferFacts<'a> {
    /// The volume's format name ("HFS+").
    pub format: Option<&'a str>,
    /// The volume can be browsed.
    pub browsable: bool,
    /// The source is a snapshot, not a volume.
    pub snapshot: bool,
    /// Where the volume lies.
    pub group: SourceGroup,
    /// Writing is on.
    pub writing: bool,
    /// Writing is being turned on or off.
    pub busy: bool,
    /// The disk helper is running (a physical disk is written through it).
    pub helper: bool,
}

/// What the menu offers for writing, and why not where it does not.
pub fn write_offer(facts: &OfferFacts<'_>) -> WriteOffer {
    if facts.busy {
        return WriteOffer::Blocked("Working on it".into());
    }
    if facts.writing {
        return WriteOffer::TurnOff;
    }
    if facts.snapshot {
        return WriteOffer::Blocked(
            "A snapshot is a past state of a volume and cannot be written".into(),
        );
    }
    if !facts.browsable {
        return WriteOffer::Blocked("This volume cannot be read, so it cannot be written".into());
    }
    let rebuilt = facts.format.and_then(RebuildFormat::from_name);
    if rebuilt.is_none()
        && !facts
            .format
            .is_some_and(|format| writable_formats().contains(&format))
    {
        return WriteOffer::Blocked(format!(
            "Disk Atlas writes {} volumes only",
            writable_formats().join(", ")
        ));
    }
    if let Some(format) = rebuilt
        && facts.group != SourceGroup::DiskImages
    {
        return WriteOffer::Blocked(format!(
            "Only a {} image file can be written (Disk Atlas rebuilds the file)",
            format.name()
        ));
    }
    match facts.group {
        SourceGroup::DiskImages => WriteOffer::Enable,
        // Windows writes a disk through the helper; Linux and macOS open it themselves (Y3 F3).
        SourceGroup::Disks if facts.helper || !cfg!(windows) => WriteOffer::Enable,
        SourceGroup::Disks => WriteOffer::Blocked("Allow access to disks first".into()),
        SourceGroup::ThisComputer | SourceGroup::Archives => {
            WriteOffer::Blocked("Only a disk or a disk image can be written".into())
        }
    }
}

/// What [`disc_offer`] needs to know of a volume on a disc in a drive.
pub struct DiscFacts<'a> {
    /// The volume's format name ("UDF").
    pub format: Option<&'a str>,
    /// The volume can be browsed.
    pub browsable: bool,
    /// The drive writes discs (its write features, not the media it recognises).
    pub burner: bool,
    /// Writing (a change list) is on.
    pub writing: bool,
    /// Writing is being turned on or off.
    pub busy: bool,
    /// The host is macOS, where no transport can drive a burner yet.
    pub macos: bool,
    /// The row is the whole drive, not a volume on a disc: there is nothing to read, and the
    /// blank disc is looked at when the person says yes (`disc::open_blank` refuses any other).
    pub whole_disk: bool,
}

/// What the volume menu offers on a disc (`y4-writers.md` section 10). Enable writing starts a
/// change list and reaches nothing: only **Burn** writes to the drive. Never through
/// [`write_offer`]: a disc has no device path to open for writing.
pub fn disc_offer(facts: &DiscFacts<'_>) -> WriteOffer {
    if facts.busy {
        return WriteOffer::Blocked("Working on it".into());
    }
    if facts.writing {
        return WriteOffer::TurnOff;
    }
    if facts.macos {
        return WriteOffer::Blocked(
            "Discs cannot be burned on macOS yet: Disk Atlas has no way to drive a burner there"
                .into(),
        );
    }
    if !facts.burner {
        return WriteOffer::Blocked("This drive cannot write discs".into());
    }
    if facts.whole_disk {
        return WriteOffer::Enable;
    }
    if !facts.browsable {
        return WriteOffer::Blocked("This disc cannot be read, so it cannot be written".into());
    }
    if facts.format != Some("UDF") {
        return WriteOffer::Blocked(
            "Disk Atlas adds to UDF discs only; it does not format or erase discs".into(),
        );
    }
    WriteOffer::Enable
}

/// The question and the detail of the alert before writing is enabled. `journaled` is `None`
/// when it could not be read from the volume.
pub fn confirm_text(label: &str, journaled: Option<bool>) -> (String, String) {
    let crash = match journaled {
        Some(true) => "This volume is journaled: a crash is recovered by the journal.",
        Some(false) => "This volume is not journaled: a crash may need First Aid on a Mac.",
        None => "Whether this volume is journaled could not be read.",
    };
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        format!(
            "Disk Atlas will change this disk. Back it up first.\n\n{crash}\n\n\
             macOS\u{2019}s own disk check has not yet signed this writer off."
        ),
    )
}

/// The note about unmounting a disk another system has mounted (Y3 F3), for the
/// confirmation: macOS and Linux unmount the disk while writing is on and mount it again
/// when it is turned off. `None` where the host mounts nothing that is in the way.
pub fn unmount_note() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("macOS will unmount the disk while writing is on.")
    } else if cfg!(target_os = "linux") {
        Some("The disk will be unmounted while writing is on.")
    } else {
        None
    }
}

/// The question and the detail of the alert before writing to an NTFS volume is enabled
/// (design section 11): the log is not used, so a disk removed too early is checked by Windows.
/// `unmount` is the platform's note about unmounting, when the volume is on a disk.
pub fn confirm_text_ntfs(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         Disk Atlas does not use NTFS\u{2019}s log: if the disk is removed while writing, \
         Windows checks it the next time it is connected.\n\n\
         A volume that was formatted or repaired on Linux can look empty when Windows opens \
         it read-only. Connect it to Windows normally once and the files show again.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to an APFS volume is enabled
/// (`y3-apfs-write.md` section 10). `snapshots` is true when the volume has snapshots.
pub fn confirm_text_apfs(label: &str, snapshots: bool, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         APFS keeps the last saved state if the disk is removed while writing: changes from \
         the last second may be lost.\n\n\
         Apple\u{2019}s own check (First Aid) has not yet signed off this writer.",
    );
    if snapshots {
        detail.push_str("\n\nSnapshots on this volume are kept unchanged.");
    }
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to a Btrfs volume is enabled
/// (`y4-writers.md` 8.2): every change is one copy-on-write transaction, so a disk removed
/// mid-write keeps the last committed state and nothing needs replaying.
pub fn confirm_text_btrfs(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         Btrfs keeps the last committed state if the disk is removed while writing: changes \
         still being written are lost, and nothing needs repairing afterwards.\n\n\
         A file in a folder (or a file) set to compress is written compressed with zstd, zlib \
         or LZO, as that setting says; everything else is written as it is.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to an Amiga (OFS or FFS) volume is
/// enabled (`y4-writers.md` 8.4): the bitmap is written first and a file is linked in last, so a
/// cut leaves at worst blocks marked used that nothing reaches, which the next write frees.
pub fn confirm_text_amiga(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk image. Back it up first.\n\n\
         If the write is cut off, the volume keeps the state from before the change or after it. \
         It may keep blocks marked used that nothing uses, and a rename or move that was cut off \
         can hide the item until the next time anything writes to the volume, which puts it back. \
         Volumes with hard links, directory caches (DOS\\4, DOS\\5) or blocks larger than 512 \
         bytes are not written.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to a littlefs volume is enabled
/// (`y4-writers.md` 8.4): every change replaces a whole metadata block or links new blocks in
/// last, so a disk removed mid-write keeps the folder as it was and nothing needs repairing.
pub fn confirm_text_littlefs(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this image or flash dump. Back it up first.\n\n\
         If the write is cut off, the volume keeps the state from before the change or after it, \
         and nothing needs repairing: a move that was interrupted is finished the next time \
         anything writes to the volume (a device's own littlefs may hide one name next to it until \
         then). The device must use littlefs 2.0 or 2.1.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to an ext2, ext3 or ext4 volume is
/// enabled (`y4-writers.md` 5.5): ext3 and ext4 log every change in their journal and ext2 has
/// none, so the text covers both.
pub fn confirm_text_ext(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         ext3 and ext4 keep a journal: if the disk is removed while writing, Linux (or Disk \
         Atlas) replays it at the next mount and changes still being written are lost. ext2 has \
         no journal: after an interruption run e2fsck on Linux.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to an XFS volume is enabled
/// (`y4-writers.md` 6.4): every change is a transaction in XFS's own log, so a disk removed
/// mid-write is put right by Linux (or Disk Atlas) replaying the log at the next mount.
pub fn confirm_text_xfs(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         XFS keeps a log of every change: if the disk is removed while writing, the log is \
         replayed the next time the volume is mounted, here or on Linux. Changes still being \
         written are lost.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to an F2FS volume is enabled
/// (`y4-writers.md` 8.1): every change ends with a new checkpoint, so a disk removed mid-write
/// leaves the last whole checkpoint, which Linux and Disk Atlas read at the next mount.
pub fn confirm_text_f2fs(label: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         F2FS writes new blocks and then a checkpoint that makes them the volume: if the disk is \
         removed while writing, the volume is the one before the change, here or on Linux. \
         Changes still being written are lost.",
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The question and the detail of the alert before writing to a UDF volume is enabled
/// (`y4-writers.md` 7): UDF has no journal; Disk Atlas marks the volume open while it writes
/// and closed when each change is done, and puts it right at the next write if the disk was
/// removed in between. `repair` says the volume was left open by Disk Atlas already.
pub fn confirm_text_udf(label: &str, repair: bool, unmount: Option<&str>) -> (String, String) {
    let mut detail = String::from(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         UDF has no journal. Disk Atlas marks the volume as open while it writes and closes it \
         when each change is done. If the disk is removed in between, Windows, Linux and macOS \
         may report it as not cleanly ejected, and Disk Atlas puts it right the next time it \
         writes to it.",
    );
    if repair {
        detail.push_str(
            "\n\nThis volume was left open by Disk Atlas. It is checked and repaired before \
             the first change.",
        );
    }
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// What the NTFS question adds for a BitLocker volume (design section 11).
const BITLOCKER_NOTE: &str = "The disk stays encrypted: what Disk Atlas writes is encrypted \
     with its BitLocker key. The password is asked once more before writing starts.";

/// The question and the detail of the alert before writing to a FAT12, FAT16, FAT32 or exFAT
/// volume is enabled (`y4-writers.md` 4.3). `name` is "FAT" or "exFAT". Neither has a journal,
/// and a disk removed mid-write is marked not cleanly removed: Disk Atlas then opens it read-only
/// until Windows' disk check has run, so the text says to eject first.
pub fn confirm_text_fat(label: &str, name: &str, unmount: Option<&str>) -> (String, String) {
    let mut detail = format!(
        "Disk Atlas will change this disk. Back it up first.\n\n\
         {name} has no journal: if the disk is pulled out during a write, files being written \
         can be lost, and a Windows disk check repairs the rest.\n\n\
         Eject the disk, or turn writing off, before unplugging it. A disk that was not removed \
         cleanly stays read-only in Disk Atlas until a Windows disk check has run on it."
    );
    if let Some(note) = unmount {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        detail,
    )
}

/// The kind of volume the question is about: which text it gets and which refusals are looked
/// for. One variant per writer row; a new writer adds its variant and the compiler lists every
/// `match` that must answer for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VolumeKind {
    /// HFS, HFS+ and HFSX: the text names the journal and First Aid.
    #[default]
    Hfs,
    /// NTFS: the text names the log Disk Atlas does not use.
    Ntfs,
    /// APFS: the text says what a lost second means.
    Apfs,
    /// Btrfs: the last committed state is kept.
    Btrfs,
    /// XFS: the log is replayed after a crash.
    Xfs,
    /// F2FS: a cut leaves the earlier checkpoint.
    F2fs,
    /// ext2, ext3 and ext4: the text names the journal.
    Ext,
    /// FAT12, FAT16 and FAT32: no journal, Windows' disk check repairs.
    Fat,
    /// exFAT: no journal, Windows' disk check repairs.
    ExFat,
    /// UDF: no journal, the volume is marked open while written.
    Udf,
    /// littlefs: a cut leaves the earlier state.
    Littlefs,
    /// Amiga OFS and FFS: a cut may leave leaked blocks.
    Amiga,
}

impl VolumeKind {
    /// The kind of the volume whose format reads `format` (`FileSystem::info().format`).
    pub fn of(format: &str) -> Self {
        match format {
            "NTFS" => Self::Ntfs,
            "APFS" => Self::Apfs,
            "Btrfs" => Self::Btrfs,
            "XFS" => Self::Xfs,
            "F2FS" => Self::F2fs,
            "ext" => Self::Ext,
            "FAT12" | "FAT16" | "FAT32" => Self::Fat,
            "exFAT" => Self::ExFat,
            "UDF" => Self::Udf,
            name if name.starts_with("littlefs") => Self::Littlefs,
            "AFFS" | "OFS" => Self::Amiga,
            _ => Self::Hfs,
        }
    }
}

/// The alert for the volume `found` describes.
pub fn confirm_text_for(label: &str, found: &Preflight) -> (String, String) {
    if let Some(format) = found.rebuild {
        return super::rebuild::confirm_text(label, format);
    }
    let (question, mut detail) = match found.kind {
        VolumeKind::Ext => confirm_text_ext(label, found.unmount),
        VolumeKind::Xfs => confirm_text_xfs(label, found.unmount),
        VolumeKind::F2fs => confirm_text_f2fs(label, found.unmount),
        VolumeKind::Btrfs => confirm_text_btrfs(label, found.unmount),
        VolumeKind::Apfs => confirm_text_apfs(label, found.snapshots, found.unmount),
        VolumeKind::Ntfs => confirm_text_ntfs(label, found.unmount),
        VolumeKind::Fat => confirm_text_fat(label, "FAT", found.unmount),
        VolumeKind::ExFat => confirm_text_fat(label, "exFAT", found.unmount),
        VolumeKind::Udf => confirm_text_udf(label, found.udf_repair, found.unmount),
        VolumeKind::Littlefs => confirm_text_littlefs(label, found.unmount),
        VolumeKind::Amiga => confirm_text_amiga(label, found.unmount),
        VolumeKind::Hfs => confirm_text(label, found.journaled),
    };
    if found.classic_hfs {
        detail.push_str(
            "\n\nClassic HFS has no journal. If the power fails or the disk is removed while \
             writing, the volume can be left damaged in a way that First Aid or fsck on a Mac \
             cannot always repair.",
        );
    }
    if let Some(encryption) = found.encryption {
        detail.push_str("\n\n");
        detail.push_str(encryption.note());
    }
    if let Some(note) = &found.image_note {
        detail.push_str("\n\n");
        detail.push_str(note);
    }
    if let Some(journal) = &found.journal {
        let _ = write!(
            detail,
            "\n\nIts journal is on \u{201c}{journal}\u{201d}, which is changed too. Keep both \
             connected while writing is on."
        );
    }
    if let Some(kind) = found.layered {
        detail.push_str("\n\n");
        detail.push_str(match kind {
            LayerKind::MdRaid => RAID_NOTE,
            _ => LAYERED_NOTE,
        });
    }
    (question, detail)
}

/// What the question adds for a volume of a RAID set.
const RAID_NOTE: &str = "This volume is part of a Linux RAID set: the disk images the set lies on \
     are changed, and their superblocks are marked as not shut down cleanly until writing is \
     turned off. Do not have the set active on another system while writing is on.";

/// What the question adds for a volume of a volume group.
const LAYERED_NOTE: &str = "This volume is part of an LVM volume group: the disk images the \
     group lies on are changed. Do not have the group active on another system while writing \
     is on.";

/// The attributes bit that marks a journaled HFS+ or HFSX volume.
const JOURNALED_BIT: u32 = 1 << 13;

/// Whether the first eight bytes of the volume header at 1024 (signature, version, attributes)
/// say the volume is journaled; `None` when they are not an HFS+ or HFSX header.
pub fn journaled_from_header(head: &[u8; 8]) -> Option<bool> {
    let [a, b, _, _, w, x, y, z] = *head;
    if !matches!(&[a, b], b"H+" | b"HX") {
        return None;
    }
    Some(u32::from_be_bytes([w, x, y, z]) & JOURNALED_BIT != 0)
}

/// The sentence for a refusal or failure while turning writing on or off.
pub fn write_error_text(error: &Error) -> String {
    match error {
        Error::ReadOnly { reason } => reason.to_string(),
        Error::Unsupported(what) => what.to_string(),
        Error::InvalidName { reason } => reason.to_string(),
        Error::NoSpace { .. } => "There is not enough room on the volume.".to_owned(),
        Error::AccessDenied { .. } => {
            "Disk Atlas is not allowed to write to this disk. Allow access to disks first."
                .to_owned()
        }
        other => other.to_string(),
    }
}

/// Where the bytes of a volume are, for opening them again.
#[derive(Clone)]
pub(super) struct WriteTarget {
    pub(super) path: PathBuf,
    pub(super) group: SourceGroup,
    pub(super) start: u64,
    pub(super) len: u64,
    pub(super) label: SharedString,
    pub(super) format: &'static str,
    pub(super) system: Option<super::SystemKind>,
    /// The volume is one Disk Atlas unlocked: `format` is what is inside (for APFS, APFS
    /// itself), and the bytes on the disk are encrypted.
    pub(super) encryption: Option<Encryption>,
    /// The volume lies in a volume of a set: `start` and `len` are inside that one, and
    /// `path` is the set's made-up path.
    pub(super) set: Option<Box<SetTarget>>,
    /// The journal device of an ext volume that keeps its journal on another device: written
    /// with the volume.
    pub(super) journal: Option<Box<WriteTarget>>,
}

/// What a quick look at the volume found before the question is asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preflight {
    /// The volume's journal bit, when it could be read.
    pub journaled: Option<bool>,
    /// Why writing cannot work at all, found without opening anything for writing.
    pub refused: Option<String>,
    /// What kind of volume it is: which confirmation it gets.
    pub kind: VolumeKind,
    /// The volume is encrypted: it stays so and the password is asked.
    pub encryption: Option<Encryption>,
    /// The UDF volume was left open by Disk Atlas: it is repaired before the first change.
    pub udf_repair: bool,
    /// The APFS volume has snapshots (they are kept unchanged).
    pub snapshots: bool,
    /// The platform's note about unmounting the disk, for a volume on a disk.
    pub unmount: Option<&'static str>,
    /// The image is SquashFS or cramfs: changes are kept until Apply rebuilds the file.
    pub rebuild: Option<RebuildFormat>,
    /// What the image adds to the question: how a compressed or signed DMG is saved (Y4 F6).
    pub image_note: Option<String>,
    /// The volume lies in a volume group or RAID set, on the images of its members.
    pub layered: Option<LayerKind>,
    /// The volume is classic HFS, which has no journal and can be left unrepairable by a cut
    /// (Julian accepted that limit, e1214144610ea3): the question says so.
    pub classic_hfs: bool,
    /// The name of the ext journal device that is written with the volume.
    pub journal: Option<SharedString>,
}

/// Opens what `target` lies on for reading, as the app first did: the disk, the image, or the
/// volume of a set. Blocking.
pub(super) fn open_disk_read(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
) -> EngineResult<Arc<dyn BlockSource>> {
    if let Some(set) = &target.set {
        return set.open_read();
    }
    let path = target.path.as_path();
    match target.group {
        SourceGroup::DiskImages => Ok(image::open(path)?.source),
        _ => match disk_atlas_lib::fs::disc::open_device_source(path) {
            Ok(opened) => Ok(opened),
            Err(denied @ Error::AccessDenied { .. }) => match helper {
                Some(session) => open_through_helper(&session, path),
                None => Err(denied),
            },
            Err(error) => Err(error),
        },
    }
}

/// `text` starting with a capital, as a refusal is shown.
fn sentence(mut text: String) -> String {
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// The quick look before the question: is the image a raw one, and is the volume journaled.
/// Opens for reading only. Blocking.
fn preflight(target: &WriteTarget, helper: Option<Arc<HelperSession>>) -> Preflight {
    let mut found = Preflight::default();
    if let Some(set) = &target.set {
        match set.check_images() {
            Ok(note) => found.image_note = note,
            Err(refusal) => {
                found.refused = Some(sentence(write_error_text(&refusal)));
                return found;
            }
        }
        found.layered = Some(set.key.kind);
    } else if let Some(refusal) = zfs_refusal(target, helper.clone()) {
        found.refused = Some(refusal);
        return found;
    }
    if let Some(format) = RebuildFormat::from_name(target.format) {
        found.rebuild = Some(format);
        found.refused = super::rebuild::refusal(target);
        return found;
    }
    if target.group == SourceGroup::DiskImages
        && let Err(refusal) = disk_atlas_lib::fs::writable::image_write_check(&target.path)
        && matches!(refusal, Error::ReadOnly { .. })
    {
        let mut text = write_error_text(&refusal);
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        found.refused = Some(text);
        return found;
    }
    if target.group == SourceGroup::DiskImages && target.set.is_none() {
        found.image_note = disk_atlas_lib::fs::writable::image_write_note(&target.path);
    }
    found.kind = VolumeKind::of(target.format);
    // APFS looks at its own container below (the writer unlocks a volume when it opens).
    found.encryption = target.encryption.filter(|e| *e == Encryption::Apfs);
    if let Some(encryption) = target.encryption.filter(|e| *e != Encryption::Apfs) {
        // Nothing inside can be looked at without the key: the writable mount runs its own
        // refusals once the password is given. What the container itself says can be read.
        if found.kind == VolumeKind::Hfs && encryption == Encryption::BitLocker {
            found.kind = VolumeKind::Ntfs;
        }
        found.encryption = Some(encryption);
        if target.group == SourceGroup::Disks {
            found.unmount = unmount_note();
        }
        found.refused = match encryption {
            Encryption::Luks => read_refusal(target, helper, writable::luks_write_check),
            Encryption::CoreStorage => read_refusal(target, helper, |source| {
                let volumes = writable::corestorage_write_check(source)?;
                let index = writable::corestorage_pick_volume(&volumes, &target.label)?;
                Ok(volumes[index].refusal.clone())
            }),
            Encryption::BitLocker
            | Encryption::Apfs
            | Encryption::VeraCrypt
            | Encryption::VeraCryptSystem => None,
        };
        return found;
    }
    if found.kind != VolumeKind::Hfs {
        if target.group == SourceGroup::Disks {
            found.unmount = unmount_note();
        }
        match found.kind {
            VolumeKind::Ntfs => found.refused = ntfs_refusal(target, helper),
            VolumeKind::Apfs => {
                let (refused, snapshots) = apfs_refusal(target, helper);
                found.refused = refused;
                found.snapshots = snapshots;
            }
            VolumeKind::Btrfs => {
                found.refused = read_check(target, helper, writable::btrfs_write_check);
            }
            VolumeKind::Ext => match &target.journal {
                Some(journal) => {
                    found.refused = journal_check(target, journal, helper);
                    found.journal = Some(journal.label.clone());
                    if journal.group == SourceGroup::Disks {
                        found.unmount = unmount_note();
                    }
                }
                None => found.refused = read_check(target, helper, writable::ext_write_check),
            },
            VolumeKind::Xfs => {
                found.refused = read_check(target, helper, writable::xfs_write_check)
            }
            VolumeKind::F2fs => {
                found.refused = read_check(target, helper, writable::f2fs_write_check)
            }
            VolumeKind::Fat => {
                found.refused = read_check(target, helper, writable::fat_write_check)
            }
            VolumeKind::ExFat => {
                found.refused = read_check(target, helper, writable::exfat_write_check);
            }
            VolumeKind::Udf => {
                let (refused, repair) = udf_refusal(target, helper);
                found.refused = refused;
                found.udf_repair = repair;
            }
            VolumeKind::Amiga => {
                found.refused = read_check(target, helper, writable::affs_write_check);
            }
            VolumeKind::Littlefs | VolumeKind::Hfs => {}
        }
        return found;
    }
    if target.format == "HFS" {
        // Classic HFS has no journal.
        found.journaled = Some(false);
        found.classic_hfs = true;
        return found;
    }
    let Ok(source) = open_disk_read(target, helper) else {
        return found;
    };
    let mut head = [0u8; 8];
    let at = target.start.checked_add(1024);
    let fits = target.len >= 1032;
    if let (Some(at), true) = (at, fits)
        && source.read_at(at, &mut head).is_ok()
    {
        found.journaled = journaled_from_header(&head);
    }
    found
}

/// Why a disk or image volume with ZFS labels on it cannot be written. `None` when it has none,
/// or could not be looked at (the open itself then says why). Blocking.
fn zfs_refusal(target: &WriteTarget, helper: Option<Arc<HelperSession>>) -> Option<String> {
    if !matches!(target.group, SourceGroup::Disks | SourceGroup::DiskImages) {
        return None;
    }
    let source = open_disk_read(target, helper).ok()?;
    let volume = Slice::new(source, target.start, target.len).ok()?;
    disk_atlas_lib::layer::zfs_write_refusal(&volume)
}

/// Why an NTFS volume cannot be written, found by mounting it read-only and running the
/// writer's own refusals (`Ntfs::check_writable`: version, flags, an unclean log, hibernation,
/// the mirror and the rest). `None` when it passes, or when the volume could not be looked at
/// (the open itself then says why). Blocking.
fn ntfs_refusal(target: &WriteTarget, helper: Option<Arc<HelperSession>>) -> Option<String> {
    let source = open_disk_read(target, helper).ok()?;
    let volume = Slice::new(source, target.start, target.len).ok()?;
    // A volume shown as NTFS whose disk holds ciphertext was unlocked by someone else: Disk
    // Atlas has no key for it.
    if probe_content(&volume).is_ok_and(|content| content == Content::BitLocker) {
        return Some(
            "This BitLocker volume was not unlocked by Disk Atlas, so it cannot write to it".into(),
        );
    }
    let ntfs = match disk_atlas_lib::fs::ntfs::mount(Arc::new(volume)) {
        Ok(ntfs) => ntfs,
        Err(error) => return Some(format!("The volume could not be read: {error}")),
    };
    match ntfs.check_writable() {
        Ok(()) => None,
        Err(error) => {
            let mut text = write_error_text(&error);
            if let Some(first) = text.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            Some(text)
        }
    }
}

/// Why a volume cannot be written: its writer's own refusals (`check` is the format's
/// `*_write_check` of `disk_atlas_lib::fs::writable`), run by reading only. `None` when it passes
/// or the volume could not be looked at (the open itself then says why). Blocking.
fn read_check(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    check: fn(Arc<dyn BlockSource>) -> EngineResult<()>,
) -> Option<String> {
    let source = open_disk_read(target, helper).ok()?;
    let volume = Slice::new(source, target.start, target.len).ok()?;
    match check(Arc::new(volume)) {
        Ok(()) => None,
        Err(error) => {
            let mut text = write_error_text(&error);
            if let Some(first) = text.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            Some(text)
        }
    }
}

/// [`read_check`] for an ext volume and its journal device.
fn journal_check(
    target: &WriteTarget,
    journal: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
) -> Option<String> {
    let volume = |target: &WriteTarget, helper| -> EngineResult<Arc<dyn BlockSource>> {
        let base = open_disk_read(target, helper)?;
        Ok(Arc::new(Slice::new(base, target.start, target.len)?))
    };
    let checked = volume(target, helper.clone()).and_then(|source| {
        writable::ext_write_check_with_journal(source, volume(journal, helper)?)
    });
    match checked {
        Ok(()) => None,
        Err(error) => {
            let mut text = write_error_text(&error);
            if let Some(first) = text.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            Some(text)
        }
    }
}

/// Why an encrypted volume cannot be written, from what its container says without a key
/// (`check` returns the reason, `None` when it may be written). Reads only. `None` as well when
/// the container could not be looked at: the open itself then says why. Blocking.
fn read_refusal(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    check: impl FnOnce(Arc<dyn BlockSource>) -> EngineResult<Option<String>>,
) -> Option<String> {
    let source = open_disk_read(target, helper).ok()?;
    let volume = Slice::new(source, target.start, target.len).ok()?;
    let mut text = check(Arc::new(volume)).ok().flatten()?;
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    Some(text)
}

/// Why a UDF volume cannot be written (the writer's own refusals, run over a view that
/// refuses every write; mounting writes nothing) and whether it will be repaired first.
/// Blocking.
fn udf_refusal(target: &WriteTarget, helper: Option<Arc<HelperSession>>) -> (Option<String>, bool) {
    let Ok(source) = open_disk_read(target, helper) else {
        return (None, false);
    };
    let Ok(volume) = Slice::new(source, target.start, target.len) else {
        return (None, false);
    };
    match disk_atlas_lib::fs::writable::udf_write_check(Arc::new(volume)) {
        Ok(repair) => (None, repair),
        Err(error) => {
            let mut text = write_error_text(&error);
            if let Some(first) = text.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            (Some(text), false)
        }
    }
}

/// Why an APFS volume cannot be written (the writer's own refusals, run over a read-only view
/// of the container), and whether it has snapshots. Reads only. `None` when it passes or the
/// container could not be looked at (the open itself then says why). Blocking.
fn apfs_refusal(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
) -> (Option<String>, bool) {
    use disk_atlas_lib::io::block::Slice;
    let Some(source) = open_disk_read(target, helper).ok() else {
        return (None, false);
    };
    let Ok(volume) = Slice::new(source, target.start, target.len) else {
        return (None, false);
    };
    let volume: Arc<dyn BlockSource> = Arc::new(volume);
    let capital = |mut text: String| {
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        text
    };
    let found = match apfs_write_check(Arc::clone(&volume)) {
        Ok(found) => found,
        Err(error) => return (Some(capital(write_error_text(&error))), false),
    };
    let index = match apfs_pick_volume(&found, &target.label) {
        Ok(index) => index,
        Err(error) => return (Some(capital(write_error_text(&error))), false),
    };
    // A locked volume is refused only until its password is given (the writer unlocks it).
    if let Some(reason) = found
        .get(index)
        .filter(|v| !v.locked)
        .and_then(|v| v.refusal.clone())
    {
        return (Some(capital(reason)), false);
    }
    let snapshots = disk_atlas_lib::fs::apfs::mount(volume)
        .ok()
        .and_then(|volumes| volumes.into_iter().nth(index))
        .and_then(|volume| match volume.state {
            disk_atlas_lib::fs::VolumeState::Ready(fs) => fs.snapshots().ok(),
            _ => None,
        })
        .is_some_and(|list| !list.is_empty());
    (None, snapshots)
}

/// What opening an APFS volume for writing gives back.
struct ApfsOpened {
    handle: Arc<ContainerHandle>,
    /// The volume, written through the container's writer.
    fs: Arc<dyn FileSystem>,
    /// The siblings that now read through the writer, by source.
    siblings: Vec<(SourceId, Arc<dyn FileSystem>)>,
    /// The container was opened by this call.
    new: bool,
}

/// Opens one volume of an APFS container for writing, opening the container when `existing` is
/// `None`. The siblings (the other volumes of the container, by source id and label) are given
/// read views through the writer, so that they never read blocks the writer has since reused.
/// A refusal (container or volume) leaves the disk as it was found. Blocking.
fn open_apfs_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    existing: Option<Arc<ContainerHandle>>,
    siblings: &[(SourceId, String)],
    secret: Option<&str>,
) -> EngineResult<ApfsOpened> {
    let (handle, new) = match existing {
        Some(handle) => (handle, false),
        None => {
            let (bytes, unmounted) = open_target_bytes(target, helper)?;
            match mount_apfs_writable(bytes) {
                Ok(write) => (
                    Arc::new(ContainerHandle {
                        write,
                        open: AtomicUsize::new(0),
                        remount: Mutex::new(unmounted),
                        siblings: Mutex::new(Vec::new()),
                    }),
                    true,
                ),
                Err(error) => {
                    remount(&unmounted);
                    return Err(error);
                }
            }
        }
    };
    let opened = apfs_pick_volume(handle.write.volumes(), &target.label).and_then(|index| {
        // An encrypted volume opens with its password (proved by the caller on a read view
        // first, so a typo never unmounts the disk); one that is not encrypted needs none.
        let locked = handle.write.volumes().get(index).is_some_and(|v| v.locked);
        match secret {
            Some(secret) if locked => handle.write.unlock(index, secret),
            _ => handle.write.volume(index),
        }
    });
    let fs: Arc<dyn FileSystem> = match opened {
        Ok(volume) => volume,
        Err(error) => {
            if new {
                // Nothing was changed: the disk goes back to the host as it was found.
                let _ = handle.write.finish();
                let unmounted = std::mem::take(&mut *ContainerHandle::unlocked(&handle.remount));
                remount(&unmounted);
            }
            return Err(error);
        }
    };
    let mut views = Vec::new();
    if new {
        for (id, label) in siblings {
            let view = apfs_pick_volume(handle.write.volumes(), label)
                .and_then(|index| handle.write.read_volume(index));
            match view {
                Ok(view) => views.push((*id, view as Arc<dyn FileSystem>)),
                Err(_) => {
                    // A sibling that cannot be told apart (two volumes with one name) would
                    // keep reading through a mount made before the writes, whose blocks the
                    // writer reuses: the container is not opened at all.
                    let _ = handle.write.finish();
                    let unmounted =
                        std::mem::take(&mut *ContainerHandle::unlocked(&handle.remount));
                    remount(&unmounted);
                    return Err(Error::ReadOnly {
                        reason: "two volumes of this disk have the same name: rename one on a Mac"
                            .into(),
                    });
                }
            }
        }
    }
    handle.open.fetch_add(1, Ordering::AcqRel);
    Ok(ApfsOpened {
        handle,
        fs,
        siblings: views,
        new,
    })
}

/// Opens the bytes of the volume for writing: an image, a disk through the helper (Windows) or
/// directly (Linux, macOS, where the host's mounts of the disk are unmounted first and
/// returned). Nothing is written. Blocking.
fn open_target_bytes(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
) -> EngineResult<(Arc<dyn BlockTarget>, Vec<PathBuf>)> {
    if let Some(set) = &target.set {
        let volume = set.open_writable()?;
        let bytes: Arc<dyn BlockTarget> = if target.start == 0 && target.len == volume.len() {
            volume
        } else {
            Arc::new(WritableSlice::new(volume, target.start, target.len)?)
        };
        return Ok((bytes, Vec::new()));
    }
    #[allow(unused_mut)] // only the Linux and macOS arm fills it
    let mut unmounted = Vec::new();
    let bytes: Arc<dyn BlockTarget> = match target.group {
        SourceGroup::DiskImages => open_image_writable(&target.path, target.start, target.len)?,
        #[cfg(windows)]
        SourceGroup::Disks => {
            let session = helper.ok_or_else(|| Error::ReadOnly {
                reason: "Allow access to disks first".into(),
            })?;
            let path = target
                .path
                .to_str()
                .ok_or_else(|| Error::unsupported("a disk path that is not text"))?;
            // A VeraCrypt volume has no signature the helper's guard could find: its secret opened it
            // (the caller proved that on a read-only view first), which the helper is told.
            if target.proven_container() {
                Arc::new(session.open_device_writable_container(path, target.start, target.len)?)
            } else {
                Arc::new(session.open_device_writable(path, target.start, target.len)?)
            }
        }
        // Linux and macOS (Y3 F3): the host's mounts of the disk are in the way, so they are
        // unmounted here (the confirmation said so) and mounted again when writing is turned
        // off. A volume that is busy stops the enable with the host's own words.
        #[cfg(not(windows))]
        SourceGroup::Disks => {
            let _ = &helper;
            let (opened, taken) = open_disk_direct(target)?;
            unmounted = taken;
            opened
        }
        SourceGroup::ThisComputer | SourceGroup::Archives => {
            return Err(Error::ReadOnly {
                reason: "only a disk or a disk image can be written".into(),
            });
        }
    };
    Ok((bytes, unmounted))
}

/// The password of an encrypted APFS volume being turned on for writing.
struct ApfsUnlock {
    secret: String,
    /// What unlocked the volume for reading: it proves the password on a read view before the
    /// disk is opened for writing.
    proof: Arc<dyn disk_atlas_lib::fs::LockedVolume>,
    /// The unlock request this belongs to (a cancelled question drops its result).
    request: u64,
}

/// An encrypted volume opened for writing.
struct EncryptedOpened {
    fs: Arc<dyn FileSystem>,
    /// The decrypted volume read-only, for turning writing off.
    reader: Arc<dyn BlockSource>,
    /// Host mounts taken down for the write.
    unmounted: Vec<PathBuf>,
    /// What is inside: NTFS, FAT or exFAT.
    content: Content,
}

/// Opens the BitLocker volume of `target` for writing with `password`. The password is first
/// proven on a read-only view, so a wrong one never opens anything for writing. Nothing is
/// written. Blocking, and slow by design (two key derivations).
fn open_bitlocker_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    password: &str,
) -> EngineResult<EncryptedOpened> {
    let base = open_disk_read(target, helper.clone())?;
    let volume: Arc<dyn BlockSource> = Arc::new(Slice::new(base, target.start, target.len)?);
    let reader = bitlocker::open(volume)?.unlock_source(password)?;
    let content = bitlocker_content(target.format).unwrap_or(Content::Ntfs);
    let (bytes, unmounted) = open_target_bytes(target, helper)?;
    let offset = local_utc_offset_secs();
    match unlock_bitlocker_writable(bytes, password)
        .and_then(|unlocked| mount_bitlocker_writable_as(unlocked, content, offset))
    {
        Ok(fs) => Ok(EncryptedOpened {
            fs,
            reader,
            unmounted,
            content,
        }),
        Err(error) => {
            remount(&unmounted);
            Err(error)
        }
    }
}

/// Opens the encrypted volume of `target` for writing with `secret`, through its own encryption:
/// the secret is first proven on a read-only view (a wrong one opens nothing and unmounts
/// nothing), then the disk is opened and the volume's key encrypts every write. Nothing is
/// written. Blocking, and slow by design (two key derivations).
fn open_encrypted_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    secret: &str,
) -> EngineResult<EncryptedOpened> {
    if let Some(set) = target.set.as_ref().filter(|set| set.sealed()) {
        return open_sealed_set_for_writing(target, set, secret);
    }
    match target.encryption {
        Some(Encryption::Luks) => open_luks_for_writing(target, helper, secret),
        Some(Encryption::CoreStorage) => open_corestorage_for_writing(target, helper, secret),
        Some(Encryption::BitLocker) => open_bitlocker_for_writing(target, helper, secret),
        Some(Encryption::VeraCrypt | Encryption::VeraCryptSystem) => {
            open_veracrypt_for_writing(target, helper, secret)
        }
        // APFS opens through its container (`Sources::enable_apfs`), never through this.
        Some(Encryption::Apfs) | None => Err(Error::ReadOnly {
            reason: "this volume is not opened this way".into(),
        }),
    }
}

/// [`open_bitlocker_for_writing`] for a LUKS1 or LUKS2 volume: any format with a writer inside.
fn open_luks_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    password: &str,
) -> EngineResult<EncryptedOpened> {
    let base = open_disk_read(target, helper.clone())?;
    let volume: Arc<dyn BlockSource> = Arc::new(Slice::new(base, target.start, target.len)?);
    let reader = disk_atlas_lib::crypt::luks::open(volume)?.unlock_source(password)?;
    let (bytes, unmounted) = open_target_bytes(target, helper)?;
    let offset = local_utc_offset_secs();
    let opened = unlock_luks_writable(bytes, password).and_then(|inner| {
        let content = probe_content(&*inner)?;
        Ok((mount_writable(inner, content, offset)?, content))
    });
    match opened {
        Ok((fs, content)) => Ok(EncryptedOpened {
            fs,
            reader,
            unmounted,
            content,
        }),
        Err(error) => {
            remount(&unmounted);
            Err(error)
        }
    }
}

/// [`open_luks_for_writing`] for a volume of a set whose members lie inside LUKS (LVM in LUKS):
/// the password opens each member, and the set is put together on the decrypted bytes. The
/// read-only view is opened first, so a wrong password opens nothing for writing.
fn open_sealed_set_for_writing(
    target: &WriteTarget,
    set: &sets::SetTarget,
    password: &str,
) -> EngineResult<EncryptedOpened> {
    let whole = set.open_read_with(Some(password))?;
    let reader: Arc<dyn BlockSource> = Arc::new(Slice::new(whole, target.start, target.len)?);
    let whole = set.open_writable_with(Some(password))?;
    let bytes: Arc<dyn BlockTarget> =
        Arc::new(WritableSlice::new(whole, target.start, target.len)?);
    let content = probe_content(&*reader)?;
    let fs = mount_writable(bytes, content, local_utc_offset_secs())?;
    Ok(EncryptedOpened {
        fs,
        reader,
        unmounted: Vec::new(),
        content,
    })
}

/// [`open_bitlocker_for_writing`] for a VeraCrypt or TrueCrypt volume: `secret` is a
/// [`disk_atlas_lib::crypt::veracrypt::VeraSecret`] string (password, PIM, keyfile paths and, to protect a hidden
/// volume, its password). Any format with a writer inside.
fn open_veracrypt_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    secret: &str,
) -> EngineResult<EncryptedOpened> {
    use disk_atlas_lib::crypt::veracrypt::{
        self, Options, VeraSecret, mount_veracrypt_protected_writable, mount_veracrypt_writable,
    };
    let secret = VeraSecret::parse(secret)?;
    let system = target.encryption == Some(Encryption::VeraCryptSystem);
    if system && secret.hidden_password.is_some() {
        return Err(Error::unsupported(
            "a system-encrypted drive has no hidden volume to protect",
        ));
    }
    // A system drive is opened whole: its header is in the boot track, outside the partition.
    let options = Options {
        system,
        ..Options::default()
    };
    let base = open_disk_read(target, helper.clone())?;
    // A system drive is read and written through the whole disk; everything else through its partition.
    let (volume, opened): (Arc<dyn BlockSource>, WriteTarget) = if system {
        let size = base.len();
        let whole = WriteTarget {
            start: 0,
            len: size,
            ..target.clone()
        };
        (base, whole)
    } else {
        (
            Arc::new(Slice::new(base, target.start, target.len)?),
            target.clone(),
        )
    };
    // The outer password opens a read view first: a wrong one opens nothing for writing.
    let reader: Arc<dyn BlockSource> = secret.with_credentials(|credentials| {
        let plain = veracrypt::raw::open(volume)?.unlock_source(credentials, &options)?;
        // The data the header names must be the partition the person clicked: the whole disk is open, and
        // this is what keeps every write inside that partition.
        if system && (plain.data_offset() != target.start || plain.len() > target.len) {
            return Err(Error::unsupported(
                "the system-encrypted area is not this partition",
            ));
        }
        Ok(plain as Arc<dyn BlockSource>)
    })?;
    let content = probe_content(&*reader)?;
    let (bytes, unmounted) = open_target_bytes(&opened, helper)?;
    let offset = local_utc_offset_secs();
    let opened = secret.with_both(|outer, hidden| match hidden {
        Some(hidden) => mount_veracrypt_protected_writable(bytes, outer, hidden, &options, offset),
        None => mount_veracrypt_writable(bytes, outer, &options, offset),
    });
    match opened {
        Ok(fs) => Ok(EncryptedOpened {
            fs,
            reader,
            unmounted,
            content,
        }),
        Err(error) => {
            remount(&unmounted);
            Err(error)
        }
    }
}

/// [`open_bitlocker_for_writing`] for a Core Storage volume (HFS+ inside), `secret` being the
/// passphrase or the recovery key.
fn open_corestorage_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    secret: &str,
) -> EngineResult<EncryptedOpened> {
    let base = open_disk_read(target, helper.clone())?;
    let volume: Arc<dyn BlockSource> = Arc::new(Slice::new(base, target.start, target.len)?);
    let volumes = corestorage_write_check(Arc::clone(&volume))?;
    let index = corestorage_pick_volume(&volumes, &target.label)?;
    let reader = corestorage_unlock_source(volume, index, Some(secret))?;
    let content = if target.format == "HFSX" {
        Content::Hfsx
    } else {
        Content::HfsPlus
    };
    let (bytes, unmounted) = open_target_bytes(target, helper)?;
    match mount_corestorage_writable(bytes, index, Some(secret), local_utc_offset_secs()) {
        Ok(fs) => Ok(EncryptedOpened {
            fs,
            reader,
            unmounted,
            content,
        }),
        Err(error) => {
            remount(&unmounted);
            Err(error)
        }
    }
}

/// Opens the volume for writing and mounts it. Blocking.
fn open_for_writing(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
) -> EngineResult<(Arc<dyn FileSystem>, Content, Vec<PathBuf>)> {
    let (bytes, mut unmounted) = open_target_bytes(target, helper.clone())?;
    let opened = match &target.journal {
        // The handles are dropped with the closure, before anything is mounted again.
        Some(journal) => open_target_bytes(journal, helper).and_then(|(journal, more)| {
            unmounted.extend(more);
            let fs = writable::mount_ext_writable_with_journal(bytes, journal)?;
            Ok((fs, Content::Ext))
        }),
        None => probe_content(&*bytes).and_then(|content| {
            Ok((
                mount_writable(bytes, content, local_utc_offset_secs())?,
                content,
            ))
        }),
    };
    match opened {
        Ok((fs, content)) => Ok((fs, content, unmounted)),
        Err(error) => {
            // The disk goes back to the host as it was found.
            remount(&unmounted);
            Err(error)
        }
    }
}

/// Opens the disk of `target` for writing without the helper (Linux and macOS): its mounted
/// volumes are unmounted first and returned for mounting again; on a failure they are mounted
/// again here. Compiled on every system so that it is type-checked everywhere, used only off
/// Windows.
#[cfg_attr(windows, allow(dead_code))]
fn open_disk_direct(target: &WriteTarget) -> EngineResult<(Arc<dyn BlockTarget>, Vec<PathBuf>)> {
    let unmounted = unmount_for_writing(&target.path)?;
    let opened = if target.proven_container() {
        // No signature to find: the secret opened it (proved on a read-only view by the caller).
        device::open_writable_container(&target.path, target.start, target.len)
    } else {
        device::open_writable(&target.path, target.start, target.len)
    };
    match opened {
        Ok(device) => Ok((Arc::new(device), unmounted)),
        Err(error) => {
            remount(&unmounted);
            Err(error)
        }
    }
}

/// Unmounts every volume of the disk `path` that the host has mounted, and returns them for
/// mounting again. One that cannot be unmounted (busy) is an error, and the ones already
/// unmounted are mounted again.
#[cfg_attr(windows, allow(dead_code))]
fn unmount_for_writing(path: &std::path::Path) -> EngineResult<Vec<PathBuf>> {
    let mut done: Vec<PathBuf> = Vec::new();
    for volume in device::mounted_volumes(path)? {
        match device::unmount(&volume.device) {
            Ok(()) => done.push(volume.device),
            Err(error) => {
                remount(&done);
                return Err(error);
            }
        }
    }
    Ok(done)
}

/// Mounts `volumes` again, each as the host chooses; a failure is logged and the rest go on.
pub(super) fn remount(volumes: &[PathBuf]) {
    for volume in volumes {
        if let Err(error) = device::mount(volume) {
            tracing::warn!(%error, volume = %volume.display(), "mounting the volume again failed");
        }
    }
}

/// Mounts the volume read-only again, from fresh bytes (a new cache key, so nothing that was
/// read before the writes is served). Blocking.
pub(super) fn reopen_read_only(
    target: &WriteTarget,
    content: Content,
    helper: Option<Arc<HelperSession>>,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
    merge_sidecars: bool,
) -> Result<Arc<dyn FileSystem>, String> {
    if let Some(journal) = &target.journal {
        let open = |target: &WriteTarget, helper| second_device::open_volume(target, helper, cache);
        let fs = open(target, helper.clone())
            .and_then(|volume| {
                let need = open(journal, helper)?;
                disk_atlas_lib::fs::ext::mount_with_journal(volume, need)
            })
            .map_err(|e| write_error_text(&e))?;
        let fs: Arc<dyn FileSystem> = Arc::new(fs);
        return Ok(if merge_sidecars {
            SidecarFs::wrap(fs)
        } else {
            fs
        });
    }
    let base = open_disk_read(target, helper).map_err(|e| write_error_text(&e))?;
    let plan = VolumePlan {
        label: target.label.to_string(),
        start: target.start,
        len: target.len,
        format: content.format_name(),
        content,
        system: target.system,
        member: None,
    };
    mount_again(base, plan, cache, merge_sidecars)
}

/// [`reopen_read_only`] for an encrypted volume: what is inside (`content`) is mounted from the
/// decrypted `reader`, the one kept when writing was turned on.
fn reopen_unlocked_read_only(
    target: &WriteTarget,
    content: Content,
    reader: Arc<dyn BlockSource>,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
    merge_sidecars: bool,
) -> Result<Arc<dyn FileSystem>, String> {
    let plan = VolumePlan {
        label: target.label.to_string(),
        start: 0,
        len: reader.len(),
        format: target.format,
        content,
        system: target.system,
        member: None,
    };
    mount_again(reader, plan, cache, merge_sidecars)
}

/// Whether the decrypted view kept from before the writes still reads what was written: true
/// for a disk and for images whose blocks do not move (raw, VHD), false for the images that map
/// clusters as they are written (qcow2, sparse images and bundles, DMG), whose reader opened
/// before the writes does not know the new clusters (found in C6 on a Core Storage volume in
/// a qcow2: the big file read back wrong through the kept view, right through a fresh one).
fn reader_stays_fresh(target: &WriteTarget) -> bool {
    // A set inside LUKS is written on raw images only, where blocks stay put (`check_images`).
    if target.set.as_ref().is_some_and(|set| set.sealed()) {
        return true;
    }
    match target.group {
        SourceGroup::DiskImages => matches!(
            writable::image_write_check(&target.path),
            Ok(disk_atlas_lib::image::ImageFormat::Raw | disk_atlas_lib::image::ImageFormat::Vhd)
        ),
        _ => true,
    }
}

/// Mounts the volume `plan` names in `base` through a new cache key, so nothing read before
/// the writes is served.
fn mount_again(
    base: Arc<dyn BlockSource>,
    plan: VolumePlan,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
    merge_sidecars: bool,
) -> Result<Arc<dyn FileSystem>, String> {
    let base = cached(base, cache, "disk").map_err(|why| match why {
        Availability::Failed(text) => text.to_string(),
        _ => "The disk could not be read.".to_owned(),
    })?;
    let fs = mount_volume(&base, plan)
        .into_iter()
        .find_map(|volume| volume.fs)
        .ok_or_else(|| "The volume could not be mounted read-only again.".to_owned())?;
    Ok(if merge_sidecars {
        SidecarFs::wrap(fs)
    } else {
        fs
    })
}

/// The container of a volume that was locked again, as the disk holds it now.
pub(super) struct FreshMount {
    pub(super) target: WriteTarget,
    /// The container's content; `None` for VeraCrypt, which has none (the person said what it is).
    container: Option<Content>,
}

/// What unlocks the encrypted volume of `fresh` as the disk is now: the container is mounted
/// again through a new cache key, so that nothing read before this app's writes is served (the
/// unlocker kept from the first mount reads through the old key). Reads only, no key derivation.
/// Blocking.
pub(super) fn fresh_unlocker(
    fresh: &FreshMount,
    helper: Option<Arc<HelperSession>>,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
) -> Option<Arc<dyn disk_atlas_lib::fs::LockedVolume>> {
    let target = &fresh.target;
    let base = open_disk_read(target, helper).ok()?;
    let base = cached(base, cache, "disk").ok()?;
    let Some(container) = fresh.container else {
        if target.encryption == Some(Encryption::VeraCryptSystem) {
            // Whole drive (the header is in the boot track), and only this partition's bytes may come out.
            let options = disk_atlas_lib::crypt::veracrypt::Options {
                system: true,
                ..Default::default()
            };
            return Some(Arc::new(
                disk_atlas_lib::crypt::veracrypt::VeraCryptLocked::new(base, options)
                    .expect_area(target.start, target.len),
            ));
        }
        let volume: Arc<dyn BlockSource> =
            Arc::new(Slice::new(base, target.start, target.len).ok()?);
        return Some(Arc::new(
            disk_atlas_lib::crypt::veracrypt::VeraCryptLocked::new(volume, Default::default()),
        ));
    };
    let plan = VolumePlan {
        label: target.label.to_string(),
        start: target.start,
        len: target.len,
        format: container.format_name(),
        content: container,
        system: target.system,
        member: None,
    };
    let mut locked: Vec<_> = mount_volume(&base, plan)
        .into_iter()
        .filter_map(|volume| Some((volume.plan.label, volume.locked?)))
        .collect();
    let at = locked
        .iter()
        .position(|(label, _)| label.trim() == target.label.trim())
        .or((locked.len() == 1).then_some(0))?;
    Some(locked.swap_remove(at).1)
}
/// Volumes of a container mounted read-only, by the label the sidebar gives each.
type LabelledVolumes = Vec<(String, Arc<dyn FileSystem>)>;

/// What turning writing off for an APFS volume left behind.
enum Closed {
    /// Other volumes of the container are still under write: this one reads through the writer.
    StillOpen(Arc<dyn FileSystem>),
    /// The container is closed: every volume, mounted read-only from the disk again, by label.
    Whole(LabelledVolumes),
}

/// Mounts the APFS container read-only again, from fresh bytes (a new cache key, so nothing
/// read before the writes is served): every volume it holds, by the label the sidebar gives
/// it. Blocking.
fn reopen_apfs_read_only(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
    merge_sidecars: bool,
) -> Result<LabelledVolumes, String> {
    let base = open_disk_read(target, helper).map_err(|e| write_error_text(&e))?;
    let base = cached(base, cache, "disk").map_err(|why| match why {
        Availability::Failed(text) => text.to_string(),
        _ => "The disk could not be read.".to_owned(),
    })?;
    let plan = VolumePlan {
        label: target.label.to_string(),
        start: target.start,
        len: target.len,
        format: Content::Apfs.format_name(),
        content: Content::Apfs,
        system: target.system,
        member: None,
    };
    let mounted = mount_volume(&base, plan);
    // A container none of whose volumes mounted or came back locked could not be read. One whose volumes
    // are all encrypted is read: they mount locked (no file system), and the caller puts their rows back
    // to "Unlock…".
    if !mounted
        .iter()
        .any(|volume| volume.fs.is_some() || volume.locked.is_some())
    {
        return Err("The volume could not be mounted read-only again.".to_owned());
    }
    Ok(mounted
        .into_iter()
        .filter_map(|volume| {
            let fs = volume.fs?;
            Some((
                volume.plan.label,
                if merge_sidecars {
                    SidecarFs::wrap(fs)
                } else {
                    fs
                },
            ))
        })
        .collect())
}

/// A set of ids in flight, so a second click does nothing.
pub(super) type Busy = HashSet<SourceId>;

/// The writers of the volumes under write.
pub(super) type Writers = HashMap<SourceId, Writing>;

/// The APFS containers open for writing, by disk and the start of the container on it.
pub(super) type Containers = HashMap<(PathBuf, u64), Arc<ContainerHandle>>;

impl Sources {
    /// The write side of the storage or volume `id`: a phone's or camera's, or the one of a
    /// volume writing is on for.
    pub fn writer_of(&self, id: SourceId) -> Option<&PortableWriter> {
        match &self.source(id)?.kind {
            SourceKind::Portable { writer, .. } => writer.as_ref(),
            _ => self.writing.get(&id).map(|writing| &writing.writer),
        }
    }

    /// True while the volume `id` is an NTFS volume with writing on: its permissions can be
    /// edited.
    pub fn writes_ntfs(&self, id: SourceId) -> bool {
        self.writing
            .get(&id)
            .is_some_and(|writing| writing.content == Content::Ntfs)
    }

    /// True while writing is on for a volume of the disk `disk`, or for a set it is part of.
    pub fn disk_is_writing(&self, disk: DiskId) -> bool {
        self.writing.keys().any(|id| {
            self.source(*id).is_some_and(|source| {
                // A blank disc under write is a whole-disk row.
                let (SourceKind::Volume { disk: on, .. } | SourceKind::WholeDisk { disk: on }) =
                    source.kind
                else {
                    return false;
                };
                on == disk
                    || self
                        .disk(on)
                        .and_then(|on| on.set.as_ref())
                        .is_some_and(|set| set.origins.contains(&disk))
            })
        })
    }

    /// True while writing is on for the volume `id`.
    pub fn is_writing(&self, id: SourceId) -> bool {
        self.writing.contains_key(&id)
    }

    /// True while writing is being turned on for the volume `id`: the writer may
    /// check the whole volume first, which takes a while on a full one.
    pub fn writing_starts(&self, id: SourceId) -> bool {
        self.write_starting.contains(&id)
    }

    /// Switches writing off on every volume that has it: the Experimental setting went off.
    /// Goes through the same close path as "Turn writing off".
    pub fn disable_all_writing(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<SourceId> = self.writing.keys().copied().collect();
        let mut done: Vec<SourceId> = Vec::new();
        for id in ids {
            if done.contains(&id) {
                continue;
            }
            // The volumes of one APFS container go together: closing one marks its siblings
            // busy, so a second `disable_writing` would be refused.
            let together = self.apfs_together(id);
            done.extend(together.iter().copied());
            // A SquashFS or cramfs image's unapplied changes go: nothing is written without
            // Experimental features, and the image is as it was.
            self.drop_pending_when_experimental_goes(id, cx);
            self.disable_writing_with(id, together, cx);
        }
    }

    /// What the volume menu offers for `id`.
    pub fn write_offer(&self, id: SourceId, cx: &App) -> Option<WriteOffer> {
        let source = self.source(id)?;
        let (SourceKind::Volume { disk, .. } | SourceKind::WholeDisk { disk }) = source.kind else {
            return None;
        };
        let whole_disk = matches!(source.kind, SourceKind::WholeDisk { .. });
        // Item 15: with Experimental off, writing is not offered at all.
        if !experimental_on(cx) {
            return None;
        }
        // A disc in a drive: Enable writing starts a change list, and only the Burn action
        // writes to the drive (Julian, 2026-12-02: burning happens when the person clicks Burn).
        let drive = self.disk(disk)?;
        if drive.optical {
            return Some(disc_offer(&DiscFacts {
                whole_disk,
                format: self.format_to_write(source),
                browsable: source.availability.is_browsable(),
                burner: drive.burner,
                writing: self.writing.contains_key(&id),
                busy: self.write_busy.contains(&id),
                macos: cfg!(target_os = "macos"),
            }));
        }
        if whole_disk {
            // A whole-disk row of an ordinary disk has no volume to write.
            return None;
        }
        let mut group = drive.group;
        if let (Some(set), SourceKind::Volume { start, .. }) = (&drive.set, &source.kind) {
            let encrypted = self.unlocked_encrypted.contains_key(&id);
            if !self.writing.contains_key(&id)
                && let Err(why) =
                    sets::write_in(set, *start, self.format_to_write(source), encrypted)
            {
                return Some(WriteOffer::Blocked(why));
            }
            // One volume of a group at a time: each writer opens the group's images itself,
            // and two writers on one image that allocates (qcow2, sparse) would each hold
            // their own copy of its tables.
            if !self.writing.contains_key(&id)
                && let Some(other) = self.writing.keys().find_map(|other| {
                    let source = self.source(*other)?;
                    matches!(source.kind, SourceKind::Volume { disk: on, .. } if on == disk)
                        .then(|| source.label.clone())
                })
            {
                return Some(WriteOffer::Blocked(format!(
                    "Writing is on for \u{201c}{other}\u{201d} of this set: turn it off first"
                )));
            }
            // What is written are the images the group lies on.
            group = SourceGroup::DiskImages;
        }
        // An ext volume with its journal elsewhere is written with that device or not at all.
        if !self.writing.contains_key(&id)
            && source.availability.is_browsable()
            && let Some(why) = self.journal_refusal(id, cx)
        {
            return Some(WriteOffer::Blocked(why));
        }
        // And from outside it: two writers on one image, unless they can share it. A journal
        // device is written as its volume is.
        if !self.writing.contains_key(&id) {
            let mine = self.written_places(id);
            if let [volume, journal] = mine[..]
                && sets::opens_an_image_twice(volume, journal)
            {
                return Some(WriteOffer::Blocked(
                    "Its journal is on the same disk image, which cannot be written twice".into(),
                ));
            }
            let others = || {
                self.writing
                    .keys()
                    .chain(&self.write_busy)
                    .filter(|other| **other != id)
            };
            if let Some(other) = others().find_map(|other| {
                let theirs = self.written_places(*other);
                let shared = mine
                    .iter()
                    .any(|one| theirs.iter().any(|two| sets::writes_one_place(*one, *two)));
                shared.then(|| self.source(*other).map(|source| source.label.clone()))?
            }) {
                return Some(WriteOffer::Blocked(format!(
                    "Writing is on for \u{201c}{other}\u{201d}, which writes to the same journal device: turn it off first"
                )));
            }
            if let Some(other) = others().find_map(|other| {
                let theirs = self.written_places(*other);
                let twice = mine.iter().any(|one| {
                    theirs
                        .iter()
                        .any(|two| sets::opens_an_image_twice(*one, *two))
                });
                twice.then(|| self.source(*other).map(|source| source.label.clone()))?
            }) {
                return Some(WriteOffer::Blocked(format!(
                    "Writing is on for \u{201c}{other}\u{201d}, on the same disk image: turn it off first"
                )));
            }
        }
        Some(write_offer(&OfferFacts {
            format: self.format_to_write(source),
            browsable: source.availability.is_browsable(),
            snapshot: source.snapshot.is_some(),
            group,
            writing: self.writing.contains_key(&id),
            busy: self.write_busy.contains(&id),
            helper: DeviceAccess::live_session(cx).is_some(),
        }))
    }

    /// The format writing would be on for `source`: what is inside, for a BitLocker volume
    /// Disk Atlas unlocked.
    pub(super) fn format_to_write<'a>(&self, source: &'a Source) -> Option<&'a str> {
        if let Some((_, inside)) = self.unlocked_encrypted.get(&source.id) {
            return Some(inside);
        }
        source.format.as_ref().map(SharedString::as_str)
    }

    pub(super) fn write_target(&self, id: SourceId) -> Option<WriteTarget> {
        let source: &Source = self.source(id)?;
        let SourceKind::Volume { disk, .. } = source.kind else {
            return None;
        };
        let mut target = volume_target(
            source,
            self.disk(disk)?,
            self.format_to_write(source),
            self.unlocked_encrypted
                .get(&id)
                .map(|(encryption, _)| *encryption),
        )?;
        if target.format == "ext" {
            target.journal = self.journal_target(id).map(Box::new);
        }
        Some(target)
    }

    /// What to mount afresh when the locked volume `id` is unlocked again after this app wrote
    /// its disk (see [`fresh_unlocker`]); `None` when nothing was written since it was listed.
    pub(super) fn fresh_mount(&self, id: SourceId) -> Option<FreshMount> {
        if !self.stale_unlockers.contains(&id) {
            return None;
        }
        let source = self.source(id)?;
        let SourceKind::Volume { disk, .. } = source.kind else {
            return None;
        };
        let disk = self.disk(disk)?;
        let format = source.format.as_ref()?.as_str();
        let container = match format {
            "LUKS" => Some(Content::Luks),
            "Core Storage" => Some(Content::CoreStorage),
            "APFS" => Some(Content::Apfs),
            "BitLocker" => Some(Content::BitLocker),
            "VeraCrypt" | VERACRYPT_SYSTEM => None,
            _ => return None,
        };
        Some(self.fresh_mount_of(source, disk, container, format == VERACRYPT_SYSTEM))
    }

    /// The container of `source` on `disk` as [`fresh_unlocker`] mounts it (a system drive's partition: the
    /// unlock reads the whole disk and insists on the partition's bytes).
    pub(super) fn fresh_mount_of(
        &self,
        source: &Source,
        disk: &Disk,
        container: Option<Content>,
        system_drive: bool,
    ) -> FreshMount {
        let (mut start, len) = match source.kind {
            SourceKind::Volume { start, len, .. } => (start, len),
            _ => (0, disk.size),
        };
        let mut group = disk.group;
        let set = disk
            .set
            .as_ref()
            .and_then(|set| sets::target_in(set, start))
            .map(|(target, offset)| {
                start = offset;
                group = SourceGroup::DiskImages;
                Box::new(target)
            });
        FreshMount {
            target: WriteTarget {
                path: disk.path.clone(),
                group,
                start,
                len,
                label: source.label.clone(),
                format: "",
                system: source.system,
                encryption: system_drive.then_some(Encryption::VeraCryptSystem),
                set,
                journal: None,
            },
            container,
        }
    }

    /// True for a volume of a disk or image that holds data no format recognises and is not
    /// being written: it may be VeraCrypt, which has no signature ("Open as VeraCrypt volume…").
    pub fn can_open_as_veracrypt(&self, id: SourceId) -> bool {
        let Some(source) = self.source(id) else {
            return false;
        };
        let SourceKind::Volume { disk, .. } = source.kind else {
            return false;
        };
        matches!(&source.availability, Availability::Unsupported { format } if format.as_str() == "Unknown")
            && source.snapshot.is_none()
            // Unlocked already, with nothing inside that is recognised.
            && !self.unlocked_keep.iter().any(|(have, _)| *have == id)
            && self.disk(disk).is_some_and(|disk| {
                matches!(disk.group, SourceGroup::Disks | SourceGroup::DiskImages) && !disk.optical
            })
    }

    /// True for the unrecognised volume `id` when it can be a VeraCrypt **system** volume too: a partition of a
    /// disk with a partition map (the header sits in the boot track before it).
    pub fn can_open_as_veracrypt_system(&self, id: SourceId) -> bool {
        self.can_open_as_veracrypt(id)
            && self.source(id).is_some_and(
                |source| matches!(source.kind, SourceKind::Volume { start, .. } if start > 0),
            )
    }

    /// "Open as VeraCrypt volume…": the person says what the unrecognised volume `id` is. Its
    /// row becomes a locked VeraCrypt volume (reads only, on the background executor) and the
    /// unlock sheet asks for the password, the PIM and the keyfiles.
    pub fn open_as_veracrypt(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.can_open_as_veracrypt(id) {
            self.open_as_veracrypt_with(id, false, cx);
        }
    }

    /// "Open as VeraCrypt system volume…": the drive is system-encrypted (Windows booting through VeraCrypt's
    /// boot loader). Its header is in the boot track, so the **whole drive** is what unlocks.
    pub fn open_as_veracrypt_system(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.can_open_as_veracrypt_system(id) {
            self.open_as_veracrypt_with(id, true, cx);
        }
    }

    fn open_as_veracrypt_with(&mut self, id: SourceId, system: bool, cx: &mut Context<Self>) {
        let Some(source) = self.source(id) else {
            return;
        };
        let SourceKind::Volume { disk, .. } = source.kind else {
            return;
        };
        let Some(disk) = self.disk(disk) else {
            return;
        };
        let fresh = self.fresh_mount_of(source, disk, None, system);
        let helper = DeviceAccess::live_session(cx);
        let cache = Arc::clone(&self.cache);
        let format = if system {
            VERACRYPT_SYSTEM
        } else {
            "VeraCrypt"
        };
        cx.spawn(async move |this, cx| {
            let locked = cx
                .background_executor()
                .spawn(async move { fresh_unlocker(&fresh, helper, &cache) })
                .await;
            this.update(cx, |this, cx| match locked {
                Some(locked) => this.become_locked(id, format, locked, cx),
                None => cx.emit(SourcesEvent::Notice {
                    text: "The volume could not be read.".to_owned(),
                    failed: true,
                }),
            })
            .ok();
        })
        .detach();
    }

    /// The label of the volume, for the question.
    pub fn write_label(&self, id: SourceId) -> Option<SharedString> {
        self.source(id).map(|source| source.label.clone())
    }

    /// Looks at the volume before the question is asked, on the background executor: reads
    /// only. `None` when `id` is not a volume that can be written.
    pub fn preflight_write(&self, id: SourceId, cx: &App) -> Option<Task<Preflight>> {
        if self.disc_of(id).is_some() {
            // A disc is looked at when Burn is pressed (`disc::prepare`, reads only); the
            // question before Enable writing is the same for every disc.
            return Some(Task::ready(Preflight {
                rebuild: Some(RebuildFormat::Udf),
                ..Preflight::default()
            }));
        }
        let target = self.write_target(id)?;
        let helper = DeviceAccess::live_session(cx);
        Some(
            cx.background_executor()
                .spawn(async move { preflight(&target, helper) }),
        )
    }

    /// Turns writing on for `id`, after the user said yes. The open runs on the background
    /// executor; on a refusal the volume stays as it was and the footer says why.
    pub fn enable_writing(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.write_offer(id, cx) != Some(WriteOffer::Enable)
            || self.refused_while_reading(id, cx)
        {
            return;
        }
        if self.disc_of(id).is_some() {
            self.enable_disc(id, cx);
            return;
        }
        let Some(target) = self.write_target(id) else {
            return;
        };
        if target.encryption.is_some() {
            // The password is not kept after unlocking: it is asked again, and
            // `submit_write_password` goes on from there.
            self.ask_write_password(id, cx);
            return;
        }
        if let Some(format) = RebuildFormat::from_name(target.format) {
            self.enable_rebuild(id, target, format, cx);
            return;
        }
        let helper = DeviceAccess::live_session(cx);
        if target.format == "APFS" {
            self.enable_apfs(id, target, helper, None, cx);
            return;
        }
        self.write_busy.insert(id);
        self.write_starting.insert(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let journaled = target.journal.is_some();
            let Ok(picked) = this.update(cx, |this, _| this.picked(id)) else {
                return;
            };
            let opened = cx
                .background_executor()
                .spawn(async move { open_for_writing(&target, helper) })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                this.write_starting.remove(&id);
                match opened {
                    // The journal device left while the pair was opened.
                    Ok((fs, _, unmounted))
                        if journaled
                            && (this.picked(id) != picked || this.journal_target(id).is_none()) =>
                    {
                        cx.background_executor()
                            .spawn(async move {
                                if let Some(writer) = PortableWriter::hfs(Arc::clone(&fs))
                                    && let Err(error) = writer.close()
                                {
                                    tracing::warn!(%error, "closing a volume without its journal failed");
                                }
                                drop(fs);
                                remount(&unmounted);
                            })
                            .detach();
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: its journal device is gone."
                            ),
                            failed: true,
                        });
                        cx.notify();
                    }
                    Ok((fs, content, unmounted)) => {
                        this.finish_enable(id, fs, content, unmounted, cx)
                    }
                    Err(error) => {
                        tracing::warn!(%error, "writing could not be enabled");
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: {}",
                                write_error_text(&error)
                            ),
                            failed: true,
                        });
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// True when a job reads from `id`, or from a volume that would share its writer; the
    /// footer then says so. That job's mount is not the writer's, so the writer would not know
    /// what it holds and could reuse the blocks it has yet to read.
    fn refused_while_reading(&mut self, id: SourceId, cx: &mut Context<Self>) -> bool {
        let reading = self
            .apfs_siblings(id)
            .iter()
            .map(|(sibling, _)| *sibling)
            .chain([id])
            .filter_map(|one| self.source(one))
            .any(|source| ReadHold::held(&source.fs));
        if reading {
            let label = self.source(id).map(|source| source.label.clone());
            cx.emit(SourcesEvent::Notice {
                text: format!(
                    "Could not enable writing to \u{201c}{}\u{201d}: a copy is reading from it. \
                     Turn writing on when it has finished, or cancel it.",
                    label.unwrap_or_default()
                ),
                failed: true,
            });
            cx.notify();
        }
        reading
    }

    /// Opens the BitLocker volume `id` for writing with the password the strip collected.
    pub(super) fn submit_write_password(
        &mut self,
        id: SourceId,
        password: String,
        cx: &mut Context<Self>,
    ) {
        let offer = self.write_offer(id, cx);
        let target = (offer == Some(WriteOffer::Enable))
            .then(|| self.write_target(id))
            .flatten();
        let Some(target) = target else {
            // The disk went, the helper stopped or Experimental went off since the question.
            self.volume_ask = None;
            if let Some(WriteOffer::Blocked(why)) = offer {
                cx.emit(SourcesEvent::Notice {
                    text: format!("Could not enable writing: {why}."),
                    failed: true,
                });
            }
            cx.notify();
            return;
        };
        // A job may have started since the question.
        if self.refused_while_reading(id, cx) {
            self.volume_ask = None;
            return;
        }
        if let Some(ask) = self.volume_ask.as_mut() {
            ask.trying = true;
        }
        self.unlock_request = self.unlock_request.wrapping_add(1);
        let request = self.unlock_request;
        let helper = DeviceAccess::live_session(cx);
        if target.encryption == Some(Encryption::Apfs) {
            // The container opens once for all its volumes: its own path, with the password
            // (and the volume this app unlocked it with, to prove it first).
            let proof = self
                .unlocked_keep
                .iter()
                .find(|(have, _)| *have == id)
                .map(|(_, unlocker)| Arc::clone(unlocker));
            match proof {
                Some(proof) => self.enable_apfs(
                    id,
                    target,
                    helper,
                    Some(ApfsUnlock {
                        secret: password,
                        proof,
                        request,
                    }),
                    cx,
                ),
                None => {
                    self.volume_ask = None;
                    cx.notify();
                }
            }
            if let Some(ask) = self.volume_ask.as_mut()
                && !self.write_busy.contains(&id)
            {
                // The container was busy and nothing started: the sheet asks again.
                ask.trying = false;
            }
            return;
        }
        self.write_busy.insert(id);
        self.write_starting.insert(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let opened = cx
                .background_executor()
                .spawn(async move { open_encrypted_for_writing(&target, helper, &password) })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                this.write_starting.remove(&id);
                // Cancelled, or Experimental went off, while the key was derived.
                let wanted = this.unlock_request == request && experimental_on(cx);
                match opened {
                    Ok(opened) if wanted => {
                        this.volume_ask = None;
                        this.finish_enable(id, opened.fs, opened.content, opened.unmounted, cx);
                        if let Some(writing) = this.writing.get_mut(&id) {
                            writing.reader = Some(opened.reader);
                        }
                    }
                    Ok(opened) => {
                        // Nothing was written: let go of the volume and give the disk back.
                        cx.background_executor()
                            .spawn(async move {
                                drop(opened.fs);
                                remount(&opened.unmounted);
                            })
                            .detach();
                    }
                    // A cancelled question says nothing more.
                    Err(_) if !wanted => {}
                    Err(Error::WrongPassword) => {
                        if let Some(ask) = this.volume_ask.as_mut() {
                            ask.wrong = true;
                            ask.trying = false;
                        }
                    }
                    Err(error) => {
                        this.volume_ask = None;
                        tracing::warn!(%error, "writing could not be enabled");
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: {}",
                                write_error_text(&error)
                            ),
                            failed: true,
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn finish_enable(
        &mut self,
        id: SourceId,
        fs: Arc<dyn FileSystem>,
        content: Content,
        remount: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(writer) = PortableWriter::hfs(Arc::clone(&fs)) else {
            return;
        };
        writer.set_bin_context(bin_context(cx));
        let Some(source) = self.items.iter_mut().find(|source| source.id == id) else {
            // The disk went away while it opened: the writer was never written to.
            return;
        };
        let label = source.label.clone();
        ReadHold::carry(&source.fs, &fs);
        source.fs = Arc::clone(&fs);
        // One timer serves every NTFS volume under write.
        let first_ntfs = closes_when_idle(content) && self.ntfs_writers().is_empty();
        self.writing.insert(
            id,
            Writing {
                writer,
                content,
                remount,
                container: None,
                counted: Arc::default(),
                reader: None,
                rebuild: None,
            },
        );
        if first_ntfs {
            self.start_ntfs_idle_closes(cx);
        }
        self.swap_fs_in_windows(id, &fs, cx);
        cx.emit(SourcesEvent::WritingChanged);
        cx.emit(SourcesEvent::Notice {
            text: format!("Writing is on for \u{201c}{label}\u{201d}."),
            failed: false,
        });
        cx.notify();
    }

    fn ntfs_writers(&self) -> Vec<PortableWriter> {
        self.writing
            .values()
            .filter(|writing| closes_when_idle(writing.content))
            .map(|writing| writing.writer.clone())
            .collect()
    }

    /// Clears the dirty bit of every NTFS volume under write that has been quiet for
    /// [`NTFS_IDLE_CLOSE`] (design 4.2), looking once a second. Ends when none is open.
    fn start_ntfs_idle_closes(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let Ok(writers) = this.update(cx, |this, _| this.ntfs_writers()) else {
                    break;
                };
                if writers.is_empty() {
                    break;
                }
                cx.background_executor()
                    .spawn(async move {
                        for writer in writers {
                            if let Err(error) = writer.close_if_idle(NTFS_IDLE_CLOSE) {
                                tracing::warn!(%error, "marking an idle NTFS volume clean failed");
                            }
                        }
                    })
                    .await;
            }
        })
        .detach();
    }

    /// Turns writing off for `id`: the writer is closed (everything written out, the volume
    /// marked cleanly unmounted) on the background executor, then the volume is mounted
    /// read-only again. A failure keeps writing on and says why.
    pub fn disable_writing(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.copy_reads_an_apfs_writer(id) {
            let label = self
                .write_target(id)
                .map(|target| target.label)
                .unwrap_or_default();
            cx.emit(SourcesEvent::Notice {
                text: format!(
                    "Could not turn writing off for \u{201c}{label}\u{201d}: a copy is reading \
                     from this volume. Turn it off when the copy has finished, or cancel it"
                ),
                failed: true,
            });
            return;
        }
        self.disable_writing_with(id, Vec::new(), cx);
    }

    /// True when turning writing off for `id` would close an APFS writer a copy reads through:
    /// that ends the streams of every volume of the container, so the copy would fail.
    fn copy_reads_an_apfs_writer(&self, id: SourceId) -> bool {
        let in_a_container = self
            .writing
            .get(&id)
            .is_some_and(|writing| writing.container.is_some());
        // While another volume of the container is written, the writer stays.
        in_a_container
            && self.apfs_together(id).is_empty()
            && self
                .apfs_siblings(id)
                .iter()
                .map(|(sibling, _)| *sibling)
                .chain([id])
                .filter_map(|one| self.source(one))
                .any(|source| ReadHold::held(&source.fs))
    }

    /// The other volumes under write that share `id`'s APFS container writer.
    fn apfs_together(&self, id: SourceId) -> Vec<SourceId> {
        let Some(handle) = self.writing.get(&id).and_then(|w| w.container.clone()) else {
            return Vec::new();
        };
        self.writing
            .iter()
            .filter(|(other, w)| {
                **other != id
                    && w.container
                        .as_ref()
                        .is_some_and(|c| Arc::ptr_eq(c, &handle))
            })
            .map(|(other, _)| *other)
            .collect()
    }

    /// [`Self::disable_writing`], also turning off the volumes in `together` (the others of
    /// an APFS container, when the whole container goes).
    fn disable_writing_with(
        &mut self,
        id: SourceId,
        together: Vec<SourceId>,
        cx: &mut Context<Self>,
    ) {
        if self.write_busy.contains(&id) {
            return;
        }
        if self.discs.contains_key(&id) {
            self.disable_disc(id, cx);
            return;
        }
        let (Some(writing), Some(target)) = (self.writing.get(&id), self.write_target(id)) else {
            return;
        };
        if writing.container.is_some() {
            self.disable_apfs(id, target, together, cx);
            return;
        }
        let (writer, content) = (writing.closer(), writing.content);
        // The decrypted view kept when writing was turned on reads through a source opened before
        // the writes: an image that maps clusters as they are written (qcow2, sparse) would
        // serve stale blocks through it, so such a volume locks again instead.
        let reader = writing
            .reader
            .clone()
            .filter(|_| reader_stays_fresh(&target));
        let relock = writing.reader.is_some() && reader.is_none();
        let helper = DeviceAccess::live_session(cx);
        let cache = Arc::clone(&self.cache);
        let merge_sidecars = cx
            .try_global::<crate::state::settings::Settings>()
            .is_none_or(|settings| settings.bool_of("merge_sidecars"));
        self.write_busy.insert(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let done = cx
                .background_executor()
                .spawn(async move {
                    writer.close().map_err(|e| write_error_text(&e))?;
                    if relock {
                        return Ok(None);
                    }
                    match reader {
                        Some(reader) => reopen_unlocked_read_only(
                            &target,
                            content,
                            reader,
                            &cache,
                            merge_sidecars,
                        ),
                        None => reopen_read_only(&target, content, helper, &cache, merge_sidecars),
                    }
                    .map(Some)
                })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                match done {
                    Ok(fs) => this.finish_disable(id, fs, cx),
                    Err(text) => {
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not turn writing off for \u{201c}{label}\u{201d}: {text}"
                            ),
                            failed: true,
                        });
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The writer is closed: `fs` is the volume mounted read-only again, or `None` when the volume
    /// locks again (see [`Self::disable_writing_with`]).
    pub(super) fn finish_disable(
        &mut self,
        id: SourceId,
        fs: Option<Arc<dyn FileSystem>>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.items.iter_mut().find(|source| source.id == id) else {
            return;
        };
        let label = source.label.clone();
        if let Some(fs) = &fs {
            ReadHold::carry(&source.fs, fs);
            source.fs = Arc::clone(fs);
            // Before the writing goes: a SquashFS or cramfs view's windows are found again by name.
            self.swap_fs_in_windows(id, fs, cx);
        }
        // The writer is closed: letting go of it here does no writing.
        // The writer is closed and its handle goes with it; only then can the host mount the
        // volumes it lost to the write (Linux, macOS). Mounting may wait on the host: not here.
        let writing = self.writing.remove(&id);
        if fs.is_none() {
            // The volume asks for its password again: the writer's file system goes with its row.
            self.relock(id, cx);
        }
        if let Some(Writing { remount, .. }) = writing
            && !remount.is_empty()
        {
            cx.background_executor()
                .spawn(async move { self::remount(&remount) })
                .detach();
        }
        cx.emit(SourcesEvent::WritingChanged);
        // The volume changed under its search index: it is built again.
        cx.emit(SourcesEvent::VolumeWritten(id));
        cx.emit(SourcesEvent::Notice {
            text: if fs.is_none() {
                format!("Writing is off for \u{201c}{label}\u{201d}. It is locked again.")
            } else {
                format!("Writing is off for \u{201c}{label}\u{201d}.")
            },
            failed: false,
        });
        cx.notify();
    }

    /// The other volumes of the container `id` is a volume of: same disk, same start, each
    /// with the label it is picked by. Snapshots and unreadable volumes are left out.
    fn apfs_siblings(&self, id: SourceId) -> Vec<(SourceId, String)> {
        let Some(source) = self.source(id) else {
            return Vec::new();
        };
        let SourceKind::Volume { disk, start, .. } = source.kind else {
            return Vec::new();
        };
        self.items
            .iter()
            .filter(|other| other.id != id && other.snapshot.is_none())
            .filter(|other| other.availability.is_browsable())
            .filter(|other| {
                matches!(other.kind,
                    SourceKind::Volume { disk: d, start: s, .. } if d == disk && s == start)
            })
            .map(|other| (other.id, other.label.to_string()))
            .collect()
    }

    /// True when another volume of `id`'s disk is under write through an APFS container writer.
    pub(super) fn container_under_write(&self, id: SourceId) -> bool {
        let Some(&SourceKind::Volume { disk, start, .. }) = self.source(id).map(|s| &s.kind) else {
            return false;
        };
        self.items.iter().any(|other| {
            other.id != id
                && matches!(other.kind,
                    SourceKind::Volume { disk: d, start: s, .. } if d == disk && s == start)
                && self
                    .writing
                    .get(&other.id)
                    .is_some_and(|writing| writing.container.is_some())
        })
    }

    /// Forgets the containers no volume under write uses any more.
    pub(super) fn prune_containers(&mut self) {
        let writing = &self.writing;
        self.apfs_containers.retain(|_, handle| {
            writing
                .values()
                .any(|w| w.container.as_ref().is_some_and(|c| Arc::ptr_eq(c, handle)))
        });
    }

    /// Turns writing on for an APFS volume: the container opens once, all its volumes share
    /// the writer, and the other volumes read through it from then on. `unlock` is the password
    /// of an encrypted volume (Y4 C6): proved on a read view first, then the writer unlocks it.
    fn enable_apfs(
        &mut self,
        id: SourceId,
        target: WriteTarget,
        helper: Option<Arc<HelperSession>>,
        unlock: Option<ApfsUnlock>,
        cx: &mut Context<Self>,
    ) {
        let key = (target.path.clone(), target.start);
        let mut siblings = self.apfs_siblings(id);
        // Another encrypted volume of the container that this app unlocked has no key in the
        // writer: it would keep reading through a mount made before the writes, whose blocks
        // the writer reuses. It locks again (its password is asked again afterwards).
        let encrypted: Vec<SourceId> = siblings
            .iter()
            .map(|(sibling, _)| *sibling)
            .filter(|sibling| self.unlocked_keep.iter().any(|(have, _)| have == sibling))
            .collect();
        siblings.retain(|(sibling, _)| !encrypted.contains(sibling));
        let mut family: Vec<SourceId> = siblings.iter().map(|(sibling, _)| *sibling).collect();
        family.extend(encrypted.iter().copied());
        family.push(id);
        // One writer per container: while one volume is being turned on or off, its siblings
        // wait (the offer says "Working on it").
        if family.iter().any(|one| self.write_busy.contains(one)) {
            return;
        }
        let existing = self.apfs_containers.get(&key).cloned();
        if existing.is_some() && !encrypted.is_empty() {
            self.volume_ask = None;
            cx.emit(SourcesEvent::Notice {
                text: "Lock the other encrypted volumes of this disk first.".to_owned(),
                failed: true,
            });
            cx.notify();
            return;
        }
        self.write_busy.extend(family.iter().copied());
        self.write_starting.extend(family.iter().copied());
        let request = unlock.as_ref().map(|unlock| unlock.request);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let opened = cx
                .background_executor()
                .spawn(async move {
                    if let Some(unlock) = &unlock {
                        // Two key derivations by design; a wrong password stops here, before
                        // the disk is opened for writing.
                        drop(unlock.proof.unlock(&unlock.secret)?);
                    }
                    open_apfs_for_writing(
                        &target,
                        helper,
                        existing,
                        &siblings,
                        unlock.as_ref().map(|unlock| unlock.secret.as_str()),
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                for one in &family {
                    this.write_busy.remove(one);
                    this.write_starting.remove(one);
                }
                // Cancelled while the key was derived: the volume is given back as it was.
                let wanted = request
                    .is_none_or(|request| this.unlock_request == request && experimental_on(cx));
                match opened {
                    Ok(opened) if wanted => {
                        this.volume_ask = None;
                        this.finish_enable_apfs(id, key, opened, cx);
                        for sibling in encrypted {
                            this.relock(sibling, cx);
                        }
                    }
                    Ok(opened) => this.abandon_apfs(opened, cx),
                    Err(_) if !wanted => {}
                    Err(Error::WrongPassword) => {
                        if let Some(ask) = this.volume_ask.as_mut() {
                            ask.wrong = true;
                            ask.trying = false;
                        }
                        cx.notify();
                    }
                    Err(error) => {
                        this.volume_ask = None;
                        tracing::warn!(%error, "writing could not be enabled");
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: {}",
                                write_error_text(&error)
                            ),
                            failed: true,
                        });
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// An APFS volume was opened for writing and then not wanted (the question was cancelled):
    /// nothing was written, the container closes again when this call opened it.
    fn abandon_apfs(&mut self, opened: ApfsOpened, cx: &mut Context<Self>) {
        let ApfsOpened { handle, .. } = opened;
        if handle.open.fetch_sub(1, Ordering::AcqRel) == 1 {
            cx.background_executor()
                .spawn(async move {
                    if let Err(error) = handle.write.finish() {
                        tracing::warn!(%error, "closing an APFS container that was not used failed");
                    }
                    let unmounted =
                        std::mem::take(&mut *ContainerHandle::unlocked(&handle.remount));
                    self::remount(&unmounted);
                })
                .detach();
        }
    }

    fn finish_enable_apfs(
        &mut self,
        id: SourceId,
        key: (PathBuf, u64),
        opened: ApfsOpened,
        cx: &mut Context<Self>,
    ) {
        let ApfsOpened {
            handle,
            fs,
            siblings,
            new,
        } = opened;
        let writer = PortableWriter::hfs(Arc::clone(&fs));
        let source_is_there = self.items.iter().any(|source| source.id == id);
        let Some(writer) = writer.filter(|_| source_is_there) else {
            // The disk went away while it opened, or the volume has no write side: it was
            // never written to. Close the container again if this call opened it.
            if handle.open.fetch_sub(1, Ordering::AcqRel) == 1 {
                if let Err(error) = handle.write.finish() {
                    tracing::warn!(%error, "closing an APFS container that was not used failed");
                }
                let unmounted = std::mem::take(&mut *ContainerHandle::unlocked(&handle.remount));
                cx.background_executor()
                    .spawn(async move { self::remount(&unmounted) })
                    .detach();
            }
            return;
        };
        let was_empty = self.apfs_containers.is_empty();
        if new {
            self.apfs_containers.insert(key, Arc::clone(&handle));
        }
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            ReadHold::carry(&source.fs, &fs);
            source.fs = Arc::clone(&fs);
        }
        let label = self
            .source(id)
            .map(|source| source.label.clone())
            .unwrap_or_default();
        self.writing.insert(
            id,
            Writing {
                writer,
                content: Content::Apfs,
                remount: Vec::new(),
                container: Some(Arc::clone(&handle)),
                counted: Arc::default(),
                reader: None,
                rebuild: None,
            },
        );
        self.swap_fs_in_windows(id, &fs, cx);
        for (sibling, view) in siblings {
            if let Some(source) = self.items.iter_mut().find(|source| source.id == sibling) {
                ReadHold::carry(&source.fs, &view);
                source.fs = Arc::clone(&view);
                ContainerHandle::unlocked(&handle.siblings).push(sibling);
                self.swap_fs_in_windows(sibling, &view, cx);
            }
        }
        if was_empty {
            self.start_apfs_commits(cx);
        }
        cx.emit(SourcesEvent::WritingChanged);
        cx.emit(SourcesEvent::Notice {
            text: format!("Writing is on for \u{201c}{label}\u{201d}."),
            failed: false,
        });
        cx.notify();
    }

    /// Commits the open transactions of the containers under write once a second (design
    /// section 2: after 1 second of open changes), so that a single rename or new folder is on
    /// the disk soon without anything waiting for it. Ends when no container is open.
    fn start_apfs_commits(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let Ok(handles) = this.update(cx, |this, _| {
                    this.apfs_containers.values().cloned().collect::<Vec<_>>()
                }) else {
                    break;
                };
                if handles.is_empty() {
                    break;
                }
                cx.background_executor()
                    .spawn(async move {
                        for handle in handles {
                            if let Err(error) = handle.commit_if_due() {
                                tracing::warn!(%error, "committing an APFS container failed");
                            }
                        }
                    })
                    .await;
            }
        })
        .detach();
    }

    /// Turns writing off for an APFS volume. The last volume of a container closes the
    /// container (commit, then the volumes read from the disk again); another one goes back
    /// to a read view through the writer that stays open.
    fn disable_apfs(
        &mut self,
        id: SourceId,
        target: WriteTarget,
        together: Vec<SourceId>,
        cx: &mut Context<Self>,
    ) {
        let Some(writing) = self.writing.get(&id) else {
            return;
        };
        let (closer, Some(handle)) = (writing.closer(), writing.container.clone()) else {
            return;
        };
        let others: Vec<Closer> = together
            .iter()
            .filter_map(|one| self.writing.get(one).map(Writing::closer))
            .collect();
        let siblings = self.apfs_siblings(id);
        let mut family: Vec<SourceId> = siblings.iter().map(|(sibling, _)| *sibling).collect();
        family.push(id);
        if family.iter().any(|one| self.write_busy.contains(one)) {
            return;
        }
        let helper = DeviceAccess::live_session(cx);
        let cache = Arc::clone(&self.cache);
        let merge_sidecars = cx
            .try_global::<crate::state::settings::Settings>()
            .is_none_or(|settings| settings.bool_of("merge_sidecars"));
        self.write_busy.extend(family.iter().copied());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let done = cx
                .background_executor()
                .spawn(async move {
                    for one in others.iter().chain(std::iter::once(&closer)) {
                        one.close().map_err(|e| write_error_text(&e))?;
                    }
                    if handle.open.load(Ordering::Acquire) > 0 {
                        // Other volumes of the container stay under write: this one reads
                        // through the writer.
                        let index = apfs_pick_volume(handle.write.volumes(), &target.label)
                            .map_err(|e| write_error_text(&e))?;
                        let view = handle
                            .write
                            .read_volume(index)
                            .map_err(|e| write_error_text(&e))?;
                        Ok(Closed::StillOpen(view as Arc<dyn FileSystem>))
                    } else {
                        reopen_apfs_read_only(&target, helper, &cache, merge_sidecars)
                            .map(Closed::Whole)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                for one in &family {
                    this.write_busy.remove(one);
                }
                match done {
                    Ok(closed) => this.finish_disable_apfs(id, together, closed, cx),
                    Err(text) => {
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not turn writing off for \u{201c}{label}\u{201d}: {text}"
                            ),
                            failed: true,
                        });
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn finish_disable_apfs(
        &mut self,
        id: SourceId,
        together: Vec<SourceId>,
        closed: Closed,
        cx: &mut Context<Self>,
    ) {
        let label = self
            .source(id)
            .map(|source| source.label.clone())
            .unwrap_or_default();
        let Some(writing) = self.writing.remove(&id) else {
            return;
        };
        let mut changed = vec![id];
        // The volumes closed with it leave the list of volumes under write too; they get their
        // read mounts back with the whole container below.
        for one in &together {
            self.writing.remove(one);
        }
        match closed {
            Closed::StillOpen(view) => {
                // It reads through the writer that stays open: when the container closes, it
                // is mounted from the disk again with the siblings.
                if let Some(handle) = &writing.container {
                    ContainerHandle::unlocked(&handle.siblings).push(id);
                }
                self.put_fs(id, view, cx);
            }
            Closed::Whole(volumes) => {
                let handle = writing.container.clone();
                let mut siblings = handle
                    .as_ref()
                    .map(|h| std::mem::take(&mut *ContainerHandle::unlocked(&h.siblings)))
                    .unwrap_or_default();
                for one in &together {
                    if !siblings.contains(one) {
                        siblings.push(*one);
                    }
                }
                for one in std::iter::once(id).chain(siblings.iter().copied()) {
                    let name = self.source(one).map(|source| source.label.to_string());
                    let found = volumes
                        .iter()
                        .find(|(on, _)| Some(on) == name.as_ref())
                        .map(|(_, fs)| Arc::clone(fs));
                    if let Some(fs) = found {
                        self.put_fs(one, fs, cx);
                    } else if self.can_lock(one) {
                        // An encrypted volume mounts locked from the disk: it asks for its
                        // password again (its writer view goes with the closed container).
                        self.relock(one, cx);
                    }
                }
                changed.extend(siblings);
                if let Some(handle) = handle {
                    let unmounted =
                        std::mem::take(&mut *ContainerHandle::unlocked(&handle.remount));
                    if !unmounted.is_empty() {
                        // The writer's last handle goes first: only then can the host mount
                        // the volumes it lost to the write.
                        cx.background_executor()
                            .spawn(async move { self::remount(&unmounted) })
                            .detach();
                    }
                }
            }
        }
        drop(writing);
        self.prune_containers();
        cx.emit(SourcesEvent::WritingChanged);
        for one in changed {
            // The volume changed under its search index: it is built again.
            cx.emit(SourcesEvent::VolumeWritten(one));
        }
        cx.emit(SourcesEvent::Notice {
            text: format!("Writing is off for \u{201c}{label}\u{201d}."),
            failed: false,
        });
        cx.notify();
    }

    /// Gives the source `id` the filesystem `fs` and points its windows at it.
    fn put_fs(&mut self, id: SourceId, fs: Arc<dyn FileSystem>, cx: &mut Context<Self>) {
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            ReadHold::carry(&source.fs, &fs);
            source.fs = Arc::clone(&fs);
            self.swap_fs_in_windows(id, &fs, cx);
        }
    }

    /// Points every window that shows `id` at its new filesystem, and has it list its folder
    /// again.
    pub(super) fn swap_fs_in_windows(
        &mut self,
        id: SourceId,
        fs: &Arc<dyn FileSystem>,
        cx: &mut Context<Self>,
    ) {
        self.navigations.retain(|weak| weak.upgrade().is_some());
        let windows: Vec<gpui::Entity<Navigation>> = self
            .navigations
            .iter()
            .filter_map(gpui::WeakEntity::upgrade)
            .collect();
        // A SquashFS or cramfs image under write swaps between its reader and a pending view,
        // whose node ids differ: those windows find their folders again by name.
        let by_name = self.rebuilt_image(id);
        for navigation in windows {
            navigation.update(cx, |navigation, cx| {
                if by_name {
                    navigation.rebase(id, fs, cx);
                } else {
                    navigation.swap_fs(id, fs, cx);
                }
            });
        }
        self.reopen_snapshots(id, fs, cx);
    }

    /// Opens the snapshots of `volume` that are open again, from `fs`, its new filesystem. A
    /// snapshot is read through the volume's maps, which writing copies and reuses: one held
    /// on the view from before would come to read other blocks.
    pub(in crate::state) fn reopen_snapshots(
        &mut self,
        volume: SourceId,
        fs: &Arc<dyn FileSystem>,
        cx: &mut Context<Self>,
    ) {
        let open: Vec<(SourceId, u64)> = self
            .items
            .iter()
            .filter(|source| source.availability.is_browsable())
            .filter_map(|source| {
                let of = source.snapshot.filter(|of| of.volume == volume)?;
                Some((source.id, of.id))
            })
            .collect();
        if open.is_empty() {
            return;
        }
        let fs = Arc::clone(fs);
        cx.spawn(async move |this, cx| {
            let reader = Arc::clone(&fs);
            let opened = cx
                .background_executor()
                .spawn_caught("snapshot reopen", async move {
                    open.into_iter()
                        .map(|(source, id)| (source, reader.open_snapshot(id)))
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
            this.update(cx, |this, cx| {
                // The volume moved on again: the reopening for that one does it.
                if !this.source(volume).is_some_and(|v| Arc::ptr_eq(&v.fs, &fs)) {
                    return;
                }
                for (source, opened) in opened {
                    match opened {
                        Ok(snapshot) => this.put_fs(source, snapshot, cx),
                        Err(error) => this.fail_snapshot(source, &error),
                    }
                }
                cx.emit(SourcesEvent::Changed);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Takes the writers of the volumes of `disk` out of the list, for a closing that is done
    /// by the caller on the background executor (eject).
    pub(super) fn take_writers_of(&mut self, ids: &[SourceId]) -> Vec<Closer> {
        let mut taken = Vec::new();
        for id in ids {
            if let Some(writing) = self.writing.remove(id) {
                taken.push(writing.closer());
            }
        }
        self.prune_containers();
        taken
    }

    /// Takes the writer of `id` alone, with the host volumes to mount again once it has closed:
    /// its journal device left, and the volume itself stays.
    pub(super) fn take_writer_with_mounts(
        &mut self,
        id: SourceId,
    ) -> Option<(Closer, Vec<PathBuf>)> {
        let writing = self.writing.remove(&id)?;
        let closer = writing.closer();
        let remount = writing.remount;
        self.prune_containers();
        Some((closer, remount))
    }

    /// Closes every writer on the background executor when the app quits. The returned future
    /// ends when they have closed; GPUI waits for it only for its short shutdown time.
    pub(super) fn close_on_quit(
        &mut self,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = ()> + use<> {
        // The writings leave the list, so that the writers' last references end in the task:
        // the host can mount the disk's volumes again (Linux, macOS) only after the handle
        // is gone. Nothing reads them after quitting.
        let writings: Vec<Writing> = self.writing.drain().map(|(_, writing)| writing).collect();
        let task = (!writings.is_empty()).then(|| {
            cx.background_executor().spawn(async move {
                for writing in writings {
                    let closer = writing.closer();
                    if let Err(error) = closer.close() {
                        tracing::warn!(%error, "closing a volume on quit failed");
                    }
                    let mut remount = writing.remount;
                    if let Some(container) = &writing.container
                        && container.open.load(Ordering::Acquire) == 0
                    {
                        remount.append(&mut ContainerHandle::unlocked(&container.remount));
                    }
                    drop(closer);
                    drop(writing.container);
                    drop(writing.writer);
                    self::remount(&remount);
                }
            })
        });
        async move {
            if let Some(task) = task {
                task.await;
            }
        }
    }
}

/// Forgets the writers of the sources in `ids` (their disk is gone).
pub(super) fn forget(writers: &mut Writers, ids: &[SourceId]) {
    writers.retain(|id, _| !ids.contains(id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amiga_volumes_get_their_own_confirmation() {
        for format in ["AFFS", "OFS"] {
            assert_eq!(VolumeKind::of(format), VolumeKind::Amiga);
        }
        let (question, detail) = confirm_text_amiga("Work", None);
        assert!(question.contains("Work"));
        assert!(detail.contains("hard links") && detail.contains("512"));
    }

    fn apfs_handle() -> Arc<ContainerHandle> {
        let write = mount_apfs_writable(atlas_apfs::testing::fixture_target()).unwrap();
        Arc::new(ContainerHandle {
            write,
            open: AtomicUsize::new(0),
            remount: Mutex::new(Vec::new()),
            siblings: Mutex::new(Vec::new()),
        })
    }

    /// A volume of `handle` under write, as `finish_enable_apfs` makes one.
    fn apfs_writing(handle: &Arc<ContainerHandle>) -> (Writing, Arc<dyn FileSystem>) {
        let fs: Arc<dyn FileSystem> = handle.write.volume(0).unwrap();
        handle.open.fetch_add(1, Ordering::AcqRel);
        let writing = Writing {
            writer: PortableWriter::hfs(Arc::clone(&fs)).unwrap(),
            content: Content::Apfs,
            remount: Vec::new(),
            container: Some(Arc::clone(handle)),
            counted: Arc::default(),
            reader: None,
            rebuild: None,
        };
        (writing, fs)
    }

    #[test]
    fn the_container_closes_with_its_last_volume_and_a_retry_counts_once() {
        let handle = apfs_handle();
        let (first, fs) = apfs_writing(&handle);
        let (second, _) = apfs_writing(&handle);
        assert_eq!(handle.open.load(Ordering::Acquire), 2);
        let root = fs.root();
        let make = |name: &str| {
            fs.writer()
                .unwrap()
                .create_dir(root, name, &disk_atlas_lib::fs::NewTimes::default())
        };
        assert!(make("before").is_ok());
        // The first volume off leaves the container open for the other.
        first.closer().close().unwrap();
        first.closer().close().unwrap(); // a retry counts once
        assert_eq!(handle.open.load(Ordering::Acquire), 1);
        assert!(make("while the other is on").is_ok());
        // The last one finishes the container: nothing writes after it.
        second.closer().close().unwrap();
        assert_eq!(handle.open.load(Ordering::Acquire), 0);
        assert!(make("after").is_err());
        // What was written is on the disk as it was committed.
        let report = handle.write.check().unwrap();
        assert!(report.is_clean(), "{report:?}");
    }

    #[test]
    fn the_btrfs_confirmation_names_the_committed_state_and_has_no_journal_line() {
        let (question, detail) = confirm_text_btrfs("Data", Some("The disk will be unmounted."));
        assert!(question.contains("Data"));
        assert!(detail.contains("last committed state"));
        assert!(detail.contains("zstd, zlib or LZO"));
        assert!(detail.ends_with("The disk will be unmounted."));
        let found = Preflight {
            kind: VolumeKind::Btrfs,
            ..Preflight::default()
        };
        let (_, from_found) = confirm_text_for("Data", &found);
        assert!(!from_found.contains("journal"));
        assert!(from_found.contains("last committed state"));
    }

    #[test]
    fn fat_and_exfat_are_offered_writing_and_get_their_own_text() {
        for format in ["FAT12", "FAT16", "FAT32", "exFAT"] {
            assert_eq!(
                write_offer(&facts(Some(format), SourceGroup::DiskImages)),
                WriteOffer::Enable,
                "{format}"
            );
            assert!(matches!(
                VolumeKind::of(format),
                VolumeKind::Fat | VolumeKind::ExFat
            ));
        }
        for kind in [VolumeKind::Fat, VolumeKind::ExFat] {
            let found = Preflight {
                kind,
                unmount: Some("The disk will be unmounted while writing is on."),
                ..Preflight::default()
            };
            let (question, detail) = confirm_text_for("Camera", &found);
            assert!(question.contains("Camera"));
            assert!(detail.contains("has no journal"), "{detail}");
            assert!(detail.contains("disk check"), "{detail}");
            assert!(detail.contains("Eject the disk"), "{detail}");
            assert!(detail.ends_with("The disk will be unmounted while writing is on."));
            for wrong in [
                "First Aid",
                "macOS",
                "NTFS",
                "HFS",
                "log is replayed",
                "ext2",
            ] {
                assert!(!detail.contains(wrong), "{wrong}: {detail}");
            }
        }
        let (_, exfat) = confirm_text_for(
            "Card",
            &Preflight {
                kind: VolumeKind::ExFat,
                ..Preflight::default()
            },
        );
        assert!(exfat.contains("exFAT has no journal"));
    }

    #[test]
    fn a_bitlocker_volume_gets_the_key_note_whatever_is_inside() {
        for kind in [VolumeKind::Ntfs, VolumeKind::Fat, VolumeKind::ExFat] {
            let found = Preflight {
                kind,
                encryption: Some(Encryption::BitLocker),
                ..Preflight::default()
            };
            assert!(
                confirm_text_for("Stick", &found)
                    .1
                    .ends_with(BITLOCKER_NOTE)
            );
        }
    }

    #[test]
    fn each_encryption_names_what_it_writes_and_gets_its_own_note() {
        assert_eq!(Encryption::of_container("LUKS"), Some(Encryption::Luks));
        assert_eq!(
            Encryption::of_container("Core Storage"),
            Some(Encryption::CoreStorage)
        );
        assert_eq!(Encryption::of_container("ext"), None);
        assert_eq!(Encryption::Apfs.writes("APFS"), Some("APFS"));
        assert_eq!(Encryption::Apfs.writes("HFS+"), None);
        assert_eq!(Encryption::of_container("APFS"), Some(Encryption::Apfs));
        assert_eq!(Encryption::Luks.writes("ext"), Some("ext"));
        assert_eq!(Encryption::Luks.writes("ISO 9660"), None);
        assert_eq!(Encryption::CoreStorage.writes("HFS+"), Some("HFS+"));
        assert_eq!(Encryption::CoreStorage.writes("NTFS"), None);
        assert_eq!(Encryption::BitLocker.writes("ext"), None);
        for encryption in [Encryption::Luks, Encryption::CoreStorage] {
            let found = Preflight {
                kind: VolumeKind::Ext,
                encryption: Some(encryption),
                ..Preflight::default()
            };
            let (_, detail) = confirm_text_for("Data", &found);
            assert!(
                detail.contains("Writes are encrypted with this volume\u{2019}s key"),
                "{detail}"
            );
            assert!(!detail.contains("BitLocker"), "{detail}");
        }
    }

    #[test]
    fn every_writer_row_has_a_kind_with_its_own_text() {
        // A format added to WRITERS without a VolumeKind would be told it is an HFS volume.
        for format in writable_formats() {
            let kind = VolumeKind::of(format);
            if kind == VolumeKind::Hfs {
                assert!(format.starts_with("HFS"), "{format} has no VolumeKind");
            }
        }
    }

    #[test]
    fn the_f2fs_confirmation_names_the_checkpoint_and_nothing_about_a_mac() {
        let (question, detail) = confirm_text_f2fs("Data", Some("The disk will be unmounted."));
        assert!(question.contains("Data"));
        assert!(detail.contains("checkpoint"));
        assert!(detail.ends_with("The disk will be unmounted."));
        assert_eq!(VolumeKind::of("F2FS"), VolumeKind::F2fs);
        let found = Preflight {
            kind: VolumeKind::F2fs,
            ..Preflight::default()
        };
        let (_, from_found) = confirm_text_for("Data", &found);
        for wrong in [
            "First Aid",
            "macOS",
            "journaled",
            "NTFS",
            "HFS",
            "log is replayed",
        ] {
            assert!(!from_found.contains(wrong), "{wrong}: {from_found}");
        }
    }

    #[test]
    fn the_xfs_confirmation_names_the_log_and_nothing_about_a_mac() {
        let (question, detail) = confirm_text_xfs("Data", Some("The disk will be unmounted."));
        assert!(question.contains("Data"));
        assert!(detail.contains("log is replayed"));
        assert!(detail.ends_with("The disk will be unmounted."));
        let found = Preflight {
            kind: VolumeKind::Xfs,
            ..Preflight::default()
        };
        let (_, from_found) = confirm_text_for("Data", &found);
        for wrong in ["First Aid", "macOS", "journaled", "NTFS", "HFS"] {
            assert!(!from_found.contains(wrong), "{wrong}: {from_found}");
        }
        assert!(from_found.contains("log"));
    }

    #[test]
    fn a_compressed_or_signed_image_adds_how_it_is_saved_to_the_question() {
        let found = Preflight {
            image_note: Some(
                "This disk image is stored compressed (zlib): saving appends. Saving removes the \
                 image\u{2019}s code signature."
                    .to_owned(),
            ),
            ..Preflight::default()
        };
        let (_, detail) = confirm_text_for("Disk", &found);
        assert!(detail.ends_with("code signature."), "{detail}");
        let (_, plain) = confirm_text_for("Disk", &Preflight::default());
        assert!(!plain.contains("signature"), "{plain}");
    }

    #[test]
    fn the_ext_confirmation_names_the_journal_and_ext2_and_nothing_about_a_mac() {
        let found = Preflight {
            kind: VolumeKind::Ext,
            ..Preflight::default()
        };
        let (question, detail) = confirm_text_for("Data", &found);
        assert!(question.contains("Data"));
        assert!(detail.contains("journal") && detail.contains("ext2"));
        for wrong in ["First Aid", "macOS", "NTFS", "HFS", "log is replayed"] {
            assert!(!detail.contains(wrong), "{wrong}: {detail}");
        }
    }

    #[test]
    fn the_apfs_confirmation_says_what_a_lost_second_means() {
        let (question, detail) = confirm_text_apfs("Backup", false, None);
        assert!(question.contains("Backup"));
        assert!(detail.contains("changes from the last second may be lost"));
        assert!(detail.contains("First Aid"));
        assert!(!detail.contains("Snapshots"));
        let (_, with) = confirm_text_apfs("Backup", true, Some("macOS will unmount the disk."));
        assert!(with.contains("Snapshots on this volume are kept unchanged"));
        assert!(with.ends_with("macOS will unmount the disk."));
        let found = Preflight {
            kind: VolumeKind::Apfs,
            snapshots: true,
            ..Preflight::default()
        };
        assert_eq!(
            confirm_text_for("Backup", &found).1,
            with.replace(
                "

macOS will unmount the disk.",
                ""
            )
        );
    }

    #[test]
    fn the_udf_confirmation_names_the_open_mark_and_nothing_about_a_log_or_a_mac() {
        let (question, detail) =
            confirm_text_udf("Disc", false, Some("The disk will be unmounted."));
        assert!(question.contains("Disc"));
        assert!(detail.contains("UDF has no journal"));
        assert!(detail.contains("marks the volume as open"));
        assert!(detail.ends_with("The disk will be unmounted."));
        for wrong in ["First Aid", "journaled", "log is replayed", "NTFS", "HFS"] {
            assert!(!detail.contains(wrong), "{wrong}");
        }
        assert!(!detail.contains("left open by Disk Atlas"));
        let found = Preflight {
            kind: VolumeKind::Udf,
            udf_repair: true,
            ..Preflight::default()
        };
        assert!(
            confirm_text_for("Disc", &found)
                .1
                .contains("left open by Disk Atlas")
        );
    }

    #[test]
    fn apfs_volumes_of_images_and_helped_disks_are_offered_writing() {
        assert!(writable_formats().contains(&"APFS"));
        assert_eq!(
            write_offer(&facts(Some("APFS"), SourceGroup::DiskImages)),
            WriteOffer::Enable
        );
        assert_eq!(
            write_offer(&facts(Some("APFS"), SourceGroup::ThisComputer)),
            WriteOffer::Blocked("Only a disk or a disk image can be written".into())
        );
    }

    fn disc(format: Option<&str>) -> DiscFacts<'_> {
        DiscFacts {
            format,
            browsable: true,
            burner: true,
            writing: false,
            busy: false,
            macos: false,
            whole_disk: false,
        }
    }

    /// The optical guard as a rule (`y4-writers.md` section 10): a disc in a burner is offered a
    /// change list, anything else says why not, and a disc never reaches `write_offer`.
    #[test]
    fn a_disc_is_offered_writing_only_in_a_burner_on_a_udf_volume() {
        assert_eq!(disc_offer(&disc(Some("UDF"))), WriteOffer::Enable);
        let blocked = |facts: DiscFacts<'_>| match disc_offer(&facts) {
            WriteOffer::Blocked(why) => why,
            other => panic!("{other:?}"),
        };
        // A drive that only reads (a ROM drive lists CD-R among the media it recognises).
        let why = blocked(DiscFacts {
            burner: false,
            ..disc(Some("UDF"))
        });
        assert!(why.contains("cannot write discs"), "{why}");
        // macOS has no transport: the reason says so, whatever the drive.
        let why = blocked(DiscFacts {
            macos: true,
            ..disc(Some("UDF"))
        });
        assert!(why.contains("macOS"), "{why}");
        // An ISO 9660 disc is never formatted or erased, and a volume row with no format is not
        // a blank disc.
        for format in [Some("ISO 9660"), None] {
            let why = blocked(disc(format));
            assert!(why.contains("UDF discs only"), "{why}");
        }
        // A blank disc is the one formatting exception (`y4-writers.md` section 10), reached
        // through the whole-disk row: it has no format and nothing to read, and is offered
        // writing in a burner (the disc itself is looked at when the person says yes).
        let whole = || DiscFacts {
            whole_disk: true,
            browsable: false,
            ..disc(None)
        };
        assert_eq!(disc_offer(&whole()), WriteOffer::Enable);
        // The drive and the host still decide first: no burner, no transport on macOS.
        for (facts, said) in [
            (
                DiscFacts {
                    burner: false,
                    ..whole()
                },
                "cannot write discs",
            ),
            (
                DiscFacts {
                    macos: true,
                    ..whole()
                },
                "macOS",
            ),
        ] {
            let why = blocked(facts);
            assert!(why.contains(said), "{why}");
        }
        let why = blocked(DiscFacts {
            browsable: false,
            ..disc(Some("UDF"))
        });
        assert!(why.contains("cannot be read"), "{why}");
        // On and off, and busy, as every other volume.
        assert_eq!(
            disc_offer(&DiscFacts {
                writing: true,
                ..disc(Some("UDF"))
            }),
            WriteOffer::TurnOff
        );
        assert_eq!(
            disc_offer(&DiscFacts {
                busy: true,
                ..disc(Some("UDF"))
            }),
            WriteOffer::Blocked("Working on it".into())
        );
        // A disc is never a device path to open for writing: the plain offer for the same
        // volume as a disk (`SourceGroup::Disks`) would be `Enable` on Linux and macOS.
        assert!(
            !writable_formats().contains(&"ISO 9660"),
            "a disc format is not a writer row"
        );
    }

    /// A disc has no device path to open for writing, whatever the drive and the format: the
    /// offer (`write_offer`) is not the path to a write, and `volume_target` is the other half
    /// of the guard. The same volume on a plain disk gets a target.
    #[test]
    fn a_disc_never_gets_a_write_target() {
        use super::super::{Availability, Bus, DiskId, Source, SourceId, Unavailable};
        let source = Source {
            id: SourceId(1),
            group: SourceGroup::Disks,
            label: "Disc".into(),
            format: Some("UDF".into()),
            fs: Unavailable::arc("Disc"),
            kind: SourceKind::Volume {
                disk: DiskId(1),
                start: 0,
                len: 1 << 20,
            },
            availability: Availability::Browsable,
            system: None,
            role: None,
            snapshot: None,
        };
        let disk = |optical: bool, burner: bool| Disk {
            id: DiskId(1),
            group: SourceGroup::Disks,
            label: "Drive".into(),
            path: PathBuf::from("drive"),
            size: 1 << 20,
            removable: optical,
            bus: Bus::Other,
            optical,
            burner,
            media_present: true,
            scheme: None,
            unallocated: 0,
            volumes: vec![SourceId(1)],
            whole: None,
            portable: None,
            set: None,
            in_place: false,
        };
        // Every format a writer has, on a plain disk: a target (the control).
        let plain = volume_target(&source, &disk(false, false), Some("exFAT"), None);
        assert!(plain.is_some_and(|t| t.format == "exFAT" && t.encryption.is_none()));
        // The same, on a disc, burner or not, UDF or any other writable format name: none.
        for burner in [false, true] {
            for format in ["UDF", "exFAT", "FAT32", "HFS+", "SquashFS", "ISO 9660"] {
                assert!(
                    volume_target(&source, &disk(true, burner), Some(format), None).is_none(),
                    "{format} burner={burner}"
                );
            }
        }
    }

    #[test]
    fn the_disc_confirmation_says_nothing_reaches_the_drive_until_burn() {
        let found = Preflight {
            rebuild: Some(RebuildFormat::Udf),
            ..Preflight::default()
        };
        let (question, detail) = confirm_text_for("Backup", &found);
        assert_eq!(question, "Enable writing to \u{201c}Backup\u{201d}?");
        assert!(detail.contains("Nothing reaches the drive until you press Burn"));
        assert!(detail.contains("for good"));
        assert!(!detail.contains("rewrites the whole"));
    }

    fn facts(format: Option<&str>, group: SourceGroup) -> OfferFacts<'_> {
        OfferFacts {
            format,
            browsable: true,
            snapshot: false,
            group,
            writing: false,
            busy: false,
            helper: false,
        }
    }

    #[test]
    fn writing_is_offered_for_hfs_family_volumes_on_images_and_helped_disks() {
        for format in ["HFS", "HFS+", "HFSX"] {
            assert_eq!(
                write_offer(&facts(Some(format), SourceGroup::DiskImages)),
                WriteOffer::Enable
            );
        }
        let mut disk = facts(Some("HFS+"), SourceGroup::Disks);
        assert_eq!(
            write_offer(&disk),
            WriteOffer::Blocked("Allow access to disks first".into())
        );
        disk.helper = true;
        assert_eq!(write_offer(&disk), WriteOffer::Enable);
    }

    #[test]
    fn the_menu_says_why_writing_is_not_offered() {
        let blocked = |facts: OfferFacts<'_>| match write_offer(&facts) {
            WriteOffer::Blocked(why) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };
        assert!(blocked(facts(Some("ISO 9660"), SourceGroup::DiskImages)).contains("NTFS"));
        assert_eq!(
            write_offer(&facts(Some("NTFS"), SourceGroup::DiskImages)),
            WriteOffer::Enable
        );
        assert!(blocked(facts(None, SourceGroup::DiskImages)).contains("HFS"));
        let mut snapshot = facts(Some("APFS"), SourceGroup::Disks);
        snapshot.snapshot = true;
        assert!(blocked(snapshot).contains("snapshot"));
        let mut unreadable = facts(Some("HFS+"), SourceGroup::DiskImages);
        unreadable.browsable = false;
        assert!(blocked(unreadable).contains("cannot be read"));
        let mut busy = facts(Some("HFS+"), SourceGroup::DiskImages);
        busy.busy = true;
        assert_eq!(blocked(busy), "Working on it");
        assert!(blocked(facts(Some("HFS+"), SourceGroup::ThisComputer)).contains("disk image"));
    }

    #[test]
    fn a_volume_under_write_offers_turning_it_off() {
        let mut on = facts(Some("HFS+"), SourceGroup::DiskImages);
        on.writing = true;
        assert_eq!(write_offer(&on), WriteOffer::TurnOff);
    }

    #[test]
    fn the_question_names_the_volume_and_the_journal() {
        let (title, detail) = confirm_text("Backup", Some(true));
        assert_eq!(title, "Enable writing to \u{201c}Backup\u{201d}?");
        assert!(detail.contains("Back it up first"));
        assert!(detail.contains("a crash is recovered by the journal"));
        assert!(detail.contains("has not yet signed this writer off"));
        let (_, plain) = confirm_text("Backup", Some(false));
        assert!(plain.contains("a crash may need First Aid on a Mac"));
        let (_, unknown) = confirm_text("Backup", None);
        assert!(unknown.contains("could not be read"));
        assert!(!unknown.contains("recovered by the journal"));
    }

    #[test]
    fn the_ntfs_question_names_the_log_and_never_the_journal() {
        let found = Preflight {
            kind: VolumeKind::Ntfs,
            unmount: Some("macOS will unmount the disk while writing is on."),
            ..Preflight::default()
        };
        let (title, detail) = confirm_text_for("Archive", &found);
        assert_eq!(title, "Enable writing to \u{201c}Archive\u{201d}?");
        assert!(detail.contains("Back it up first"));
        assert!(detail.contains("does not use NTFS\u{2019}s log"));
        assert!(detail.contains("Windows checks it the next time it is connected"));
        assert!(detail.contains("macOS will unmount the disk"));
        assert!(!detail.contains("journal"));
        let (_, image) = confirm_text_for(
            "Archive",
            &Preflight {
                kind: VolumeKind::Ntfs,
                ..Preflight::default()
            },
        );
        assert!(!image.contains("unmount"));
        // An HFS+ volume keeps its own text.
        let (_, hfs) = confirm_text_for(
            "Backup",
            &Preflight {
                journaled: Some(true),
                ..Preflight::default()
            },
        );
        assert!(hfs.contains("recovered by the journal"));
        assert!(!hfs.contains("cannot always repair"));
        // Classic HFS says what a cut can leave.
        let (_, classic) = confirm_text_for(
            "Old Mac",
            &Preflight {
                journaled: Some(false),
                classic_hfs: true,
                ..Preflight::default()
            },
        );
        assert!(classic.contains("no journal") && classic.contains("cannot always repair"));
    }

    #[test]
    fn the_journal_bit_is_read_from_the_volume_header() {
        let mut head = *b"H+\0\x04\0\0\0\0";
        assert_eq!(journaled_from_header(&head), Some(false));
        head[4..8].copy_from_slice(&(1u32 << 13 | 0x100).to_be_bytes());
        assert_eq!(journaled_from_header(&head), Some(true));
        head[0..2].copy_from_slice(b"HX");
        assert_eq!(journaled_from_header(&head), Some(true));
        assert_eq!(journaled_from_header(b"BD\0\x05\0\0\x20\0"), None);
        assert_eq!(journaled_from_header(&[0; 8]), None);
    }

    #[test]
    fn refusals_read_as_sentences() {
        let read_only = Error::ReadOnly {
            reason: "the volume needs First Aid".into(),
        };
        assert_eq!(write_error_text(&read_only), "the volume needs First Aid");
        let old = Error::unsupported("the disk helper needs updating to write");
        assert_eq!(
            write_error_text(&old),
            "the disk helper needs updating to write"
        );
    }

    #[test]
    fn a_raw_image_is_refused_before_the_question_only_when_it_is_not_raw() {
        let dir =
            std::env::temp_dir().join(format!("atlas-write-preflight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut volume = vec![0u8; 4096];
        volume[1024..1032].copy_from_slice(b"H+\0\x04\0\0\x20\0");
        let raw = dir.join("raw.img");
        std::fs::write(&raw, &volume).unwrap();
        let target = |path: PathBuf, len: u64| WriteTarget {
            encryption: None,
            path,
            group: SourceGroup::DiskImages,
            start: 0,
            len,
            label: "v".into(),
            format: "HFS+",
            system: None,
            set: None,
            journal: None,
        };
        let found = preflight(&target(raw.clone(), 4096), None);
        assert_eq!(found.refused, None);
        assert_eq!(found.journaled, Some(true));
        // With ZFS labels on it, nothing is offered, whatever filesystem it shows.
        let tree = atlas_zfs::testing::disk(1, 100);
        let mut pooled = atlas_zfs::testing::Device::new(1, 1, tree).image(2 << 20);
        pooled[(2 << 20) - (512 << 10)..].fill(0);
        pooled[1024..1032].copy_from_slice(&volume[1024..1032]);
        let zfs = dir.join("zfs.img");
        std::fs::write(&zfs, pooled).unwrap();
        let found = preflight(&target(zfs, 2 << 20), None);
        assert!(found.refused.is_some_and(|why| why.contains("ZFS labels")));
        // A VHDX is not raw.
        let mut vhdx = b"vhdxfile".to_vec();
        vhdx.resize(4096, 0);
        let other = dir.join("disk.vhdx");
        std::fs::write(&other, vhdx).unwrap();
        let found = preflight(&target(other, 4096), None);
        assert_eq!(
            found.refused.as_deref(),
            Some("This image format is read-only")
        );
        // A volume too short to hold a header says nothing.
        let found = preflight(&target(raw, 512), None);
        assert_eq!(found.journaled, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_question_for_a_bitlocker_volume_says_it_stays_encrypted() {
        let mut found = Preflight {
            kind: VolumeKind::Ntfs,
            ..Preflight::default()
        };
        assert!(
            !confirm_text_for("Data", &found)
                .1
                .contains("stays encrypted")
        );
        found.encryption = Some(Encryption::BitLocker);
        let (_, detail) = confirm_text_for("Data", &found);
        assert!(detail.contains("The disk stays encrypted"), "{detail}");
        assert!(detail.contains("NTFS\u{2019}s log"), "{detail}");
    }

    /// The app's own BitLocker write path on copies of Windows-made volumes:
    /// `DISK_ATLAS_BITLOCKER_BASES` (the y3-bases folder), `DISK_ATLAS_BITLOCKER_PASSWORD`,
    /// and `DISK_ATLAS_BITLOCKER_OUT` (where the written copies go, with an `expect.json`
    /// each, ready for the chkdsk queue).
    #[test]
    #[ignore = "needs Windows-made BitLocker volumes: set the DISK_ATLAS_BITLOCKER_ variables"]
    fn a_bitlocker_volume_is_written_and_read_again() {
        use crate::state::hfs_writer::HfsWriter;
        use sha2::{Digest, Sha256};
        use std::time::Duration;

        let (Ok(bases), Ok(password), Ok(out)) = (
            std::env::var("DISK_ATLAS_BITLOCKER_BASES"),
            std::env::var("DISK_ATLAS_BITLOCKER_PASSWORD"),
            std::env::var("DISK_ATLAS_BITLOCKER_OUT"),
        ) else {
            return;
        };
        for base in ["bitlocker-aes128", "bitlocker-xtsaes256"] {
            let name = format!("s5-app-{base}");
            let path = PathBuf::from(&out).join(format!("{name}.vhd"));
            std::fs::copy(PathBuf::from(&bases).join(format!("{base}.vhd")), &path).unwrap();
            let disk = std::fs::read(&path).unwrap();
            // The BitLocker partition: its boot sector, and its length from the GPT.
            let at = (0..disk.len() / 512)
                .map(|sector| sector * 512)
                .find(|&o| disk.get(o + 3..o + 11) == Some(b"-FVE-FS-".as_slice()))
                .unwrap();
            let number = |o: usize| u64::from_le_bytes(disk[o..o + 8].try_into().unwrap());
            let entries = usize::try_from(number(512 + 72)).unwrap() * 512;
            let len = (0..128)
                .map(|i| entries + i * 128)
                .find(|&e| number(e + 32) * 512 == at as u64)
                .map(|e| (number(e + 40) - number(e + 32) + 1) * 512)
                .unwrap();
            let target = WriteTarget {
                path: path.clone(),
                group: SourceGroup::DiskImages,
                start: at as u64,
                len,
                label: "bitlocker".into(),
                format: "NTFS",
                system: None,
                encryption: Some(Encryption::BitLocker),
                set: None,
                journal: None,
            };
            let found = preflight(&target, None);
            assert!(
                found.kind == VolumeKind::Ntfs
                    && found.encryption == Some(Encryption::BitLocker)
                    && found.refused.is_none(),
                "{found:?}"
            );

            // A wrong password opens nothing and changes nothing.
            assert!(matches!(
                open_bitlocker_for_writing(&target, None, "not the password 1234"),
                Err(Error::WrongPassword)
            ));
            assert!(std::fs::read(&path).unwrap() == disk);

            // A cancelled enable drops the writer unused: nothing is written.
            drop(open_bitlocker_for_writing(&target, None, &password).unwrap());
            assert!(
                std::fs::read(&path).unwrap() == disk,
                "an unused open wrote"
            );

            let opened = open_bitlocker_for_writing(&target, None, &password).unwrap();
            assert!(std::fs::read(&path).unwrap() == disk, "the open wrote");
            // The format the app looks for before it offers writing on an unlocked volume.
            let unlocked = disk_atlas_lib::fs::ntfs::mount(Arc::clone(&opened.reader)).unwrap();
            assert_eq!(unlocked.info().format, Some(Content::Ntfs.format_name()));
            let writer = HfsWriter::new(Arc::clone(&opened.fs)).expect("mounted for writing");
            let root = opened.fs.root();
            let host = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
            let folder = host.join("Written by Disk Atlas");
            std::fs::create_dir_all(&folder).unwrap();
            let files: Vec<(&str, Vec<u8>)> = [("note.txt", 30u32, 1u32), ("data.bin", 700_000, 2)]
                .into_iter()
                .map(|(file, n, seed)| {
                    let bytes = (0..n).map(|i| (i * 31 + seed) as u8).collect();
                    (file, bytes)
                })
                .collect();
            for (file, bytes) in &files {
                std::fs::write(folder.join(file), bytes).unwrap();
            }
            writer
                .copy_in(root, std::slice::from_ref(&folder), &|_| true)
                .unwrap();
            std::fs::remove_dir_all(&host).unwrap();
            assert!(writer.close_if_idle(Duration::ZERO).unwrap());
            writer.close().unwrap();
            drop(writer);

            // On the disk it is ciphertext: the file's first bytes are nowhere in the clear.
            let written = std::fs::read(&path).unwrap();
            assert!(written != disk);
            let head = &files[1].1[..64];
            assert!(
                !written.chunks(512).any(|sector| sector.starts_with(head)),
                "plain data on the disk"
            );

            // Turning writing off: the same decrypted view, mounted again.
            let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
            let fs = reopen_unlocked_read_only(
                &target,
                opened.content,
                Arc::clone(&opened.reader),
                &cache,
                false,
            )
            .unwrap();
            let dir = fs
                .lookup(fs.root(), "Written by Disk Atlas")
                .unwrap()
                .expect("the folder");
            for (file, bytes) in &files {
                let node = fs.lookup(dir, file).unwrap().expect("the file");
                let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
                let mut read = vec![0; bytes.len()];
                assert_eq!(source.len(), bytes.len() as u64, "{file}");
                source.read_at(0, &mut read).unwrap();
                assert!(read == *bytes, "{file}");
            }
            // Our checker knows no BitLocker: its one finding is the backup boot sector, which
            // BitLocker leaves as 0x57 bytes on a volume it encrypted.
            let mut last = vec![0; 512];
            opened
                .reader
                .read_at(opened.reader.len() - 512, &mut last)
                .unwrap();
            assert!(last.iter().all(|&byte| byte == 0x57), "{last:?}");
            let report = disk_atlas_lib::fs::ntfs::check::check(Arc::clone(&opened.reader));
            assert!(
                !report.truncated
                    && report
                        .problems
                        .iter()
                        .all(|problem| problem.text.starts_with("the backup boot sector:")),
                "{report:?}"
            );

            let list: Vec<String> = files
                .iter()
                .map(|(file, bytes)| {
                    let hash: String = Sha256::digest(bytes)
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                    format!(
                        "    {{ \"path\": \"Written by Disk Atlas/{file}\", \"size\": {}, \"sha256\": \"{hash}\" }}",
                        bytes.len()
                    )
                })
                .collect();
            std::fs::write(
                PathBuf::from(&out).join(format!("{name}.expect.json")),
                format!(
                    "{{\n  \"name\": \"{name}\",\n  \"unit\": \"S5\",\n  \"note\": \"written through the app's own BitLocker write path into a copy of {base}\",\n  \"password\": \"{password}\",\n  \"files\": [\n{}\n  ]\n}}\n",
                    list.join(",\n")
                ),
            )
            .unwrap();
        }
    }

    /// Y4 C6: the app's own write path through VeraCrypt, on copies of C0's containers:
    /// `DISK_ATLAS_VC_IMAGES` (C0's `images/vc`), `DISK_ATLAS_ENC_OUT`. For a plain container, a PIM and a
    /// keyfile one: a wrong secret changes no byte, the open leaves the headers, the file written is not in
    /// plain on the disk, it reads back through the kept reader, and a volume locked again unlocks through a
    /// fresh mount and reads it too (the stale-unlocker case). For `hidden.hc`: writing the outer volume with
    /// the hidden password given leaves the hidden volume's bytes as they were.
    #[test]
    #[ignore = "needs C0's VeraCrypt containers: set DISK_ATLAS_VC_IMAGES and DISK_ATLAS_ENC_OUT"]
    #[allow(clippy::print_stdout)]
    fn veracrypt_volumes_are_written_through_the_app_and_read_again() {
        use crate::state::hfs_writer::HfsWriter;
        use disk_atlas_lib::crypt::veracrypt::VeraSecret;
        use std::time::Duration;

        let (Ok(images), Ok(out)) = (
            std::env::var("DISK_ATLAS_VC_IMAGES"),
            std::env::var("DISK_ATLAS_ENC_OUT"),
        ) else {
            return;
        };
        let password = "correct horse battery staple 42";
        let keyfile = PathBuf::from(&images).join("keyfile.bin");
        // (container, inner format, secret, hidden password of the same volume if protected)
        let cases: Vec<(&str, &'static str, VeraSecret)> = vec![
            (
                "fs-fat32.hc",
                "FAT32",
                VeraSecret {
                    password: password.into(),
                    pim: 1,
                    ..Default::default()
                },
            ),
            (
                "p-pim7.hc",
                "FAT32",
                VeraSecret {
                    password: password.into(),
                    pim: 7,
                    ..Default::default()
                },
            ),
            (
                "k-keyfile.hc",
                "FAT32",
                VeraSecret {
                    password: password.into(),
                    pim: 1,
                    keyfiles: vec![keyfile],
                    ..Default::default()
                },
            ),
            (
                "hidden.hc",
                "FAT32",
                VeraSecret {
                    password: password.into(),
                    pim: 1,
                    hidden_password: Some("hidden horse battery staple 43".into()),
                    ..Default::default()
                },
            ),
        ];
        for (file, format, secret) in cases {
            let path = PathBuf::from(&out).join(format!("c6-app-{file}"));
            std::fs::copy(PathBuf::from(&images).join(file), &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let target = WriteTarget {
                path: path.clone(),
                group: SourceGroup::DiskImages,
                start: 0,
                len: before.len() as u64,
                label: "VeraCrypt".into(),
                format,
                system: None,
                encryption: Some(Encryption::VeraCrypt),
                set: None,
                journal: None,
            };
            let found = preflight(&target, None);
            assert!(
                found.encryption == Some(Encryption::VeraCrypt) && found.refused.is_none(),
                "{file}: {found:?}"
            );
            let (_, detail) = confirm_text_for("Data", &found);
            assert!(
                detail.contains("hidden volume"),
                "{file}: the question warns about a hidden volume: {detail}"
            );
            let wrong = VeraSecret {
                password: "not the password 1234".into(),
                ..secret.clone()
            };
            assert!(matches!(
                open_encrypted_for_writing(&target, None, &wrong.encode()),
                Err(Error::WrongPassword)
            ));
            assert!(
                std::fs::read(&path).unwrap() == before,
                "{file}: a wrong secret wrote"
            );
            let hidden_before = secret.hidden_password.as_ref().map(|hidden| {
                let source = disk_atlas_lib::io::block::MemSource::new(before.clone());
                let credentials = disk_atlas_lib::crypt::veracrypt::Credentials {
                    password: hidden.as_bytes(),
                    pim: secret.pim,
                    keyfiles: &[],
                };
                let inner = disk_atlas_lib::crypt::veracrypt::raw::open(Arc::new(source))
                    .unwrap()
                    .unlock_source(&credentials, &Default::default())
                    .unwrap();
                let mut bytes = vec![0; inner.len() as usize];
                inner.read_at(0, &mut bytes).unwrap();
                bytes
            });

            let opened = open_encrypted_for_writing(&target, None, &secret.encode()).unwrap();
            let after_open = std::fs::read(&path).unwrap();
            assert!(
                after_open[..128 << 10] == before[..128 << 10],
                "{file}: the open wrote the header"
            );
            let writer = HfsWriter::new(Arc::clone(&opened.fs)).expect("mounted for writing");
            let host = std::env::temp_dir().join(format!("c6-vc-{file}-{}", std::process::id()));
            let folder = host.join("Written by Disk Atlas");
            std::fs::create_dir_all(&folder).unwrap();
            let big: Vec<u8> = (0..2u32 << 20)
                .map(|i| (i.wrapping_mul(31) >> 3) as u8)
                .collect();
            std::fs::write(folder.join("note.txt"), b"hello through the app").unwrap();
            std::fs::write(folder.join("big.bin"), &big).unwrap();
            writer
                .copy_in(opened.fs.root(), std::slice::from_ref(&folder), &|_| true)
                .unwrap();
            std::fs::remove_dir_all(&host).unwrap();
            let _ = writer.close_if_idle(Duration::ZERO).unwrap();
            writer.close().unwrap();
            drop(writer);

            let written = std::fs::read(&path).unwrap();
            assert!(written != before, "{file}: nothing was written");
            assert!(
                !written
                    .chunks(512)
                    .any(|sector| sector.starts_with(&big[..64])),
                "{file}: plain data on the disk"
            );
            let read_back = |fs: &Arc<dyn FileSystem>| {
                let dir = fs
                    .lookup(fs.root(), "Written by Disk Atlas")
                    .unwrap()
                    .expect("the folder");
                let node = fs.lookup(dir, "big.bin").unwrap().expect("the file");
                let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
                let mut read = vec![0; big.len()];
                source.read_at(0, &mut read).unwrap();
                assert!(read == big, "{file}: the big file differs");
            };
            let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
            let fs = reopen_unlocked_read_only(
                &target,
                opened.content,
                Arc::clone(&opened.reader),
                &cache,
                false,
            )
            .unwrap();
            read_back(&fs);
            // Locked again, then unlocked through a fresh mount: what was written is there.
            let fresh = FreshMount {
                target: target.clone(),
                container: None,
            };
            let unlocker = fresh_unlocker(&fresh, None, &cache).expect("a fresh unlocker");
            assert_eq!(
                unlocker.cipher(),
                None,
                "VeraCrypt names its cipher only once opened"
            );
            let fs = unlocker.unlock(&secret.encode()).expect("unlocks again");
            assert!(
                unlocker.cipher().is_some_and(|cipher| !cipher.is_empty()),
                "the cipher is known after the unlock"
            );
            read_back(&fs);
            if let (Some(hidden), Some(hidden_password)) =
                (hidden_before, secret.hidden_password.as_ref())
            {
                let source = disk_atlas_lib::io::block::MemSource::new(written);
                let credentials = disk_atlas_lib::crypt::veracrypt::Credentials {
                    password: hidden_password.as_bytes(),
                    pim: secret.pim,
                    keyfiles: &[],
                };
                let inner = disk_atlas_lib::crypt::veracrypt::raw::open(Arc::new(source))
                    .unwrap()
                    .unlock_source(&credentials, &Default::default())
                    .unwrap();
                let mut bytes = vec![0; inner.len() as usize];
                inner.read_at(0, &mut bytes).unwrap();
                assert!(bytes == hidden, "{file}: the hidden volume changed");
            }
            println!("{file}: written, read back, unlocked again through a fresh mount");
        }
    }

    /// Y4 C6: the app's own write path through LUKS and Core Storage, on copies of C0's images:
    /// `DISK_ATLAS_ENC_IMAGES` (a folder with `l1-xts256.img` (FAT32), `l2-xts512-argon2id.img` (ext4),
    /// `l2-xts512-4k-exfat.img` and, when it holds one, `fvdetest.qcow2`), `DISK_ATLAS_ENC_OUT` (where
    /// the written copies go). Checks that a wrong secret changes nothing, that the writes are
    /// ciphertext on the disk, that the reader kept for "writing off" reads them back, and prints the
    /// MiB/s of a 24 MiB file copied in and of the same file read out through the window's read path.
    #[test]
    #[ignore = "needs C0's encrypted images: set DISK_ATLAS_ENC_IMAGES and DISK_ATLAS_ENC_OUT"]
    #[allow(clippy::print_stdout)]
    fn luks_and_core_storage_volumes_are_written_through_the_app_and_read_again() {
        use crate::state::hfs_writer::HfsWriter;
        use std::time::{Duration, Instant};

        let (Ok(images), Ok(out)) = (
            std::env::var("DISK_ATLAS_ENC_IMAGES"),
            std::env::var("DISK_ATLAS_ENC_OUT"),
        ) else {
            return;
        };
        let luks_password = "correct horse battery staple 42";
        let mut cases: Vec<(&str, Encryption, &'static str, &str, &str)> = vec![
            (
                "l1-xts256.img",
                Encryption::Luks,
                "FAT32",
                luks_password,
                "",
            ),
            (
                "l2-xts512-argon2id.img",
                Encryption::Luks,
                "ext",
                luks_password,
                "",
            ),
            (
                "l2-xts512-4k-exfat.img",
                Encryption::Luks,
                "exFAT",
                luks_password,
                "",
            ),
        ];
        if PathBuf::from(&images).join("fvdetest.qcow2").exists() {
            cases.push((
                "fvdetest.qcow2",
                Encryption::CoreStorage,
                "HFS+",
                "fvde-TEST",
                "",
            ));
        }
        for (file, encryption, format, secret, _) in cases {
            let path = PathBuf::from(&out).join(format!("c6-app-{file}"));
            std::fs::copy(PathBuf::from(&images).join(file), &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            // The partition the encrypted volume lies in, found as the app finds it.
            let whole = image::open(&path).unwrap().source;
            let plan = super::super::lay_out(&whole, "disk", true).volumes;
            let (start, len, label) = plan
                .iter()
                .find(|volume| {
                    volume.content
                        == if encryption == Encryption::Luks {
                            Content::Luks
                        } else {
                            Content::CoreStorage
                        }
                })
                .map(|volume| (volume.start, volume.len, volume.label.clone()))
                .expect("the encrypted partition");
            let label = if encryption == Encryption::CoreStorage {
                let slice: Arc<dyn BlockSource> =
                    Arc::new(Slice::new(Arc::clone(&whole), start, len).unwrap());
                corestorage_write_check(slice).unwrap()[0].name.clone()
            } else {
                label
            };
            let target = WriteTarget {
                path: path.clone(),
                group: SourceGroup::DiskImages,
                start,
                len,
                label: label.clone().into(),
                format,
                system: None,
                encryption: Some(encryption),
                set: None,
                journal: None,
            };
            let found = preflight(&target, None);
            assert!(
                found.encryption == Some(encryption) && found.refused.is_none(),
                "{file}: {found:?}"
            );
            let (question, detail) = confirm_text_for("Data", &found);
            assert!(question.contains("Enable writing"), "{file}: {question}");
            assert!(detail.contains("encrypted"), "{file}: {detail}");
            assert!(matches!(
                open_encrypted_for_writing(&target, None, "not the password 1234"),
                Err(Error::WrongPassword)
            ));
            assert!(
                std::fs::read(&path).unwrap() == before,
                "{file}: a wrong secret wrote"
            );

            let opened = open_encrypted_for_writing(&target, None, secret).unwrap();
            // The inner writer may mark its volume in use at open (FAT, ext); the LUKS header stays.
            assert!(
                encryption != Encryption::Luks
                    || std::fs::read(&path).unwrap()[..1 << 20] == before[..1 << 20],
                "{file}: the open wrote the header"
            );
            let writer = HfsWriter::new(Arc::clone(&opened.fs)).expect("mounted for writing");
            let host = std::env::temp_dir().join(format!("c6-{file}-{}", std::process::id()));
            let folder = host.join("Written by Disk Atlas");
            std::fs::create_dir_all(&folder).unwrap();
            let big: Vec<u8> = (0..24u32 << 20)
                .map(|i| (i.wrapping_mul(31) >> 3) as u8)
                .collect();
            std::fs::write(folder.join("note.txt"), b"hello through the app").unwrap();
            std::fs::write(folder.join("big.bin"), &big).unwrap();
            let started = Instant::now();
            writer
                .copy_in(opened.fs.root(), std::slice::from_ref(&folder), &|_| true)
                .unwrap();
            let wrote = started.elapsed();
            std::fs::remove_dir_all(&host).unwrap();
            let _ = writer.close_if_idle(Duration::ZERO).unwrap();
            writer.close().unwrap();
            drop(writer);

            let written = std::fs::read(&path).unwrap();
            assert!(written != before, "{file}: nothing was written");
            assert!(
                !written
                    .chunks(512)
                    .any(|sector| sector.starts_with(&big[..64])),
                "{file}: plain data on the disk"
            );
            let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
            let reader = if !reader_stays_fresh(&target) && encryption == Encryption::CoreStorage {
                let whole = image::open(&path).unwrap().source;
                let slice: Arc<dyn BlockSource> = Arc::new(Slice::new(whole, start, len).unwrap());
                corestorage_unlock_source(slice, 0, Some(secret)).unwrap()
            } else {
                Arc::clone(&opened.reader)
            };
            let fs =
                reopen_unlocked_read_only(&target, opened.content, reader, &cache, false).unwrap();
            let dir = fs
                .lookup(fs.root(), "Written by Disk Atlas")
                .unwrap()
                .expect("the folder");
            let node = fs.lookup(dir, "big.bin").unwrap().expect("the file");
            let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
            let mut read = vec![0; big.len()];
            let started = Instant::now();
            source.read_at(0, &mut read).unwrap();
            let read_in = started.elapsed();
            assert!(read == big, "{file}: the big file differs");
            let node = fs.lookup(dir, "note.txt").unwrap().expect("the note");
            let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
            let mut note = vec![0; source.len() as usize];
            source.read_at(0, &mut note).unwrap();
            assert_eq!(note, b"hello through the app");
            // Locked again, then unlocked through a fresh mount (the stale-unlocker case): what the app
            // wrote is there.
            let fresh = FreshMount {
                target: target.clone(),
                container: Some(if encryption == Encryption::Luks {
                    Content::Luks
                } else {
                    Content::CoreStorage
                }),
            };
            let unlocker = fresh_unlocker(&fresh, None, &cache).expect("a fresh unlocker");
            let fs = unlocker.unlock(secret).expect("unlocks again");
            if encryption == Encryption::Luks {
                assert!(
                    unlocker
                        .cipher()
                        .is_some_and(|cipher| cipher.contains("xts") || cipher.contains("aes")),
                    "{file}: the header's cipher is reported"
                );
            }
            let dir = fs
                .lookup(fs.root(), "Written by Disk Atlas")
                .unwrap()
                .expect("the folder after a fresh unlock");
            let node = fs.lookup(dir, "big.bin").unwrap().expect("the file");
            let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
            let mut again = vec![0; big.len()];
            source.read_at(0, &mut again).unwrap();
            assert!(
                again == big,
                "{file}: the big file differs after a fresh unlock"
            );
            println!(
                "{file}: wrote 24 MiB in {:.0} ms ({:.0} MiB/s), read it in {:.0} ms ({:.0} MiB/s)",
                wrote.as_secs_f64() * 1e3,
                24.0 / wrote.as_secs_f64(),
                read_in.as_secs_f64() * 1e3,
                24.0 / read_in.as_secs_f64()
            );
        }
    }

    /// Y4 F4: the app's own BitLocker write path on copies of Windows-made BitLocker To Go volumes (FAT32
    /// and exFAT, `tools/y4/make-bitlocker-togo.ps1`): `DISK_ATLAS_BITLOCKER_BASES` (the y4-bases folder),
    /// `DISK_ATLAS_BITLOCKER_PASSWORD`, `DISK_ATLAS_BITLOCKER_OUT` (the check-win queue, which gets each
    /// written copy with an `expect.json` that carries the password).
    #[test]
    #[ignore = "needs Windows-made BitLocker To Go volumes: set the DISK_ATLAS_BITLOCKER_ variables"]
    #[allow(clippy::print_stdout)]
    fn a_bitlocker_to_go_volume_is_written_and_read_again() {
        use crate::state::hfs_writer::HfsWriter;
        use sha2::{Digest, Sha256};
        use std::time::Duration;

        let (Ok(bases), Ok(password), Ok(out)) = (
            std::env::var("DISK_ATLAS_BITLOCKER_BASES"),
            std::env::var("DISK_ATLAS_BITLOCKER_PASSWORD"),
            std::env::var("DISK_ATLAS_BITLOCKER_OUT"),
        ) else {
            return;
        };
        for (base, format, expect_format) in [
            ("togo-fat32", "FAT32", "fat32"),
            ("togo-exfat", "exFAT", "exfat"),
            ("togo-fat32-xts", "FAT32", "fat32"),
            ("togo-exfat-xts", "exFAT", "exfat"),
        ] {
            let name = format!("f4-written-{base}");
            let path = PathBuf::from(&out).join(format!("{name}.vhd"));
            std::fs::copy(PathBuf::from(&bases).join(format!("{base}.vhd")), &path).unwrap();
            let disk = std::fs::read(&path).unwrap();
            // The BitLocker partition: the MBR's first entry.
            let entry = &disk[446..462];
            let first = u64::from(u32::from_le_bytes(entry[8..12].try_into().unwrap())) * 512;
            let len = u64::from(u32::from_le_bytes(entry[12..16].try_into().unwrap())) * 512;
            let target = WriteTarget {
                path: path.clone(),
                group: SourceGroup::DiskImages,
                start: first,
                len,
                label: "togo".into(),
                format,
                system: None,
                encryption: Some(Encryption::BitLocker),
                set: None,
                journal: None,
            };
            let found = preflight(&target, None);
            assert!(
                matches!(found.kind, VolumeKind::Fat | VolumeKind::ExFat)
                    && found.encryption == Some(Encryption::BitLocker)
                    && found.refused.is_none(),
                "{base}: {found:?}"
            );
            // A wrong password opens nothing and changes nothing.
            assert!(matches!(
                open_bitlocker_for_writing(&target, None, "not the password 1234"),
                Err(Error::WrongPassword)
            ));
            assert!(
                std::fs::read(&path).unwrap() == disk,
                "{base}: a wrong password wrote"
            );

            let opened = open_bitlocker_for_writing(&target, None, &password).unwrap();
            assert_eq!(
                opened.content,
                if expect_format == "fat32" {
                    Content::Fat
                } else {
                    Content::ExFat
                },
                "{base}"
            );
            let writer = HfsWriter::new(Arc::clone(&opened.fs)).expect("mounted for writing");
            let root = opened.fs.root();
            let host = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
            let folder = host.join("Written by Disk Atlas");
            std::fs::create_dir_all(&folder).unwrap();
            let files: Vec<(&str, Vec<u8>)> = [
                ("note.txt", 30u32, 1u32),
                ("data.bin", 700_000, 2),
                ("a long name with spaces.txt", 5_000, 3),
            ]
            .into_iter()
            .map(|(file, n, seed)| {
                let bytes = (0..n).map(|i| (i * 31 + seed) as u8).collect();
                (file, bytes)
            })
            .collect();
            for (file, bytes) in &files {
                std::fs::write(folder.join(file), bytes).unwrap();
            }
            writer
                .copy_in(root, std::slice::from_ref(&folder), &|_| true)
                .unwrap();
            std::fs::remove_dir_all(&host).unwrap();
            // The app's idle close: the volume is clean again, and goes dirty at the next write.
            assert!(writer.close_if_idle(Duration::ZERO).unwrap(), "{base}");
            writer.close().unwrap();
            drop(writer);

            // On the disk it is ciphertext: the file's first bytes are nowhere in the clear.
            let written = std::fs::read(&path).unwrap();
            assert!(written != disk);
            let head = &files[1].1[..64];
            assert!(
                !written.chunks(512).any(|sector| sector.starts_with(head)),
                "{base}: plain data on the disk"
            );

            // Turning writing off: the same decrypted view, mounted again.
            let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
            let fs = reopen_unlocked_read_only(
                &target,
                opened.content,
                Arc::clone(&opened.reader),
                &cache,
                false,
            )
            .unwrap();
            let dir = fs
                .lookup(fs.root(), "Written by Disk Atlas")
                .unwrap()
                .expect("the folder");
            for (file, bytes) in &files {
                let node = fs.lookup(dir, file).unwrap().expect("the file");
                let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
                let mut read = vec![0; bytes.len()];
                assert_eq!(source.len(), bytes.len() as u64, "{file}");
                source.read_at(0, &mut read).unwrap();
                assert!(read == *bytes, "{base}: {file}");
            }
            // The writers' own checks on the decrypted volume: whole, and closed clean. (An exFAT
            // volume Windows formatted may hold stale chains of free clusters: a leftover.)
            let report = if expect_format == "fat32" {
                disk_atlas_lib::fs::fat::write::check(Arc::clone(&opened.reader)).unwrap()
            } else {
                disk_atlas_lib::fs::exfat::write::check(Arc::clone(&opened.reader)).unwrap()
            };
            assert!(
                report.problems.iter().all(|p| !p.message.contains("dirty")
                    && !p.message.contains("cleanly")
                    && p.kind != disk_atlas_lib::fs::ProblemKind::Damage),
                "{base}: {report:?}"
            );
            println!("{base}: {report:?}");

            let list: Vec<String> = files
                .iter()
                .map(|(file, bytes)| {
                    let hash: String = Sha256::digest(bytes)
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                    format!(
                        "    {{ \"path\": \"Written by Disk Atlas/{file}\", \"size\": {}, \"sha256\": \"{hash}\" }}",
                        bytes.len()
                    )
                })
                .collect();
            std::fs::write(
                PathBuf::from(&out).join(format!("{name}.expect.json")),
                format!(
                    "{{\n  \"name\": \"{name}\",\n  \"format\": \"{expect_format}\",\n  \"unit\": \"F4\",\n  \"note\": \"written through the app's own BitLocker write path into a copy of {base}\",\n  \"password\": \"{password}\",\n  \"dirty\": false,\n  \"files\": [\n{}\n  ]\n}}\n",
                    list.join(",\n")
                ),
            )
            .unwrap();
        }
    }

    /// Y4 C6: an encrypted APFS volume turned on for writing through the app's path
    /// (`DISK_ATLAS_APFS_ENC`: a copy of C2's `sample-orig.apfs`, password `apfs-TEST`): the volume
    /// is looked at without the password, a wrong one writes nothing, the right one unlocks it in the
    /// writer, what is written is ciphertext on the disk and reads back after unlocking again.
    #[test]
    #[ignore = "needs C2's encrypted sample: set DISK_ATLAS_APFS_ENC to a scratch copy"]
    fn an_encrypted_apfs_volume_is_written_through_the_app_and_read_again() {
        use crate::state::hfs_writer::HfsWriter;

        let Ok(path) = std::env::var("DISK_ATLAS_APFS_ENC") else {
            return;
        };
        let path = PathBuf::from(path);
        let before = std::fs::read(&path).unwrap();
        let whole = image::open(&path).unwrap().source;
        let len = whole.len();
        let found = apfs_write_check(Arc::clone(&whole)).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].locked, "{found:?}");
        let label = found[0].name.clone();
        let target = WriteTarget {
            path: path.clone(),
            group: SourceGroup::DiskImages,
            start: 0,
            len,
            label: label.clone().into(),
            format: "APFS",
            system: None,
            encryption: Some(Encryption::Apfs),
            set: None,
            journal: None,
        };
        let looked = preflight(&target, None);
        assert!(
            looked.refused.is_none() && looked.encryption == Some(Encryption::Apfs),
            "{looked:?}"
        );
        assert!(matches!(
            open_apfs_for_writing(&target, None, None, &[], Some("not the password")),
            Err(Error::WrongPassword)
        ));
        assert!(
            std::fs::read(&path).unwrap() == before,
            "a wrong password wrote"
        );

        let opened = open_apfs_for_writing(&target, None, None, &[], Some("apfs-TEST")).unwrap();
        let writer = HfsWriter::new(Arc::clone(&opened.fs)).expect("mounted for writing");
        let host = std::env::temp_dir().join(format!("c6-apfs-{}", std::process::id()));
        let folder = host.join("Written by Disk Atlas");
        std::fs::create_dir_all(&folder).unwrap();
        let note = b"a secret sentence written through the app, longer than a few bytes".to_vec();
        std::fs::write(folder.join("note.txt"), &note).unwrap();
        writer
            .copy_in(opened.fs.root(), std::slice::from_ref(&folder), &|_| true)
            .unwrap();
        std::fs::remove_dir_all(&host).unwrap();
        writer.close().unwrap();
        opened.handle.write.finish().unwrap();
        drop(writer);
        drop(opened);

        let written = std::fs::read(&path).unwrap();
        assert!(written != before, "nothing was written");
        assert!(
            !written.windows(16).any(|w| w == &note[..16]),
            "plain data on the disk"
        );
        let volumes = disk_atlas_lib::fs::apfs::mount(image::open(&path).unwrap().source).unwrap();
        let disk_atlas_lib::fs::VolumeState::Locked(locked) =
            volumes.into_iter().next().unwrap().state
        else {
            panic!("the volume reads as locked again")
        };
        let fs = locked.unlock("apfs-TEST").unwrap();
        let dir = fs
            .lookup(fs.root(), "Written by Disk Atlas")
            .unwrap()
            .expect("the folder");
        let file = fs.lookup(dir, "note.txt").unwrap().expect("the file");
        let source = fs.open(file, disk_atlas_lib::fs::Stream::Data).unwrap();
        let mut got = vec![0u8; note.len()];
        source.read_at(0, &mut got).unwrap();
        assert_eq!(got, note);

        // The row's own path after "Turn writing off": a fresh mount (new cache key), then the unlock.
        let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
        let fresh = FreshMount {
            target: target.clone(),
            container: Some(Content::Apfs),
        };
        let unlocker = fresh_unlocker(&fresh, None, &cache).expect("a fresh unlocker");
        let fs = unlocker.unlock("apfs-TEST").expect("unlocks again");
        let dir = fs
            .lookup(fs.root(), "Written by Disk Atlas")
            .unwrap()
            .expect("the folder after a fresh unlock");
        let file = fs.lookup(dir, "note.txt").unwrap().expect("the file");
        let source = fs.open(file, disk_atlas_lib::fs::Stream::Data).unwrap();
        let mut again = vec![0u8; note.len()];
        source.read_at(0, &mut again).unwrap();
        assert_eq!(again, note);

        // "Turn writing off" on a container whose only volume is encrypted: it reads again with that volume
        // locked (found driving the window: this used to fail with "could not be mounted read-only again").
        let reopened = reopen_apfs_read_only(&target, None, &cache, false)
            .expect("the container reads again with its volume locked");
        assert!(
            reopened.is_empty(),
            "an encrypted volume has no file system until it is unlocked"
        );
    }

    /// Y4 C6, a VeraCrypt **system** drive through the app (`DISK_ATLAS_SYSENC`: a scratch copy of C5's
    /// `sys-abs.img`, an MBR drive with a FAT16 system partition at 1 MiB, SHA-512, PIM 1): the confirmation names
    /// a Windows system partition, a wrong password writes nothing, the drive is opened whole, the boot track
    /// stays, the written files read back through the kept reader and through a fresh-mount unlocker.
    #[test]
    #[ignore = "needs C5's sys-abs.img: set DISK_ATLAS_SYSENC to a scratch copy"]
    fn a_veracrypt_system_drive_is_written_through_the_app_and_read_again() {
        use crate::state::hfs_writer::HfsWriter;
        use disk_atlas_lib::crypt::veracrypt::VeraSecret;
        use std::time::Duration;

        let Ok(path) = std::env::var("DISK_ATLAS_SYSENC") else {
            return;
        };
        let path = PathBuf::from(path);
        let before = std::fs::read(&path).unwrap();
        let secret = VeraSecret {
            password: "correct horse battery staple 42".into(),
            pim: 1,
            ..Default::default()
        };
        // The system partition (at 1 MiB, to the end of the drive); the drive itself is what gets opened.
        let target = WriteTarget {
            path: path.clone(),
            group: SourceGroup::DiskImages,
            start: 1 << 20,
            len: before.len() as u64 - (1 << 20),
            label: "System".into(),
            format: "FAT16",
            system: None,
            encryption: Some(Encryption::VeraCryptSystem),
            set: None,
            journal: None,
        };
        let found = preflight(&target, None);
        assert!(
            found.encryption == Some(Encryption::VeraCryptSystem) && found.refused.is_none(),
            "{found:?}"
        );
        let (_, detail) = confirm_text_for("Data", &found);
        assert!(
            detail.contains("Windows system partition"),
            "the question names a Windows system partition: {detail}"
        );
        let wrong = VeraSecret {
            password: "not the password 1234".into(),
            ..secret.clone()
        };
        assert!(matches!(
            open_encrypted_for_writing(&target, None, &wrong.encode()),
            Err(Error::WrongPassword)
        ));
        assert!(
            std::fs::read(&path).unwrap() == before,
            "a wrong secret wrote"
        );
        // Another partition's range is not the encrypted area: the whole drive is open, so this is the fence.
        let elsewhere = WriteTarget {
            start: 2 << 20,
            len: before.len() as u64 - (2 << 20),
            ..target.clone()
        };
        assert!(open_encrypted_for_writing(&elsewhere, None, &secret.encode()).is_err());
        assert!(
            std::fs::read(&path).unwrap() == before,
            "a refused open wrote"
        );
        let fresh_elsewhere = FreshMount {
            target: elsewhere,
            container: None,
        };
        let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
        let unlocker = fresh_unlocker(&fresh_elsewhere, None, &cache).expect("an unlocker");
        assert!(unlocker.unlock(&secret.encode()).is_err());
        // The same drive opened as an ordinary container is not a volume.
        let ordinary = WriteTarget {
            encryption: Some(Encryption::VeraCrypt),
            ..target.clone()
        };
        assert!(open_encrypted_for_writing(&ordinary, None, &secret.encode()).is_err());

        let opened = open_encrypted_for_writing(&target, None, &secret.encode()).unwrap();
        let writer = HfsWriter::new(Arc::clone(&opened.fs)).expect("mounted for writing");
        let host = std::env::temp_dir().join(format!("c6-sys-{}", std::process::id()));
        let folder = host.join("Written by Disk Atlas");
        std::fs::create_dir_all(&folder).unwrap();
        let big: Vec<u8> = (0..2u32 << 20)
            .map(|i| (i.wrapping_mul(31) >> 3) as u8)
            .collect();
        std::fs::write(folder.join("note.txt"), b"hello through the app").unwrap();
        std::fs::write(folder.join("big.bin"), &big).unwrap();
        writer
            .copy_in(opened.fs.root(), std::slice::from_ref(&folder), &|_| true)
            .unwrap();
        std::fs::remove_dir_all(&host).unwrap();
        let _ = writer.close_if_idle(Duration::ZERO).unwrap();
        writer.close().unwrap();
        drop(writer);

        let written = std::fs::read(&path).unwrap();
        assert!(written != before, "nothing was written");
        assert!(
            written[..1 << 20] == before[..1 << 20],
            "the boot track, the header or the space before the partition changed"
        );
        assert!(
            !written
                .chunks(512)
                .any(|sector| sector.starts_with(&big[..64])),
            "plain data on the disk"
        );
        let read_back = |fs: &Arc<dyn FileSystem>| {
            let dir = fs
                .lookup(fs.root(), "Written by Disk Atlas")
                .unwrap()
                .expect("the folder");
            let node = fs.lookup(dir, "big.bin").unwrap().expect("the file");
            let source = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
            let mut read = vec![0; big.len()];
            source.read_at(0, &mut read).unwrap();
            assert!(read == big, "the big file differs");
        };
        let fs = reopen_unlocked_read_only(
            &target,
            opened.content,
            Arc::clone(&opened.reader),
            &cache,
            false,
        )
        .unwrap();
        read_back(&fs);
        let fresh = FreshMount {
            target: target.clone(),
            container: None,
        };
        let unlocker = fresh_unlocker(&fresh, None, &cache).expect("a fresh unlocker");
        let fs = unlocker.unlock(&secret.encode()).expect("unlocks again");
        assert!(unlocker.cipher().is_some_and(|cipher| !cipher.is_empty()));
        read_back(&fs);
    }

    /// A VeraCrypt system drive's row has its own format and confirmation, and its open is a proven container.
    #[test]
    fn a_system_drive_row_has_its_own_encryption() {
        assert_eq!(
            Encryption::of_container(VERACRYPT_SYSTEM),
            Some(Encryption::VeraCryptSystem)
        );
        assert!(
            Encryption::VeraCryptSystem
                .note()
                .contains("Windows system partition")
        );
        let target = WriteTarget {
            path: PathBuf::from("x.img"),
            group: SourceGroup::DiskImages,
            start: 4096,
            len: 8192,
            label: "System".into(),
            format: "",
            system: None,
            encryption: Some(Encryption::VeraCryptSystem),
            set: None,
            journal: None,
        };
        assert!(target.proven_container());
    }

    /// Y4 C6: only a VeraCrypt volume (no signature the device guard could find) asks the helper and the
    /// direct open for the proven-container variant; the row's format "VeraCrypt" is what makes its
    /// write target carry that encryption.
    #[test]
    fn only_a_veracrypt_target_asks_for_the_proven_container_open() {
        let target = |encryption| WriteTarget {
            path: PathBuf::from("/dev/sdb"),
            group: SourceGroup::Disks,
            start: 0,
            len: 1 << 20,
            label: "Vol".into(),
            format: "FAT32",
            system: None,
            encryption,
            set: None,
            journal: None,
        };
        assert_eq!(
            Encryption::of_container("VeraCrypt"),
            Some(Encryption::VeraCrypt)
        );
        assert!(target(Encryption::of_container("VeraCrypt")).proven_container());
        for other in ["LUKS", "Core Storage", "APFS", "BitLocker"] {
            assert!(!target(Encryption::of_container(other)).proven_container());
        }
        assert!(!target(None).proven_container());
    }

    /// "Turn writing off" on an APFS container that reads as nothing (no volume mounts and none is locked) is
    /// an error, not an empty success that would leave the rows on the closed writer.
    #[test]
    fn an_apfs_container_that_does_not_read_is_an_error_not_an_empty_list() {
        let path = std::env::temp_dir().join(format!("atlas-c6-zero-{}.img", std::process::id()));
        std::fs::write(&path, vec![0u8; 1 << 20]).unwrap();
        let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 20));
        let target = WriteTarget {
            path: path.clone(),
            group: SourceGroup::DiskImages,
            start: 0,
            len: 1 << 20,
            label: "Zero".into(),
            format: "",
            system: None,
            encryption: None,
            set: None,
            journal: None,
        };
        let result = reopen_apfs_read_only(&target, None, &cache, false);
        std::fs::remove_file(&path).ok();
        assert!(
            result.is_err(),
            "a container that reads as nothing is not a success"
        );
    }

    /// A volume locked again whose disk cannot be mounted afresh has no unlocker: "Unlock…" then says
    /// "The disk could not be read again" and never serves the stale unlocker's blocks.
    #[test]
    fn a_fresh_mount_of_a_disk_that_cannot_be_read_gives_no_unlocker() {
        let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 20));
        for container in [Some(Content::Luks), Some(Content::CoreStorage), None] {
            let fresh = FreshMount {
                target: WriteTarget {
                    path: PathBuf::from("Z:\\no\\such\\disk\\image.img"),
                    group: SourceGroup::DiskImages,
                    start: 0,
                    len: 1 << 20,
                    label: "Gone".into(),
                    format: "",
                    system: None,
                    encryption: None,
                    set: None,
                    journal: None,
                },
                container,
            };
            assert!(fresh_unlocker(&fresh, None, &cache).is_none());
        }
    }
}
