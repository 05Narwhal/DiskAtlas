// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 someone A. Loy.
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

//! What the sidebar lists: the places the app can browse.
//!
//! The host's home folder and drives, physical disks and opened disk images. A disk or an image
//! is a [`Disk`] that groups one [`Source`] per volume. A volume whose format has a reader is
//! mounted right after probing; every other volume is [`Availability::Unsupported`] (or
//! [`Availability::Failed`] when mounting failed) and backed by [`Unavailable`].
//!
//! Everything that touches a device or an image runs on the background executor. The functions
//! that decide what a disk contains ([`lay_out`], [`prepare`]) are plain and GPUI-free so they can
//! be tested with in-memory disks.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::components::disk_strip::{self, SegmentKind};
use crate::platform::guarded::SpawnCaught;
use crate::platform::ios::{IosDevice, IosNames, IosState};
use crate::state::archives::{ExtractMode, archive_stem, eviction_choice, open_failure_text};
use crate::state::device_access::DeviceAccess;
use crate::state::navigation::{Location, Navigation};
use crate::state::portable::PortableWriter;
use crate::state::transfer_queue::device_key;
use crate::state::transfers::{Place, Spec, Transfers, Work};
use disk_atlas_lib::archive::{ArchiveFs, ArchiveOptions, ExtractionCache};
use disk_atlas_lib::error::{Error, Result as EngineResult};
use disk_atlas_lib::fs::native::{self, NativeFs, exact_path};
use disk_atlas_lib::fs::probe::{
    ContainerVolume, Content, LockedVolume, Mount, Unlocked, VolumeRole, VolumeState,
    mount as mount_content, probe as probe_content,
};
use disk_atlas_lib::fs::{DirStream, FileSystem, Metadata, NodeId, SnapshotInfo, VolumeInfo};
use disk_atlas_lib::image::{self, ImageFormat};
use disk_atlas_lib::io::block::{BlockSource, Slice};
use disk_atlas_lib::io::cache::{CachedSource, ChunkCache, DEFAULT_BUDGET};
use disk_atlas_lib::io::device::{self, Bus, DeviceInfo, HostVolume};
use disk_atlas_lib::io::file::FileSource;
use disk_atlas_lib::ipc::{Device, HelperSession};
use disk_atlas_lib::layer::{self, Member};
use disk_atlas_lib::mac::sidecar_fs::SidecarFs;
use disk_atlas_lib::mac::trash::{TrashFolder, TrashKind, find_trash};
use disk_atlas_lib::partition::{self, Guid, Partition, PartitionType, Scheme, TypeHint};
use gpui::{
    AnyWindowHandle, App, Context, Entity, EntityId, EventEmitter, SharedString, Subscription,
    Task, WeakEntity, WindowId,
};
use std::sync::{Mutex, OnceLock};

mod disc;
pub use disc::{BurnView, DiscOption, DiscOptions, Phase as BurnPhase};
mod rebuild;
mod second_device;
pub use second_device::{DeviceOffer, DeviceRole};
mod sets;
pub use rebuild::PendingState;
mod writing;
pub use writing::{WriteOffer, bin_context, confirm_text_for, experimental_on, write_error_text};

/// Names a source for as long as the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceId(u32);

impl SourceId {
    /// A fixed id for tests.
    #[cfg(test)]
    pub fn for_test(n: u32) -> Self {
        Self(n)
    }
}

/// Names a disk or an opened image for as long as the app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiskId(u32);

impl DiskId {
    /// A fixed id for tests.
    #[cfg(test)]
    pub fn for_test(n: u32) -> Self {
        Self(n)
    }
}

/// The sidebar group a source is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceGroup {
    /// Physical disks and their volumes.
    Disks,
    /// Opened disk images.
    DiskImages,
    /// Folders and drives of the host.
    ThisComputer,
    /// Archives opened as folders. The sidebar never lists this group: an archive is reached
    /// from the folder holding it.
    Archives,
}

/// Where a source comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    /// A folder or drive of the host.
    Host,
    /// An archive file of the host, opened as a folder.
    Archive {
        /// The archive file.
        path: PathBuf,
    },
    /// One volume of a disk or image: the bytes `start..start + len` of it.
    Volume {
        /// The disk or image it lies on.
        disk: DiskId,
        /// Byte offset of the volume on the disk.
        start: u64,
        /// Length of the volume in bytes.
        len: u64,
    },
    /// A whole disk or image that could not be opened or whose map could not be read.
    WholeDisk {
        /// The disk or image.
        disk: DiskId,
    },
    /// One storage of a phone or camera (MTP or PTP): read-only.
    Portable {
        /// The device.
        disk: DiskId,
        /// The storage's object id on the device.
        storage: String,
        /// What writes to the storage go through; `None` when it could not be opened.
        writer: Option<PortableWriter>,
    },
}

/// A partition the computer needs and a person does not browse: the sidebar keeps these behind
/// "other partitions" even when Disk Atlas can read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemKind {
    /// The EFI system partition.
    Efi,
    /// Microsoft's reserved partition.
    MicrosoftReserved,
    /// An Apple boot or recovery partition.
    AppleBoot,
    /// The BIOS boot partition of a GPT disk.
    BiosBoot,
    /// A Windows recovery or OEM service partition.
    Recovery,
    /// A volume the host mounted without a drive letter (Windows `\\?\Volume{GUID}\`).
    NoLetter,
}

/// Apple boot and recovery (`426F6F74-0000-11AA-AA11-00306543ECAC`).
const APPLE_BOOT: Guid = Guid::from_fields(
    0x426F_6F74,
    0x0000,
    0x11AA,
    [0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC],
);
/// Apple TV recovery (`5265636F-7665-11AA-AA11-00306543ECAC`).
const APPLE_TV_RECOVERY: Guid = Guid::from_fields(
    0x5265_636F,
    0x7665,
    0x11AA,
    [0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC],
);
/// Microsoft reserved (`E3C9E316-0B5C-4DB8-817D-F92DF00215AE`).
const MICROSOFT_RESERVED: Guid = Guid::from_fields(
    0xE3C9_E316,
    0x0B5C,
    0x4DB8,
    [0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE],
);
/// BIOS boot (`21686148-6449-6E6F-744E-656564454649`).
const BIOS_BOOT: Guid = Guid::from_fields(
    0x2168_6148,
    0x6449,
    0x6E6F,
    [0x74, 0x4E, 0x65, 0x65, 0x64, 0x45, 0x46, 0x49],
);

/// Windows recovery environment (`DE94BBA4-06D1-4D40-A16A-BFD50179D6AC`).
const WINDOWS_RECOVERY: Guid = Guid::from_fields(
    0xDE94_BBA4,
    0x06D1,
    0x4D40,
    [0xA1, 0x6A, 0xBF, 0xD5, 0x01, 0x79, 0xD6, 0xAC],
);

impl SystemKind {
    /// What the partition is called when its map gives it no name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Efi => "EFI System",
            Self::MicrosoftReserved => "Microsoft Reserved",
            Self::AppleBoot => "Apple Boot",
            Self::BiosBoot => "BIOS Boot",
            Self::Recovery => "Recovery",
            Self::NoLetter => "Volume without a letter",
        }
    }

    /// One line, in plain words, of why the sidebar keeps it out of the way.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Efi => {
                "EFI system partition. The computer starts up from it; it holds no files of yours."
            }
            Self::MicrosoftReserved => {
                "Microsoft reserved partition. Windows keeps it empty on purpose."
            }
            Self::AppleBoot => {
                "Apple boot or recovery partition. macOS uses it to start up and repair itself."
            }
            Self::BiosBoot => "BIOS boot partition. A boot loader uses it; it holds no files.",
            Self::NoLetter => "Windows keeps this volume without a drive letter, for its own use.",
            Self::Recovery => {
                "Recovery or maker's service partition. The computer uses it to repair itself."
            }
        }
    }

    /// The system kind a partition's type marks, if any.
    fn of(partition: &Partition) -> Option<Self> {
        match &partition.kind {
            PartitionType::Gpt(guid) if *guid == MICROSOFT_RESERVED => {
                return Some(Self::MicrosoftReserved);
            }
            PartitionType::Gpt(guid) if *guid == BIOS_BOOT => return Some(Self::BiosBoot),
            PartitionType::Gpt(guid) if *guid == WINDOWS_RECOVERY => return Some(Self::Recovery),
            // Hidden NTFS recovery (0x27), OEM service (0x12) and Dell utility (0xDE).
            PartitionType::Mbr(0x27 | 0x12 | 0xDE) => return Some(Self::Recovery),
            PartitionType::Gpt(guid) if *guid == APPLE_BOOT || *guid == APPLE_TV_RECOVERY => {
                return Some(Self::AppleBoot);
            }
            PartitionType::Apm(kind) if kind.starts_with("Apple_Boot") => {
                return Some(Self::AppleBoot);
            }
            _ => {}
        }
        (partition.hint == TypeHint::EfiSystem).then_some(Self::Efi)
    }
}

/// Whether the app can browse a source, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    /// The filesystem can be listed.
    Browsable,
    /// The volume holds a format that has no reader yet.
    Unsupported {
        /// The format's name for the user ("HFS+").
        format: SharedString,
    },
    /// Reading the disk needs administrator rights.
    NeedsElevation,
    /// The disk or image could not be opened or read. The text says why, for the user.
    Failed(SharedString),
    /// An optical drive with no disc in it.
    NoDisc,
    /// The disk or drive this place lay on was unplugged. Never stored on a source: the listing
    /// shows it for a place whose source is gone.
    Disconnected,
    /// An encrypted volume (LUKS, BitLocker, FileVault) that a password opens. `Sources` keeps
    /// what unlocks it; the sidebar row says "Unlock…".
    Locked,
    /// A phone that shows no storage until it is unlocked and set to transfer files.
    DeviceLocked,
    /// An iPhone or iPad that waits for the user (unlock, or "Trust this computer"). The texts
    /// say what to do.
    DeviceWaiting {
        title: SharedString,
        detail: SharedString,
    },
}

impl Availability {
    /// True when the source can be listed.
    pub fn is_browsable(&self) -> bool {
        matches!(self, Self::Browsable)
    }
}

/// One browsable place.
#[derive(Clone)]
pub struct Source {
    /// Identifies the source.
    pub id: SourceId,
    /// The sidebar group it belongs to.
    pub group: SourceGroup,
    /// What the sidebar calls it.
    pub label: SharedString,
    /// The filesystem's name shown at the right of the sidebar row ("HFS+"). `None` for host
    /// folders and for a whole disk that could not be read.
    pub format: Option<SharedString>,
    /// The filesystem to read: a real one, or [`Unavailable`] when `availability` says no.
    pub fs: Arc<dyn FileSystem>,
    /// Where the source comes from.
    pub kind: SourceKind,
    /// Whether it can be browsed.
    pub availability: Availability,
    /// Set for a partition the computer needs rather than a person (EFI, boot, reserved).
    pub system: Option<SystemKind>,
    /// What a volume of a container (APFS) is for, when the container says. The sidebar orders
    /// and dims by it; it never decides what can be read.
    pub role: Option<VolumeRole>,
    /// Set for an earlier state of a volume, opened from its snapshot row. Such a source is not
    /// one of its disk's `volumes`: the sidebar lists it under its volume.
    pub snapshot: Option<SnapshotOf>,
}

/// What a snapshot source shows: an earlier state of `volume`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotOf {
    /// The volume it is a snapshot of.
    pub volume: SourceId,
    /// The snapshot's id on that volume.
    pub id: u64,
}

/// `snapshots` newest first; one without a date last. Ties keep the higher id first.
fn newest_first(mut snapshots: Vec<SnapshotInfo>) -> Vec<SnapshotInfo> {
    snapshots.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
    snapshots
}

/// Where a volume of a container goes among its siblings: Data and volumes without a role first,
/// then System, then Preboot, Recovery and VM (design/m7-apfs.md §8).
pub fn role_rank(role: Option<VolumeRole>) -> u8 {
    match role {
        Some(VolumeRole::System) => 1,
        Some(VolumeRole::Preboot) => 2,
        Some(VolumeRole::Recovery) => 3,
        Some(VolumeRole::Vm) => 4,
        // `VolumeRole` is non-exhaustive: a role the app does not know yet is listed like Data.
        None | Some(VolumeRole::Data | _) => 0,
    }
}

/// True for the roles the sidebar dims, because they are rarely what anyone wants: Preboot,
/// Recovery and VM.
pub fn is_quiet_role(role: Option<VolumeRole>) -> bool {
    role_rank(role) >= 2
}

/// The volumes of one disk that lie on the same bytes: the volumes of one container, or a volume
/// alone in its partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Byte offset on the disk.
    pub start: u64,
    /// Length in bytes.
    pub len: u64,
    /// The volumes, in sidebar order. Never empty.
    pub volumes: Vec<SourceId>,
}

impl Span {
    /// The volume that stands for the span: `current` when it is one of them, else the first.
    pub fn lead(&self, current: Option<SourceId>) -> Option<SourceId> {
        current
            .filter(|id| self.volumes.contains(id))
            .or_else(|| self.volumes.first().copied())
    }

    /// True when `id` is one of the span's volumes.
    pub fn holds(&self, id: Option<SourceId>) -> bool {
        id.is_some_and(|id| self.volumes.contains(&id))
    }
}

/// Groups `(source, start, len)` volumes, in disk order, into spans: neighbours on the same bytes
/// are one span. The volumes of a container are added next to each other, so they meet here.
fn group_spans(volumes: &[(SourceId, u64, u64)]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::with_capacity(volumes.len());
    for &(id, start, len) in volumes {
        match spans.last_mut() {
            Some(span) if span.start == start && span.len == len => span.volumes.push(id),
            _ => spans.push(Span {
                start,
                len,
                volumes: vec![id],
            }),
        }
    }
    spans
}

/// The bytes of a disk of `size` that lie in no partition `(start, len)`: the gaps the disk
/// strip draws as unallocated (0.1 percent of the disk or more; smaller ones are alignment).
fn unallocated(parts: &[(u64, u64)], size: u64) -> u64 {
    disk_strip::layout(size, parts)
        .iter()
        .filter(|segment| segment.kind == SegmentKind::Unallocated)
        .fold(0, |free, segment| free.saturating_add(segment.len))
}

/// A physical disk or an opened disk image, and the sources it holds.
pub struct Disk {
    /// Identifies the disk.
    pub id: DiskId,
    /// `Disks` or `DiskImages`.
    pub group: SourceGroup,
    /// What the sidebar calls it: the model, or the file name of an image.
    pub label: SharedString,
    /// The device path or the image file, as opened.
    pub path: PathBuf,
    /// Size in bytes; 0 when it could not be opened.
    pub size: u64,
    /// Removable media or attached over USB.
    pub removable: bool,
    /// The bus the device sits on; `Other` for an image.
    pub bus: Bus,
    /// A CD, DVD or Blu-ray drive.
    pub optical: bool,
    /// The drive can write discs (from its write features, `y4-writers.md` section 10).
    pub burner: bool,
    /// Media is in the drive; true for fixed disks and images.
    pub media_present: bool,
    /// The kind of partition map. `None`: no map (the whole disk is one volume) or not read.
    pub scheme: Option<Scheme>,
    /// The volumes, in map order.
    pub volumes: Vec<SourceId>,
    /// Bytes that lie in no partition of the map; 0 without a map.
    pub unallocated: u64,
    /// The source that stands for the whole disk when it could not be opened or its map could
    /// not be read. Then `volumes` is empty.
    pub whole: Option<SourceId>,
    /// Set for a phone or camera read through WPD; `None` for every disk and image.
    pub portable: Option<Portable>,
    /// Set for a multi-device set put together from members of other disks (`sets`).
    pub set: Option<sets::DiskSet>,
    /// An image whose blocks stay where they are (raw, fixed VHD).
    pub in_place: bool,
}

/// What a portable device is, for its icon and the format shown on its storages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortableKind {
    Phone,
    Camera,
    Other,
}

/// The device behind a portable [`Disk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Portable {
    pub kind: PortableKind,
    /// The id the system gives the device.
    pub device_id: String,
}

/// "PTP" for a camera, "MTP" for everything else.
fn portable_format(kind: PortableKind) -> &'static str {
    match kind {
        PortableKind::Camera => "PTP",
        PortableKind::Phone | PortableKind::Other => "MTP",
    }
}

/// What `add_portable` needs to know of the device itself.
struct PortableDisk {
    /// Identifies the disk row.
    path: PathBuf,
    device_id: String,
    name: String,
    kind: PortableKind,
    /// Shown at the right of each storage.
    format: &'static str,
    /// What the device's single source says while it has no storage.
    waiting: Availability,
}

/// A storage of a portable device as the background executor opened it.
struct PortableOpened {
    object_id: String,
    name: String,
    capacity: Option<u64>,
    /// The filesystem, or why it could not be opened.
    fs: Result<Arc<dyn FileSystem>, String>,
    /// The write side of the filesystem, when it opened.
    writer: Option<PortableWriter>,
}

/// How a device list differs from the one before, by device id.
#[derive(Debug, Default, PartialEq, Eq)]
struct PortableDiff {
    removed: Vec<String>,
    added: Vec<String>,
    /// Same device, other storages (a phone unlocked).
    changed: Vec<String>,
}

/// Compares two listings of `(device id, storage object ids)`.
fn diff_portable(known: &[(String, Vec<String>)], now: &[(String, Vec<String>)]) -> PortableDiff {
    let sorted = |ids: &[String]| {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    };
    let mut diff = PortableDiff::default();
    for (id, _) in known {
        if !now.iter().any(|(have, _)| have == id) {
            diff.removed.push(id.clone());
        }
    }
    for (id, storages) in now {
        match known.iter().find(|(have, _)| have == id) {
            None => diff.added.push(id.clone()),
            Some((_, before)) if sorted(before) != sorted(storages) => {
                diff.changed.push(id.clone());
            }
            Some(_) => {}
        }
    }
    diff
}

/// Compares two listings of iPhones and iPads: a device is the same while its udid and state
/// are; the same udid in another state (locked, then unlocked) is `changed`.
fn diff_ios(known: &[IosDevice], now: &[IosDevice]) -> PortableDiff {
    let key = |device: &IosDevice| (device.udid.clone(), vec![format!("{:?}", device.state)]);
    let known: Vec<_> = known.iter().map(key).collect();
    let now: Vec<_> = now.iter().map(key).collect();
    diff_portable(&known, &now)
}

/// The title and the detail line of a device that waits for the user.
fn ios_wait_text(state: IosState, name: &str) -> (String, String) {
    match state {
        IosState::Locked => (
            format!("Unlock {name}"),
            "Disk Atlas shows its files a few seconds after it is unlocked.".to_owned(),
        ),
        IosState::TrustRequired | IosState::NotPaired | IosState::Ready => {
            let more = if cfg!(windows) {
                "If it never asks, open Apple Devices or iTunes once with it connected."
            } else {
                "If it never asks, unplug it and plug it in again."
            };
            (
                format!("Trust this computer on {name}"),
                format!("Unlock it and tap Trust when it asks. {more}"),
            )
        }
    }
}

/// True when the WPD device `wpd_id` (a PnP id carrying the serial) is the iPhone `udid`.
#[cfg_attr(not(windows), allow(dead_code))]
fn same_iphone(wpd_id: &str, udid: &str) -> bool {
    let udid: String = udid
        .chars()
        .filter(|c| *c != '-')
        .flat_map(char::to_lowercase)
        .collect();
    udid.len() >= 24 && wpd_id.to_lowercase().contains(&udid)
}

/// The hint under an iPhone seen only through WPD: photos only, and what to install for the rest.
fn ios_missing_hint(service: &str) -> String {
    format!("Photos only. {service}")
}

/// True when the WPD device `wpd_id` is an Apple one (USB vendor 05AC).
fn is_apple_wpd(wpd_id: &str) -> bool {
    wpd_id.to_lowercase().contains("vid_05ac")
}

/// True when the WPD device `wpd_id` is one of the ready iPhones `ready` (udids). The WPD id of an
/// iPhone is its interface (`…&mi_00#7&64e2e35&1&0000`), which carries the serial only on some
/// systems; when it does not, one Apple WPD device (`apple_wpd` of them listed) and one ready
/// iPhone are taken to be the same phone.
#[cfg_attr(not(windows), allow(dead_code))]
fn wpd_twin(wpd_id: &str, ready: &[&str], apple_wpd: usize) -> bool {
    ready.iter().any(|udid| same_iphone(wpd_id, udid))
        || (is_apple_wpd(wpd_id) && apple_wpd == 1 && ready.len() == 1)
}

/// What the sidebar calls one volume of an iPhone: the names Windows gives.
fn ios_volume_name(object_id: &str) -> &'static str {
    match object_id {
        "media" => "Internal Storage",
        _ => "Apps",
    }
}

/// The path that identifies an iPhone's row, so it never collides with a drive or a PnP id.
fn ios_path(udid: &str) -> PathBuf {
    PathBuf::from(format!("ios:{udid}"))
}

/// What one poll of the iPhones and iPads found.
struct IosPolled {
    /// The device names the poll learned, handed back for the next one.
    names: IosNames,
    outcome: IosOutcome,
}

enum IosOutcome {
    /// usbmuxd is not reachable.
    ServiceMissing,
    /// Listing failed; the rows stay as they were.
    Failed(String),
    Listed {
        now: Vec<IosDevice>,
        /// Udids of the devices that are gone.
        removed: Vec<String>,
        /// New devices and devices in another state (`true`), with their volumes opened when
        /// they are ready.
        opened: Vec<(IosDevice, Vec<PortableOpened>, bool)>,
    },
}

/// Lists the iPhones and iPads, compares them with `known` and opens the volumes of the ready
/// new ones. Blocking.
fn ios_poll(
    known: &[IosDevice],
    mut names: IosNames,
    cell: &OnceLock<Option<Arc<ExtractionCache>>>,
    dir: Option<PathBuf>,
    cache_bytes: u64,
) -> IosPolled {
    use crate::platform::ios::{self, IosError};
    let now = match ios::list_devices(&mut names) {
        Ok(now) => now,
        Err(IosError::ServiceMissing) => {
            return IosPolled {
                names,
                outcome: IosOutcome::ServiceMissing,
            };
        }
        Err(IosError::Device(text)) => {
            return IosPolled {
                names,
                outcome: IosOutcome::Failed(text),
            };
        }
    };
    names.retain(|udid, _| now.iter().any(|device| &device.udid == udid));
    let diff = diff_ios(known, &now);
    let mut opened = Vec::new();
    let mut cache = None;
    for device in &now {
        let replaces = diff.changed.contains(&device.udid);
        if !replaces && !diff.added.contains(&device.udid) {
            continue;
        }
        let mut volumes = Vec::new();
        if device.state == IosState::Ready {
            let cache = cache
                .get_or_insert_with(|| shared_cache(cell, dir.clone(), cache_bytes))
                .clone();
            // The two volumes Windows shows too (x6 Z6: the photos are in Internal Storage's
            // `DCIM`, so they get no entry of their own).
            let open = |object_id: &str| -> Result<Arc<ios::IosFs>, String> {
                let cache = cache
                    .clone()
                    .ok_or_else(|| String::from("no cache folder"))?;
                let label = String::from(ios_volume_name(object_id));
                match object_id {
                    "media" => ios::open_media(&device.udid, label, cache),
                    _ => ios::open_apps(&device.udid, label, cache),
                }
                .map_err(|error| error.to_string())
            };
            for object_id in ["media", "apps"] {
                let opened = open(object_id);
                // Writes go through AFC, behind the app's own action and confirmation (3.7).
                let writer = opened.as_ref().ok().cloned().map(PortableWriter::ios);
                volumes.push(PortableOpened {
                    object_id: object_id.to_owned(),
                    name: ios_volume_name(object_id).to_owned(),
                    capacity: if object_id == "media" {
                        device.capacity
                    } else {
                        None
                    },
                    fs: opened.map(|fs| fs as Arc<dyn FileSystem>),
                    writer,
                });
            }
        }
        opened.push((device.clone(), volumes, replaces));
    }
    IosPolled {
        names,
        outcome: IosOutcome::Listed {
            now,
            removed: diff.removed,
            opened,
        },
    }
}

/// Deletes the files in `dir` whose name starts with `prefix`: spool files a crash left behind.
fn sweep_spool(dir: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(prefix)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The one extraction cache of the app, made on first use in `dir` with room for `cache_bytes`
/// (a later change of the setting applies after a restart). Making it also removes the spool
/// files of a crashed run.
fn shared_cache(
    cell: &OnceLock<Option<Arc<ExtractionCache>>>,
    dir: Option<PathBuf>,
    cache_bytes: u64,
) -> Option<Arc<ExtractionCache>> {
    cell.get_or_init(|| {
        dir.and_then(|dir| {
            #[cfg(windows)]
            sweep_spool(&dir, crate::platform::wpd::SPOOL_PREFIX);
            sweep_spool(&dir, crate::platform::ios::SPOOL_PREFIX);
            ExtractionCache::new(dir, cache_bytes).ok()
        })
        .map(Arc::new)
    })
    .clone()
}

impl Disk {
    /// The source choosing this disk opens: its first volume, or the whole-disk source.
    pub fn first_source(&self) -> Option<SourceId> {
        self.volumes.first().copied().or(self.whole)
    }

    /// The disk can be ejected: a physical removable, optical, USB, SD or MMC device.
    pub fn can_eject(&self) -> bool {
        self.portable.is_none() && can_eject(self.group, self.removable, self.optical, self.bus)
    }

    /// An optical drive with no disc in it: its tray can be closed.
    pub fn can_close_tray(&self) -> bool {
        self.group == SourceGroup::Disks && self.optical && !self.media_present
    }
}

/// Whether a disk offers Eject (`x2-look-reach-preview.md` 3.3).
fn can_eject(group: SourceGroup, removable: bool, optical: bool, bus: Bus) -> bool {
    group == SourceGroup::Disks
        && (removable || optical || matches!(bus, Bus::Usb | Bus::Sd | Bus::Mmc))
}

/// How long the poll leaves a disk the user ejected out of the list while the system still
/// reports it.
const EJECT_QUIET: Duration = Duration::from_secs(10);

/// A disk the user ejected: the poll does not add it back while it is still listed in the same
/// media state.
#[derive(Debug, Clone)]
struct Ejected {
    path: PathBuf,
    media_present: bool,
    at: Instant,
}

/// True when the poll should ignore the listed device `path`: it was ejected a moment ago and its
/// media state is the one it had then. An optical drive whose disc came out lists as another
/// state, so it shows up again as "No disc".
fn is_quiet(ejected: &[Ejected], path: &Path, media_present: bool, now: Instant) -> bool {
    ejected.iter().any(|e| {
        e.path == path
            && e.media_present == media_present
            && now.saturating_duration_since(e.at) < EJECT_QUIET
    })
}

/// The sentence for a refused or failed eject of the disk called `label`.
pub fn eject_error_text(label: &str, error: &Error) -> String {
    match error {
        Error::InUse { holders } if holders.is_empty() => {
            format!("{label} is in use by another program.")
        }
        Error::InUse { holders } => format!(
            "{label} is in use by {}. Close them and try again.",
            holders.join(", ")
        ),
        other => format!("Could not eject {label}: {other}"),
    }
}

/// What changed in [`Sources`].
pub enum SourcesEvent {
    /// The list of sources changed.
    Changed,
    /// The user asked for this source (opening an image) and it is ready to be shown.
    Selected(SourceId),
    /// A disk that needed permission was read through the helper and replaced: the sources in
    /// `old` are gone. `new` is the first source of the replacement, when it has one.
    Replaced {
        old: Vec<SourceId>,
        new: Option<SourceId>,
    },
    /// Disks or drive letters were unplugged: these sources are gone. A window showing one of
    /// them shows "Disconnected".
    Removed(Vec<SourceId>),
    /// Writing was turned off for this volume: what its search index holds may no longer match
    /// the disk, so the index is built again.
    VolumeWritten(SourceId),
    /// This volume's files read differently now (another second device): what was made from
    /// their content is stale.
    Reread(SourceId),
    /// Writing was turned on or off for a volume: what may be done in its folders changed.
    WritingChanged,
    /// A line for the footer about a device action (ejecting, a refusal).
    Notice {
        /// The sentence.
        text: String,
        /// The action failed.
        failed: bool,
    },
}

/// What to do with an archive once it is open.
#[derive(Clone)]
enum ArchiveThen {
    /// Show it as a folder: `navigation` goes to its top, with `outer` before it.
    Show {
        outer: Location,
        navigation: WeakEntity<Navigation>,
    },
    /// Extract it (a transfers job).
    Extract(ExtractRequest),
}

/// "Extract here", "Extract to a folder named for the archive" or "Extract to..." for one
/// archive file.
#[derive(Clone)]
pub struct ExtractRequest {
    pub mode: ExtractMode,
    /// The folder the extract writes into.
    pub dest: PathBuf,
    pub transfers: Entity<Transfers>,
    /// The window that asked, for the toast at the end.
    pub origin: Option<AnyWindowHandle>,
}

/// An archive that needs a password before it opens: the strip asks, then the open is retried.
struct PasswordAsk {
    path: PathBuf,
    then: ArchiveThen,
    /// A password was tried and refused.
    wrong: bool,
    /// The window it was asked from.
    window: Option<WindowId>,
    /// For an archive opened as a folder: where its window was then. The question goes when
    /// the window leaves that place.
    from: Option<(SourceId, NodeId)>,
}

/// An encrypted volume the unlock sheet asks the secret of.
struct VolumeAsk {
    id: SourceId,
    /// The window it was asked from: its sheet alone shows the question.
    window: Option<WindowId>,
    name: SharedString,
    /// The format's name ("APFS", "BitLocker", "LUKS").
    format: SharedString,
    hint: Option<SharedString>,
    /// Why the last try failed, when it was not a wrong secret.
    failure: Option<SharedString>,
    /// A password was tried and refused.
    wrong: bool,
    /// A password is being tried (key derivation is slow by design).
    trying: bool,
    /// The volume is already unlocked: the password turns writing on.
    write: bool,
}

/// What is asked: an archive (the strip above the footer) or an encrypted volume (the unlock
/// sheet) waiting for a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordQuestion {
    /// The archive's file name or the volume's name.
    pub name: SharedString,
    /// A password was tried and refused.
    pub wrong: bool,
    /// The question is for an encrypted volume, not an archive.
    pub volume: bool,
    /// The volume asked about; `None` for an archive. Two volumes may have the same name
    /// ("Partition 1" of two images): this tells their questions apart.
    pub source: Option<SourceId>,
    /// The window that asked; `None` when it is not known (every window shows it then).
    pub window: Option<WindowId>,
    /// The disk or image the volume lies on, as the sidebar calls it.
    pub on: Option<SharedString>,
    /// The volume's format name; empty for an archive.
    pub format: SharedString,
    /// Why the last try of a volume failed, when it was not a wrong password.
    pub failure: Option<SharedString>,
    /// The hint stored on the volume.
    pub hint: Option<SharedString>,
    /// A password is being tried.
    pub trying: bool,
    /// The password turns writing on for an unlocked volume.
    pub write: bool,
}

/// The window the user is in: the one a password question is asked from.
fn asking_window(cx: &App) -> Option<WindowId> {
    crate::views::aux_window::main_window(cx).map(|window| window.window_id())
}

/// Where `navigation` is.
fn place_of(navigation: &WeakEntity<Navigation>, cx: &App) -> Option<(SourceId, NodeId)> {
    let navigation = navigation.upgrade()?;
    let here = navigation.read(cx).current()?;
    Some((here.source(), here.node()))
}

/// The size of the extraction cache from the settings, in bytes.
fn cache_budget(cx: &App) -> u64 {
    let gigabytes = cx
        .try_global::<crate::state::settings::Settings>()
        .map_or(2, |settings| settings.int_of("archive.cache_gb"))
        .clamp(1, 64);
    u64::try_from(gigabytes)
        .unwrap_or(2)
        .saturating_mul(1024 * 1024 * 1024)
}

/// Opens the archive file at `path`. Blocking: call it on the background executor.
///
/// `cache` is the one extraction cache of the app, made on the first open in `dir` with room for
/// `cache_bytes` (a later change of the setting applies after a restart).
fn open_archive_file(
    path: &Path,
    dir: Option<PathBuf>,
    cache_bytes: u64,
    cache: &OnceLock<Option<Arc<ExtractionCache>>>,
    secret: Arc<Mutex<Option<String>>>,
) -> EngineResult<Arc<ArchiveFs>> {
    let split = disk_atlas_lib::archive::split::is_split_first(path);
    let source: Arc<dyn BlockSource> = if split {
        disk_atlas_lib::archive::split::open_set(path)?
    } else {
        Arc::new(FileSource::open(path)?)
    };
    let mut opts = ArchiveOptions::default();
    opts.cache = shared_cache(cache, dir, cache_bytes);
    opts.password = Some(Arc::new(move || {
        secret.lock().ok().and_then(|slot| slot.clone())
    }));
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let name = if split {
        disk_atlas_lib::archive::split::set_name(&name).to_owned()
    } else {
        name
    };
    ArchiveFs::open(source, &name, opts)
}

/// Queues the extract of the open archive file `path` (its filesystem is `fs`).
fn start_extract(path: &Path, fs: Arc<dyn FileSystem>, request: &ExtractRequest, cx: &mut App) {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let spec = Spec {
        work: Work::Extract {
            fs,
            mode: request.mode,
            stem: archive_stem(&name),
        },
        dest: request.dest.clone(),
        total_bytes: None,
        resource_forks: false,
        origin: request.origin,
        place: Some(Place {
            device: device_key(path),
            label: name,
        }),
    };
    request
        .transfers
        .update(cx, |transfers, cx| transfers.enqueue_spec(spec, cx));
}

impl EventEmitter<SourcesEvent> for Sources {}

/// The `FileSystem` of a source that cannot be browsed yet. It exists so that every source has an
/// `fs` and `Location` keeps one shape. Nothing lists it: `Listing` reads the source's
/// availability first.
struct Unavailable {
    label: String,
}

impl Unavailable {
    fn arc(label: &str) -> Arc<dyn FileSystem> {
        Arc::new(Self {
            label: label.to_owned(),
        })
    }
}

fn cannot_read_yet() -> Error {
    Error::unsupported("this volume cannot be read yet")
}

impl FileSystem for Unavailable {
    fn info(&self) -> VolumeInfo {
        VolumeInfo::new(self.label.clone())
    }

    fn root(&self) -> NodeId {
        NodeId(0)
    }

    fn metadata(&self, _node: NodeId) -> EngineResult<Metadata> {
        Err(cannot_read_yet())
    }

    fn lookup(&self, _dir: NodeId, _name: &str) -> EngineResult<Option<NodeId>> {
        Err(cannot_read_yet())
    }

    fn read_dir(&self, _dir: NodeId) -> EngineResult<Box<dyn DirStream>> {
        Err(cannot_read_yet())
    }
}

/// A volume found on a disk, before it has an id.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VolumePlan {
    label: String,
    start: u64,
    len: u64,
    format: &'static str,
    content: Content,
    system: Option<SystemKind>,
    /// Set when the bytes are a member of a multi-device set: they are never mounted.
    member: Option<Member>,
}

/// A volume ready to be added: its plan, and its filesystem when one mounted.
struct PreparedVolume {
    plan: VolumePlan,
    /// `None` unless `availability` is [`Availability::Browsable`].
    fs: Option<Arc<dyn FileSystem>>,
    availability: Availability,
    /// The Trash and Desktop folders that hold something (R17.4), found at mount time.
    trash: Vec<TrashFolder>,
    /// What the volume is for, when it is one of a container's.
    role: Option<VolumeRole>,
    /// Set when `availability` is [`Availability::Locked`]: what unlocks the volume.
    locked: Option<Arc<dyn LockedVolume>>,
    /// Set when the host's own reader serves the volume ([`read_through`]).
    through: Option<Through>,
    /// What the volume needs from a second device ([`second_device`]).
    need: Option<second_device::Need>,
    /// For an ext journal device: the UUID its volume names it by.
    journal_of: Option<[u8; 16]>,
}

/// What reads a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// The host's own driver, through the volume it mounted (Y5 S5).
    Windows,
    /// Disk Atlas's own engine.
    DiskAtlas,
}

impl Reader {
    /// The Properties row's value ("Windows"); the label is "Read by".
    pub fn who(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::DiskAtlas => "Disk Atlas",
        }
    }
}

/// The Windows volume a source is read through: the same bytes the host source of its drive
/// letter shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Through {
    /// The volume's GUID path.
    pub guid_path: PathBuf,
    /// The drive letters and folders the volume is mounted at.
    pub mounts: Vec<PathBuf>,
}

/// The rows found under a volume: [`find_trash`] without the Windows Recycle Bin, whose per-user
/// folders are system internals (the Recycle Bin has its own pin, `x6` Z12). The ids belong to
/// `fs`, so the rows must come from the filesystem the source goes on to read.
fn sidebar_trash(fs: &dyn FileSystem) -> Vec<TrashFolder> {
    let mut rows = find_trash(fs);
    rows.retain(|row| row.kind != TrashKind::Windows);
    rows
}

/// The words for a volume that failed to mount.
fn mount_failure(error: &Error) -> Availability {
    Availability::Failed(format!("This volume could not be read ({error}).").into())
}

/// Mounts the volume `plan` describes when a reader exists for its format. A mounted volume
/// takes the volume's own name when it has one. A container gives one volume per volume in it,
/// all on the partition's bytes, in sidebar order. Blocking.
fn mount_volume(source: &Arc<dyn BlockSource>, mut plan: VolumePlan) -> Vec<PreparedVolume> {
    if let Some(member) = &plan.member {
        return vec![PreparedVolume {
            availability: Availability::Failed(sets::member_text(member).into()),
            plan,
            fs: None,
            trash: Vec::new(),
            role: None,
            locked: None,
            through: None,
            need: None,
            journal_of: None,
        }];
    }
    let volume = if plan.start == 0 && plan.len == source.len() {
        Ok(Arc::clone(source))
    } else {
        Slice::new(Arc::clone(source), plan.start, plan.len)
            .map(|slice| Arc::new(slice) as Arc<dyn BlockSource>)
    };
    let mut need = None;
    let mut journal_of = None;
    let mounted = volume.and_then(|volume| match plan.content {
        // The concrete reader says how large a realtime device the volume needs.
        Content::Xfs => {
            let fs = disk_atlas_lib::fs::xfs::mount(volume)?;
            need = fs
                .realtime_bytes()
                .map(|bytes| second_device::Need::Realtime { bytes });
            Ok(Some(Mount::Volume(Arc::new(fs))))
        }
        // An ext volume may keep its journal on another device, and that device reads as ext
        // with no files: both say so in their superblocks.
        Content::Ext => match mount_content(Arc::clone(&volume), plan.content) {
            Ok(mounted) => {
                if let Ok(Some(uuid)) = disk_atlas_lib::fs::ext::external_journal(&*volume) {
                    need = Some(second_device::Need::Journal { uuid });
                }
                Ok(mounted)
            }
            Err(error) => {
                journal_of = disk_atlas_lib::fs::ext::journal_device(&*volume)
                    .ok()
                    .flatten();
                Err(error)
            }
        },
        content => mount_content(volume, content),
    });
    let one = match mounted {
        Ok(Some(Mount::Volume(fs))) => {
            // The variant the volume reports (FAT16, AFFS) is what Enable writing matches.
            let info = fs.info();
            plan.format = plan.content.mounted_format_name(info.format);
            let name = info.name;
            // A system partition keeps the map's name: an unlabelled one would take the
            // reader's stand-in ("FAT volume").
            if plan.system.is_none() && !name.trim().is_empty() {
                plan.label = name;
            }
            let trash = sidebar_trash(fs.as_ref());
            PreparedVolume {
                plan,
                fs: Some(fs),
                availability: Availability::Browsable,
                trash,
                role: None,
                locked: None,
                through: None,
                need,
                journal_of: None,
            }
        }
        Ok(Some(Mount::Container(volumes))) => return container_volumes(&plan, volumes),
        // `Mount` is non-exhaustive, hence the wildcard.
        Ok(None | Some(_)) => PreparedVolume {
            availability: Availability::Unsupported {
                format: SharedString::from(plan.format),
            },
            plan,
            fs: None,
            trash: Vec::new(),
            role: None,
            locked: None,
            through: None,
            need: None,
            journal_of: None,
        },
        Err(error) => PreparedVolume {
            availability: if journal_of.is_some() {
                Availability::Failed(second_device::JOURNAL_DEVICE_TEXT.into())
            } else {
                mount_failure(&error)
            },
            plan,
            fs: None,
            trash: Vec::new(),
            role: None,
            locked: None,
            through: None,
            need: None,
            journal_of,
        },
    };
    vec![one]
}

/// The volumes of a container on the partition `plan` describes, Data first (see [`role_rank`]).
/// A volume without a name takes the partition's label. An empty container is one failed entry,
/// so the partition does not vanish from the sidebar.
fn container_volumes(plan: &VolumePlan, volumes: Vec<ContainerVolume>) -> Vec<PreparedVolume> {
    if volumes.is_empty() {
        return vec![PreparedVolume {
            plan: plan.clone(),
            fs: None,
            availability: Availability::Failed("This container holds no volumes.".into()),
            trash: Vec::new(),
            role: None,
            locked: None,
            through: None,
            need: None,
            journal_of: None,
        }];
    }
    let mut prepared: Vec<PreparedVolume> = volumes
        .into_iter()
        .map(|volume| {
            let mut plan = plan.clone();
            let name = volume.name.trim();
            if !name.is_empty() {
                plan.label = name.to_owned();
            }
            let mut locked = None;
            let (fs, availability) = match volume.state {
                VolumeState::Ready(fs) => (Some(fs), Availability::Browsable),
                // A password opens it: the sidebar row says "Unlock…" (`Sources::ask_unlock`).
                VolumeState::Locked(unlocker) => {
                    locked = Some(unlocker);
                    (None, Availability::Locked)
                }
                VolumeState::Failed(error) => (None, mount_failure(&error)),
                // `VolumeState` is non-exhaustive.
                _ => (
                    None,
                    Availability::Failed("This volume cannot be read yet.".into()),
                ),
            };
            let trash = fs
                .as_ref()
                .map(|fs| sidebar_trash(fs.as_ref()))
                .unwrap_or_default();
            PreparedVolume {
                plan,
                fs,
                availability,
                trash,
                role: volume.role,
                locked,
                through: None,
                need: None,
                journal_of: None,
            }
        })
        .collect();
    // Stable: volumes of one rank keep the container's order.
    prepared.sort_by_key(|volume| role_rank(volume.role));
    prepared
}

/// What a disk's bytes say it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Layout {
    scheme: Option<Scheme>,
    volumes: Vec<VolumePlan>,
    /// Set when the partition map could not be read: the disk then has no volumes.
    failure: Option<Availability>,
}

/// The member a probe found. A read that fails is logged and counts as not a member: a bad
/// sector at the end of a disk must not hide the volumes on it.
fn member_of(probed: disk_atlas_lib::error::Result<Option<Member>>) -> Option<Member> {
    probed.unwrap_or_else(|error| {
        tracing::warn!(%error, "could not look for a multi-device set member");
        None
    })
}

/// What `bytes` hold, or [`Content::Unknown`] when the probe cannot read them.
fn content_of(bytes: &dyn BlockSource) -> Content {
    probe_content(bytes).unwrap_or(Content::Unknown)
}

/// Works out the volumes of an opened disk: reads its partition map and probes each partition,
/// or probes the whole disk when there is no map. `source` should already be cached, so the
/// partitions share one set of chunks. Does blocking I/O.
fn lay_out(source: &Arc<dyn BlockSource>, disk_label: &str, layers: bool) -> Layout {
    let map = partition::read(source.as_ref());
    // Looked for before the map and the filesystem: a mirror leg can start with the filesystem
    // itself, and it must not be mounted or written as one.
    if layers
        && let Some(member) = member_of(layer::probe_whole(
            source,
            map.as_ref().ok().and_then(Option::as_ref),
        ))
    {
        return Layout {
            scheme: None,
            volumes: vec![VolumePlan {
                label: disk_label.to_owned(),
                start: 0,
                len: source.len(),
                format: member.kind().member_format(),
                content: Content::Unknown,
                system: None,
                member: Some(member),
            }],
            failure: None,
        };
    }
    match map {
        Ok(Some(map)) => {
            let volumes = map
                .partitions
                .iter()
                .filter(|partition| partition.hint != TypeHint::NotData)
                .map(|partition| {
                    let system = SystemKind::of(partition);
                    let label = partition
                        .name
                        .as_deref()
                        .map(str::trim)
                        // A system partition can carry the data partitions' default name
                        // (an EFI partition does on this author's disk): it says nothing.
                        .filter(|name| {
                            !name.is_empty()
                                && !(system.is_some() && *name == "Basic data partition")
                        })
                        .map_or_else(
                            || {
                                system.map_or_else(
                                    || format!("Partition {}", partition.number),
                                    |kind| kind.name().to_owned(),
                                )
                            },
                            str::to_owned,
                        );
                    let slice = partition
                        .slice(Arc::clone(source))
                        .map(|slice| Arc::new(slice) as Arc<dyn BlockSource>);
                    let member = slice
                        .as_ref()
                        .ok()
                        .filter(|_| layers)
                        .and_then(|slice| member_of(layer::probe(slice)));
                    let content = match (&member, &slice) {
                        (None, Ok(slice)) => content_of(slice.as_ref()),
                        _ => Content::Unknown,
                    };
                    VolumePlan {
                        label,
                        start: partition.start,
                        len: partition.len,
                        format: member
                            .as_ref()
                            .map_or_else(|| content.format_name(), |m| m.kind().member_format()),
                        content,
                        system,
                        member,
                    }
                })
                .collect();
            Layout {
                scheme: Some(map.scheme),
                volumes,
                failure: None,
            }
        }
        Ok(None) => {
            let content = content_of(source.as_ref());
            Layout {
                scheme: None,
                volumes: vec![VolumePlan {
                    label: disk_label.to_owned(),
                    start: 0,
                    len: source.len(),
                    format: content.format_name(),
                    content,
                    system: None,
                    member: None,
                }],
                failure: None,
            }
        }
        Err(error) => Layout {
            scheme: None,
            volumes: Vec::new(),
            failure: Some(Availability::Failed(
                format!("This disk's partition map could not be read ({error}).").into(),
            )),
        },
    }
}

/// True for a Windows network path (`\\server\share`, `\\?\UNC\server\share`), which is not a
/// local drive however it is spelled.
fn is_unc(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let text = text.as_ref();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return rest
            .get(..4)
            .is_some_and(|head| head.eq_ignore_ascii_case(r"UNC\"));
    }
    // `\\.\` is a device namespace, not a share.
    text.starts_with(r"\\") && !text.starts_with(r"\\.\")
}

/// A host root's path as text, without a trailing separator, for matching drive letters.
/// True when `root` is on none of the `remote` drive roots (by path component).
fn on_local_drive(root: &Path, remote: &[PathBuf]) -> bool {
    !remote.iter().any(|remote| root.starts_with(remote))
}

/// The component names from `base` down to `path`, when `base` is a proper path prefix of
/// `path` (components compared case-insensitively on Windows).
fn names_below(base: &Path, path: &Path) -> Option<Vec<String>> {
    use std::path::Component;
    let same = |a: &std::ffi::OsStr, b: &std::ffi::OsStr| {
        if cfg!(windows) {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        } else {
            a == b
        }
    };
    let mut have = path.components();
    for want in base.components() {
        let got = have.next()?;
        let equal = match (want, got) {
            (Component::Prefix(a), Component::Prefix(b)) => same(a.as_os_str(), b.as_os_str()),
            (Component::Normal(a), Component::Normal(b)) => same(a, b),
            (a, b) => a == b,
        };
        if !equal {
            return None;
        }
    }
    let names: Vec<String> = have
        .map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!names.is_empty()).then_some(names)
}

/// True when the host root `root` is the volume `through` describes: a drive letter it is
/// mounted at, or its GUID path.
fn same_volume_root(root: &Path, through: &Through) -> bool {
    let root = trim_root(root);
    std::iter::once(&through.guid_path)
        .chain(&through.mounts)
        .any(|have| trim_root(have).eq_ignore_ascii_case(&root))
}

fn trim_root(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_owned()
}

/// The sidebar text for a disk. The label alone when no other disk of its group shares it;
/// otherwise the label with the drive letters of its host volumes, or its device number, so two
/// disks of one model stay told apart.
fn disambiguated_label(label: &str, shared: bool, roots: &[String], device: &Path) -> String {
    if !shared {
        return label.to_owned();
    }
    if !roots.is_empty() {
        return format!("{label} \u{00b7} {}", roots.join(", "));
    }
    let name = device
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| device.to_string_lossy().into_owned());
    // `PhysicalDrive1`, `disk2`, `sda`: the number, or the letters after `sd`.
    let digits_at = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let number = &name[digits_at..];
    let tail = if !number.is_empty() {
        number
    } else {
        name.strip_prefix("sd").unwrap_or(&name)
    };
    format!("{label} \u{00b7} Disk {tail}")
}

/// What the background executor learned about a disk or image.
struct Found {
    group: SourceGroup,
    label: String,
    path: PathBuf,
    size: u64,
    removable: bool,
    bus: Bus,
    optical: bool,
    burner: bool,
    media_present: bool,
    /// An image whose blocks stay where they are (raw, fixed VHD), so two writers on separate
    /// partitions of it do not disturb each other.
    in_place: bool,
}

impl Found {
    /// What an image or any non-device entry knows: no bus, not optical, media present.
    fn plain(group: SourceGroup, label: String, path: PathBuf, size: u64) -> Self {
        Self {
            group,
            label,
            path,
            size,
            removable: false,
            bus: Bus::Other,
            optical: false,
            burner: false,
            media_present: true,
            in_place: false,
        }
    }
}

/// A disk or image ready to be added on the UI thread.
struct PreparedDisk {
    found: Found,
    scheme: Option<Scheme>,
    volumes: Vec<PreparedVolume>,
    /// Why the whole disk is unavailable, when it is.
    whole: Option<Availability>,
    /// The volumes that are members of multi-device sets.
    members: Vec<sets::MemberAt>,
}

/// Turns the outcome of opening a disk or image into what the sidebar lists. A disk that could
/// not be opened becomes one unavailable entry; one that opened is laid out and its volumes
/// mounted.
fn prepare(found: Found, opened: Result<Arc<dyn BlockSource>, Availability>) -> PreparedDisk {
    match opened {
        Err(availability) => PreparedDisk {
            found,
            scheme: None,
            volumes: Vec::new(),
            whole: Some(availability),
            members: Vec::new(),
        },
        Ok(source) => {
            // A disc is not searched for members: it would cost a seek to its far end.
            let layout = lay_out(&source, &found.label, !found.optical);
            let members = members_of(&source, &layout.volumes);
            // Empty off Windows and when Windows lists nothing.
            let host = disk_atlas_lib::io::device::volumes().unwrap_or_default();
            let volumes = layout
                .volumes
                .into_iter()
                .flat_map(|plan| mount_volume(&source, plan))
                .map(|volume| through_windows(volume, &found.path, &host, engine_for_unfinished()))
                .collect();
            PreparedDisk {
                found,
                scheme: layout.scheme,
                volumes,
                whole: layout.failure,
                members,
            }
        }
    }
}

/// The volumes of `source` that are members of multi-device sets, each with its own bytes.
fn members_of(source: &Arc<dyn BlockSource>, plans: &[VolumePlan]) -> Vec<sets::MemberAt> {
    plans
        .iter()
        .filter_map(|plan| {
            let member = plan.member.clone()?;
            let bytes: Arc<dyn BlockSource> = if plan.start == 0 && plan.len == source.len() {
                Arc::clone(source)
            } else {
                Arc::new(Slice::new(Arc::clone(source), plan.start, plan.len).ok()?)
            };
            Some((member, bytes, plan.start))
        })
        .collect()
}

/// True while the Experimental features setting is on: Disk Atlas's own engine then reads a
/// volume of a format that is not finished even where the host mounted it (Y5 S5). Read when a
/// disk is scanned, so it applies to disks opened afterwards.
static ENGINE_FOR_UNFINISHED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Records the Experimental features setting for the scans that follow.
pub fn set_engine_for_unfinished(on: bool) {
    ENGINE_FOR_UNFINISHED.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn engine_for_unfinished() -> bool {
    ENGINE_FOR_UNFINISHED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The host's name for a filesystem as the sidebar shows it, for a format the probe has no name for.
fn host_format_name(fs_name: &str) -> Option<&'static str> {
    Some(match fs_name.to_ascii_lowercase().as_str() {
        "refs" => "ReFS",
        "fat" => "FAT",
        "fat32" => "FAT32",
        "exfat" => "exFAT",
        "ntfs" => "NTFS",
        "udf" => "UDF",
        _ => return None,
    })
}

/// An NTFS partition of a disk Windows has mounted is read through that volume (`x4` W1: the
/// host's NTFS keeps reading and writing through Windows; the in-house reader serves images,
/// unlocked containers, disks Windows did not mount and other hosts). A BitLocker partition no
/// reader here can open is read the same way, and a locked one says so and how to unlock it.
///
/// Y5 S5: a volume Windows mounted whose format is not finished (the capability matrix,
/// `fs::capabilities::is_finished`; a format with no reader, such as ReFS, is the plain case) is
/// read through Windows too, unless `engine_for_unfinished` (the Experimental features setting)
/// keeps the engine. A finished format stays on the engine. Anything else is returned unchanged.
fn through_windows(
    mut volume: PreparedVolume,
    disk: &Path,
    host: &[disk_atlas_lib::io::device::VolumeEntry],
    engine_for_unfinished: bool,
) -> PreparedVolume {
    use disk_atlas_lib::fs::capabilities::content_is_finished;
    use disk_atlas_lib::io::device::{BitLockerState, volume_for_extent};
    let ntfs_family = matches!(volume.plan.format, "NTFS" | "BitLocker")
        && !(volume.fs.is_some() && volume.plan.format != "NTFS");
    let unfinished = !ntfs_family
        && !engine_for_unfinished
        && volume.locked.is_none()
        && !matches!(volume.plan.content, Content::Empty)
        && !content_is_finished(volume.plan.content);
    if !ntfs_family && !unfinished {
        return volume;
    }
    let Some(entry) = volume_for_extent(host, disk, volume.plan.start, volume.plan.len) else {
        return volume;
    };
    if unfinished {
        // Only a volume Windows itself reads: it names the filesystem.
        if entry.fs_name.is_empty() || entry.bitlocker == BitLockerState::Locked {
            return volume;
        }
        let name = host_format_name(&entry.fs_name);
        let swapped = read_through(volume, &entry.guid_path, &entry.mounts, &entry.label);
        return swapped_format(swapped, name);
    }
    if entry.bitlocker == BitLockerState::Locked {
        // Disk Atlas can unlock it itself (password or recovery password): keep that row.
        if volume.locked.is_some() {
            return volume;
        }
        volume.availability = Availability::Failed(
            "Locked by BitLocker. Unlock it in Windows, then reopen this disk.".into(),
        );
        return volume;
    }
    read_through(volume, &entry.guid_path, &entry.mounts, &entry.label)
}

/// A volume that went through Windows takes the host's name for its format when the probe had
/// none (it said "Unknown").
fn swapped_format(mut volume: PreparedVolume, name: Option<&'static str>) -> PreparedVolume {
    if volume.through.is_some()
        && matches!(volume.plan.content, Content::Unknown)
        && let Some(name) = name
    {
        volume.plan.format = name;
    }
    volume
}

/// `volume` read through the Windows volume at `guid_path`, mounted at `mounts` and labelled
/// `label`. Unchanged when Windows cannot open it.
fn read_through(
    mut volume: PreparedVolume,
    guid_path: &Path,
    mounts: &[PathBuf],
    label: &str,
) -> PreparedVolume {
    let unnamed = label.trim().is_empty();
    // An unlabelled volume is called by its drive letter ("C:"), as "This computer" calls it; a
    // system partition keeps its own name.
    let letter = mounts
        .iter()
        .find(|mount| mount.parent().is_none() && volume.plan.system.is_none())
        .map(|mount| trim_root(mount))
        .filter(|letter| !letter.is_empty());
    let name = if unnamed {
        letter.unwrap_or_else(|| volume.plan.label.clone())
    } else {
        label.to_owned()
    };
    if let Ok(fs) = NativeFs::new(guid_path, name.clone()) {
        // The reader's row ids mean nothing to Windows' filesystem: look again.
        volume.trash = sidebar_trash(&fs);
        volume.plan.label = name;
        volume.fs = Some(Arc::new(fs));
        volume.through = Some(Through {
            guid_path: guid_path.to_path_buf(),
            mounts: mounts.to_vec(),
        });
        volume.availability = Availability::Browsable;
        // Windows has it unlocked already: no password to ask.
        volume.locked = None;
    }
    volume
}

/// Puts `source` behind the shared cache.
fn cached(
    source: Arc<dyn BlockSource>,
    cache: &Arc<ChunkCache>,
    what: &str,
) -> Result<Arc<dyn BlockSource>, Availability> {
    CachedSource::new(source, Arc::clone(cache))
        .map(|source| Arc::new(source) as Arc<dyn BlockSource>)
        .map_err(|error| {
            Availability::Failed(format!("This {what} could not be read ({error}).").into())
        })
}

/// The entry of a helper's device list that is the disk at `path`.
fn find_device<'a>(devices: &'a [Device], path: &Path) -> Option<&'a Device> {
    let path = path.to_str()?;
    devices.iter().find(|device| device.path == path)
}

/// Opens the disk at `path` through the helper session. Blocking.
fn open_through_helper(
    session: &Arc<HelperSession>,
    path: &Path,
) -> EngineResult<Arc<dyn BlockSource>> {
    let devices = session.list_devices()?;
    let device = find_device(&devices, path)
        .ok_or(Error::Unsupported("a disk the helper does not list".into()))?;
    Ok(Arc::new(session.open_device(&device.path)?))
}

/// Opens one physical disk and works out what it holds. A disk that needs permission is read
/// through `helper` when there is a live session. Blocking.
fn scan_device(
    info: &DeviceInfo,
    cache: &Arc<ChunkCache>,
    helper: Option<Arc<HelperSession>>,
) -> PreparedDisk {
    let label = info
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map_or_else(|| info.path.display().to_string(), str::to_owned);
    let found = Found {
        group: SourceGroup::Disks,
        label,
        path: info.path.clone(),
        size: info.size,
        removable: info.removable,
        bus: info.bus,
        optical: info.optical,
        burner: info.burner,
        media_present: info.media_present,
        in_place: false,
    };
    if info.optical && !info.media_present {
        // An empty drive is not an error: one row, nothing to open.
        return PreparedDisk {
            found,
            scheme: None,
            volumes: Vec::new(),
            whole: Some(Availability::NoDisc),
            members: Vec::new(),
        };
    }
    // An emulated burner (cargo feature `emulated-burner`) answers its own path.
    let opened = match disk_atlas_lib::fs::disc::open_device_source(&info.path) {
        Ok(device) => cached(device, cache, "disk"),
        Err(Error::AccessDenied { .. }) => match helper {
            Some(session) => match open_through_helper(&session, &info.path) {
                Ok(remote) => cached(remote, cache, "disk"),
                Err(error) => {
                    tracing::warn!(%error, path = %info.path.display(), "the helper could not open a disk");
                    Err(Availability::NeedsElevation)
                }
            },
            None => Err(Availability::NeedsElevation),
        },
        Err(error) => Err(Availability::Failed(
            format!("This disk could not be opened ({error}).").into(),
        )),
    };
    prepare(found, opened)
}

/// The user-facing reason an image could not be opened.
///
/// An `Unsupported` error names what is missing itself: a whole format ("DiskCopy 4.2 files") or
/// one feature of a format that has a reader ("segmented disk images", "UDIF version 3").
fn image_failure(error: &Error) -> Availability {
    let text = match error {
        Error::Unsupported(what) => format!("Disk Atlas cannot read {what} yet."),
        Error::AccessDenied { .. } => "Disk Atlas is not allowed to open this image.".to_owned(),
        other => format!("This image could not be opened ({other})."),
    };
    Availability::Failed(text.into())
}

/// Opens one disk image and works out what it holds. Blocking.
fn scan_image(path: PathBuf, cache: &Arc<ChunkCache>) -> PreparedDisk {
    let label = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut in_place = false;
    let opened = match image::open(&path) {
        Ok(opened) => {
            in_place = matches!(opened.format, ImageFormat::Raw | ImageFormat::Vhd);
            cached(opened.source, cache, "image")
        }
        Err(error) => Err(image_failure(&error)),
    };
    let size = opened.as_ref().map_or(0, |source| source.len());
    let mut found = Found::plain(SourceGroup::DiskImages, label, path, size);
    found.in_place = in_place;
    prepare(found, opened)
}

/// A host root probed on the background executor, not yet given an id.
struct Probed {
    path: PathBuf,
    label: String,
    fs: Arc<dyn FileSystem>,
    /// A network or optical drive: not indexed at launch.
    remote: bool,
}

/// Opens a host root the engine listed, keeping whether it is a local volume.
fn probe_root(root: &native::HostRoot) -> Option<Probed> {
    // A network share or an optical drive: a scan of it gives up when a folder does not answer,
    // instead of holding its workers for ever (Y5 S2b).
    let remote = root.kind == native::HostRootKind::Remote;
    let mut probed = probe_with(root.path.clone(), root.label.clone(), remote)?;
    probed.remote = remote;
    Some(probed)
}

/// Opens one host root, or logs why it was skipped.
fn probe(path: PathBuf, label: String) -> Option<Probed> {
    probe_with(path, label, false)
}

/// [`probe`], with a scan that gives up on a folder that never answers when `stall` is set.
fn probe_with(path: PathBuf, label: String, stall: bool) -> Option<Probed> {
    match NativeFs::new(path.clone(), label.clone()) {
        Ok(fs) => Some(Probed {
            path,
            label,
            fs: if stall {
                Arc::new(fs.with_scan_stall(native::REMOTE_SCAN_STALL))
            } else {
                Arc::new(fs)
            },
            remote: false,
        }),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "skipping a host root that cannot be opened");
            None
        }
    }
}

/// How often the physical disks and drive letters are listed again to see a plug or an unplug.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How often the portable devices (and iPhones) are listed again.
const WPD_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// How often the portable poll looks whether the first scan is done, before its first run.
const WPD_FIRST_CHECK: Duration = Duration::from_millis(500);

/// What one poll of the portable devices found.
#[cfg(windows)]
struct WpdPolled {
    /// Every device now, to compare with next time.
    now: Vec<crate::platform::wpd::WpdDevice>,
    /// Ids of the devices that are gone.
    removed: Vec<String>,
    /// New devices and devices whose storages changed (`true`), with their storages opened.
    opened: Vec<(crate::platform::wpd::WpdDevice, Vec<PortableOpened>, bool)>,
}

/// Lists the portable devices, compares them with `known` and opens the storages of the new
/// ones. `None` when the listing failed. Blocking: opening a phone can take seconds.
#[cfg(windows)]
fn wpd_poll(
    known: &[crate::platform::wpd::WpdDevice],
    cell: &OnceLock<Option<Arc<ExtractionCache>>>,
    dir: Option<PathBuf>,
    cache_bytes: u64,
) -> Option<WpdPolled> {
    use crate::platform::wpd::{self, WpdDevice};
    let now = match wpd::list_devices(known) {
        Ok(now) => now,
        Err(error) => {
            tracing::debug!(%error, "could not list the portable devices");
            return None;
        }
    };
    let key = |device: &WpdDevice| {
        (
            device.id.clone(),
            device
                .storages
                .iter()
                .map(|storage| storage.object_id.clone())
                .collect::<Vec<_>>(),
        )
    };
    let before: Vec<_> = known.iter().map(key).collect();
    let after: Vec<_> = now.iter().map(key).collect();
    let diff = diff_portable(&before, &after);
    let mut opened = Vec::new();
    if !diff.added.is_empty() || !diff.changed.is_empty() {
        let cache = shared_cache(cell, dir, cache_bytes);
        for device in &now {
            let replaces = diff.changed.contains(&device.id);
            if !replaces && !diff.added.contains(&device.id) {
                continue;
            }
            let storages = device
                .storages
                .iter()
                .map(|storage| {
                    let opened = match &cache {
                        Some(cache) => wpd::open_storage(
                            &device.id,
                            &storage.object_id,
                            storage.name.clone(),
                            Arc::clone(cache),
                        )
                        .map_err(|error| error.to_string()),
                        None => Err(String::from("no cache folder")),
                    };
                    PortableOpened {
                        object_id: storage.object_id.clone(),
                        name: storage.name.clone(),
                        capacity: storage.capacity,
                        fs: match &opened {
                            Ok(fs) => Ok(Arc::clone(fs) as Arc<dyn FileSystem>),
                            Err(text) => Err(text.clone()),
                        },
                        writer: opened.ok().map(PortableWriter::new),
                    }
                })
                .collect();
            opened.push((device.clone(), storages, replaces));
        }
    }
    Some(WpdPolled {
        now,
        removed: diff.removed,
        opened,
    })
}

/// What the poll compares of a physical disk between two listings.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceKey {
    path: PathBuf,
    size: u64,
    media_present: bool,
}

impl DeviceKey {
    fn of(info: &DeviceInfo) -> Self {
        Self {
            path: info.path.clone(),
            size: info.size,
            media_present: info.media_present,
        }
    }
}

/// What differs between the disks listed and the disks now present.
#[derive(Debug, Default, PartialEq, Eq)]
struct DeviceDiff {
    /// Present now, not listed.
    added: Vec<PathBuf>,
    /// In both, with another size or another media state.
    changed: Vec<PathBuf>,
    /// Listed, not present now.
    removed: Vec<PathBuf>,
}

/// Compares the disks the app lists (`known`) with the disks the system reports (`now`). A disk
/// is the same when its path, size and media state are.
fn diff_devices(known: &[DeviceKey], now: &[DeviceKey]) -> DeviceDiff {
    let mut diff = DeviceDiff::default();
    for key in now {
        match known.iter().find(|have| have.path == key.path) {
            None => diff.added.push(key.path.clone()),
            Some(have) if have != key => diff.changed.push(key.path.clone()),
            Some(_) => {}
        }
    }
    for have in known {
        if !now.iter().any(|key| key.path == have.path) {
            diff.removed.push(have.path.clone());
        }
    }
    diff
}

/// The set of sources the app can browse.
pub struct Sources {
    /// A window test that starts a search sets this: the index of a real drive takes minutes.
    #[cfg(test)]
    pub(crate) no_scans: bool,
    items: Vec<Source>,
    disks: Vec<Disk>,
    /// Host paths already added, so the two startup tasks never add a root twice.
    paths: Vec<PathBuf>,
    /// The paths of `paths` that are drive roots (not Home or a pinned folder): the ones the
    /// poll removes when the drive goes.
    drive_roots: Vec<PathBuf>,
    /// The paths of `drive_roots` that are network or optical drives: never indexed at launch.
    remote_roots: Vec<PathBuf>,
    /// The members of multi-device sets found on each listed disk.
    members: HashMap<DiskId, Vec<sets::MemberAt>>,
    /// The members among them that were unlocked: disk path and start, to the length of the
    /// encrypted container there. Writing a set built on one asks for the password again.
    sealed: HashMap<(PathBuf, u64), u64>,
    /// The newest version of each set that was asked for; a build of another one is dropped.
    set_requests: HashMap<disk_atlas_lib::layer::SetKey, String>,
    /// Folders the tests treat as whole drives.
    #[cfg(test)]
    test_drives: Vec<PathBuf>,
    /// Drive roots the system lists but that could not be opened; not probed again until the
    /// drive has gone and come back.
    failed_roots: Vec<PathBuf>,
    /// True until the first scan of the physical disks is done.
    scanning: bool,
    /// True while a poll is running.
    polling: bool,
    /// True while a poll of the portable devices is running.
    #[cfg(windows)]
    wpd_polling: bool,
    /// The portable devices the last poll saw, with their storages.
    #[cfg(windows)]
    wpd_known: Vec<crate::platform::wpd::WpdDevice>,
    /// The source of each host root, by its path.
    host_roots: Vec<(SourceId, PathBuf)>,
    /// True while a poll of the iPhones and iPads is running.
    ios_polling: bool,
    /// The iPhones and iPads the last poll saw.
    ios_known: Vec<IosDevice>,
    /// What lockdown told about the ready devices, kept between polls.
    ios_names: IosNames,
    /// True while usbmuxd is not reachable.
    ios_service_missing: bool,
    /// Which physical disk each host drive letter lives on. Empty until the lookup is done.
    host_volumes: Vec<HostVolume>,
    /// The Trash and Desktop rows of each volume that has any.
    trash: Vec<(SourceId, Vec<TrashFolder>)>,
    next_id: u32,
    next_disk: u32,
    /// The one chunk cache every device and image reads through.
    cache: Arc<ChunkCache>,
    /// The snapshots of each volume that has any, newest first. Asked once, after mounting.
    snapshots: HashMap<SourceId, Arc<[SnapshotInfo]>>,
    /// The source of each snapshot opened so far, by (volume, snapshot id): kept for the session.
    snapshot_sources: HashMap<(SourceId, u64), SourceId>,
    /// Counts snapshot openings; only the latest selects its source when it is ready.
    snapshot_request: u64,
    /// The helper session the disks below were last rescanned for.
    helper_session: Option<Weak<HelperSession>>,
    /// The disks already tried through `helper_session`, so a failure is not retried on every
    /// change of the permission.
    helper_tried: Vec<PathBuf>,
    /// Counts rescans; only the latest applies its result.
    helper_scan: u64,
    /// Disks the user ejected a moment ago (see [`is_quiet`]).
    ejected: Vec<Ejected>,
    /// The archives open as sources, each with a counter that grows with every use. At most
    /// [`crate::state::archives::MAX_OPEN_ARCHIVES`]: opening one more closes the least recently
    /// used that no window shows (see `open_archive`).
    archives: Vec<(SourceId, u64)>,
    archive_clock: u64,
    /// Counts archive openings; only the latest applies its result.
    archive_request: u64,
    /// The one extraction cache of the app, made when the first archive opens.
    archive_cache: Arc<OnceLock<Option<Arc<ExtractionCache>>>>,
    /// The archives waiting for a password, the one the strip asks about first. An open for the
    /// window replaces the one before it; extracts queue behind each other.
    password_asks: VecDeque<PasswordAsk>,
    /// What unlocks each encrypted volume that is listed locked.
    locked: Vec<(SourceId, Arc<dyn LockedVolume>)>,
    /// The volumes that need a second device, and the one picked for each ([`second_device`]).
    seconds: Vec<second_device::SecondDevice>,
    /// The ext journal devices listed, each with the UUID its volume names it by.
    journal_devices: Vec<(SourceId, [u8; 16])>,
    /// Unlocked volumes with no files of their own, with their decrypted bytes: they hold the
    /// key, and go when the volume locks or leaves.
    raw: Vec<(SourceId, Arc<dyn BlockSource>)>,
    /// What unlocked each volume this app unlocked, kept (it holds no secret) so that "Lock" and
    /// a volume that cannot keep reading after writing is turned off can ask for the password again.
    unlocked_keep: Vec<(SourceId, Arc<dyn LockedVolume>)>,
    /// Volumes locked again after this app wrote the disk: their unlocker reads through a cache
    /// that predates the writes, so the next unlock mounts the container afresh (Y4 C6).
    stale_unlockers: std::collections::HashSet<SourceId>,
    /// The sources read through a Windows volume, which are one volume with the host source of
    /// the same drive (Y1 V1).
    through: Vec<(SourceId, Through)>,
    /// BitLocker volumes this app unlocked that hold a format writing exists for (NTFS, FAT, exFAT),
    /// with the format name inside: the ones writing can be on for.
    unlocked_encrypted: std::collections::HashMap<SourceId, (writing::Encryption, &'static str)>,
    /// The encrypted volume the strip asks the password of. It comes before the archives.
    volume_ask: Option<VolumeAsk>,
    /// Counts unlock attempts; only the latest applies its result.
    unlock_request: u64,
    /// The archive being opened for a window, until it arrives, asks or fails (the footer says
    /// "Opening ...").
    opening: Option<SharedString>,
    /// The navigation of every window, to tell which archives a window shows.
    navigations: Vec<WeakEntity<Navigation>>,
    /// Where each window was when its history last changed, to tell a move from a notify.
    window_places: HashMap<Option<WindowId>, (SourceId, NodeId)>,
    /// The volumes writing is on for, with their writers (X9 C6b). The source's filesystem of such
    /// a volume is the writable mount.
    writing: writing::Writers,
    /// The APFS containers open for writing, one writer each.
    apfs_containers: writing::Containers,
    /// The volumes writing is being turned on or off for.
    write_busy: writing::Busy,
    /// Those of `write_busy` writing is being turned on for.
    write_starting: writing::Busy,
    /// The discs under write (their change lists are in `writing`, as for a SquashFS image).
    discs: disc::Discs,
    /// Closes the writers when the app quits.
    _quit: Subscription,
    _tasks: Vec<Task<()>>,
    _access: Subscription,
}

impl Sources {
    /// Starts looking for the host's roots and the physical disks in the background.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let cache = Arc::new(ChunkCache::new(DEFAULT_BUDGET));
        let archive_cache: Arc<OnceLock<Option<Arc<ExtractionCache>>>> = Arc::new(OnceLock::new());

        // Y2 item 15: Experimental switched off turns writing off on every volume.
        cx.observe_global::<crate::state::settings::Settings>(|this, cx| {
            if !writing::experimental_on(cx) && !this.writing.is_empty() {
                this.disable_all_writing(cx);
            }
        })
        .detach();

        // Probing drive letters can be slow, so the home folder gets its own, quicker task.
        let home_task = cx.spawn(async move |this, cx| {
            let home = cx
                .background_executor()
                .spawn(async {
                    std::env::home_dir()
                        .and_then(|path| probe(path, String::from("Home")))
                        .into_iter()
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| this.add_roots(home, cx)).ok();
        });
        let roots_task = cx.spawn(async move |this, cx| {
            let roots = cx
                .background_executor()
                .spawn(async {
                    native::host_roots()
                        .iter()
                        .filter_map(probe_root)
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                this.drive_roots
                    .extend(roots.iter().map(|root| root.path.clone()));
                this.remote_roots.extend(
                    roots
                        .iter()
                        .filter(|root| root.remote)
                        .map(|root| root.path.clone()),
                );
                this.add_roots(roots, cx);
            })
            .ok();
        });
        // Each disk is added as soon as it has been read, so a slow one does not hold up the rest.
        let disks_task = cx.spawn({
            let cache = Arc::clone(&cache);
            async move |this, cx| {
                let listed = cx
                    .background_executor()
                    .spawn(async { device::list() })
                    .await;
                let devices = match listed {
                    Ok(devices) => devices,
                    Err(error) => {
                        tracing::warn!(%error, "could not list the physical disks");
                        this.update(cx, |this, cx| {
                            this.scanning = false;
                            this.reassemble(cx);
                        })
                        .ok();
                        return;
                    }
                };
                for info in devices {
                    let cache = Arc::clone(&cache);
                    let Ok(helper) = this.update(cx, |_, cx| DeviceAccess::live_session(cx)) else {
                        return;
                    };
                    let Some(prepared) = cx
                        .background_executor()
                        .spawn_caught(
                            "disk scan",
                            async move { scan_device(&info, &cache, helper) },
                        )
                        .await
                    else {
                        // A disk whose scan panicked is left out; the others still load.
                        continue;
                    };
                    // A session that arrived while this disk was being read was
                    // missed by the observer (the disk was not listed yet): the
                    // rescan picks it up; without a session it returns at once.
                    let added = this.update(cx, |this, cx| {
                        this.add_disk(prepared, cx);
                        this.rescan_with_helper(cx);
                    });
                    if added.is_err() {
                        return;
                    }
                }
                // A grant that came while the disks were being read.
                this.update(cx, |this, cx| {
                    this.scanning = false;
                    this.reassemble(cx);
                    this.rescan_with_helper(cx);
                })
                .ok();
            }
        });
        // Plugs and unplugs, seen by listing again every few seconds.
        let poll_task = cx.spawn({
            let cache = Arc::clone(&cache);
            async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL_INTERVAL).await;
                    let Ok(begun) = this.update(cx, |this, _| this.poll_begin()) else {
                        return;
                    };
                    let Some(known_paths) = begun else {
                        continue;
                    };
                    let (listed, roots, fresh) = cx
                        .background_executor()
                        .spawn(async move {
                            let listed = device::list();
                            let roots = native::host_roots();
                            let fresh = roots
                                .iter()
                                .filter(|root| !known_paths.contains(&root.path))
                                .filter_map(probe_root)
                                .collect::<Vec<_>>();
                            let paths = roots.into_iter().map(|root| root.path).collect::<Vec<_>>();
                            (listed, paths, fresh)
                        })
                        .await;
                    let Ok(to_scan) =
                        this.update(cx, |this, cx| this.poll_apply(listed, roots, fresh, cx))
                    else {
                        return;
                    };
                    for (info, changed) in to_scan {
                        let cache = Arc::clone(&cache);
                        let Ok(helper) = this.update(cx, |_, cx| DeviceAccess::live_session(cx))
                        else {
                            return;
                        };
                        let Some(prepared) =
                            cx.background_executor()
                                .spawn_caught("disk scan", async move {
                                    scan_device(&info, &cache, helper)
                                })
                                .await
                        else {
                            continue;
                        };
                        let applied = this.update(cx, |this, cx| {
                            if changed {
                                let old = this.remove_disk(&prepared.found.path, cx);
                                let new = this.add_disk(prepared, cx);
                                cx.emit(SourcesEvent::Replaced { old, new });
                            } else {
                                this.add_disk(prepared, cx);
                            }
                        });
                        if applied.is_err() {
                            return;
                        }
                    }
                    if this.update(cx, |this, _| this.polling = false).is_err() {
                        return;
                    }
                }
            }
        });
        // Phones and cameras (WPD), listed again every few seconds on their own clock: opening
        // one can take seconds and must not hold up the disk poll. The first poll starts as soon
        // as the first scan is done.
        #[cfg(windows)]
        let wpd_task = cx.spawn({
            let cell = Arc::clone(&archive_cache);
            async move |this, cx| {
                let mut wait = WPD_FIRST_CHECK;
                loop {
                    cx.background_executor().timer(wait).await;
                    let Ok(begun) = this.update(cx, |this, cx| this.wpd_begin(cx)) else {
                        return;
                    };
                    let Some((known, cache_bytes)) = begun else {
                        wait = WPD_FIRST_CHECK;
                        continue;
                    };
                    wait = WPD_POLL_INTERVAL;
                    let cell = Arc::clone(&cell);
                    let dir = crate::state::search::cache_sibling("archives");
                    let polled = cx
                        .background_executor()
                        .spawn(async move {
                            // Listing and opening devices calls into WPD, which hangs for a
                            // device unplugged mid-call: its own pool, with a limit (Y5 S2b).
                            crate::platform::guarded::run(
                                crate::platform::guarded::Class::Device,
                                crate::platform::guarded::DEVICE_POLL_LIMIT,
                                move || wpd_poll(&known, &cell, dir, cache_bytes),
                            )
                            .done()
                            .flatten()
                        })
                        .await;
                    let applied = this.update(cx, |this, cx| this.wpd_apply(polled, cx));
                    if applied.is_err() {
                        return;
                    }
                }
            }
        });
        // iPhones and iPads (usbmuxd), on the same clock as the phones above.
        let ios_task = cx.spawn({
            let cell = Arc::clone(&archive_cache);
            async move |this, cx| {
                let mut wait = WPD_FIRST_CHECK;
                loop {
                    cx.background_executor().timer(wait).await;
                    let Ok(begun) = this.update(cx, |this, cx| this.ios_begin(cx)) else {
                        return;
                    };
                    let Some((known, names, cache_bytes)) = begun else {
                        wait = WPD_FIRST_CHECK;
                        continue;
                    };
                    wait = WPD_POLL_INTERVAL;
                    let cell = Arc::clone(&cell);
                    let dir = crate::state::search::cache_sibling("archives");
                    let polled = cx
                        .background_executor()
                        .spawn(async move {
                            // The names the poll learned go with a poll that hangs: keep a copy
                            // for the next one.
                            let spare = names.clone();
                            crate::platform::guarded::run(
                                crate::platform::guarded::Class::Device,
                                crate::platform::guarded::DEVICE_POLL_LIMIT,
                                move || ios_poll(&known, names, &cell, dir, cache_bytes),
                            )
                            .done()
                            .unwrap_or_else(|| IosPolled {
                                names: spare,
                                outcome: IosOutcome::Failed(
                                    "The device service did not answer".to_owned(),
                                ),
                            })
                        })
                        .await;
                    let applied = this.update(cx, |this, cx| this.ios_apply(polled, cx));
                    if applied.is_err() {
                        return;
                    }
                }
            }
        });
        // Which disk each drive letter is on: a quick query that needs no rights.
        let volumes_task = cx.spawn(async move |this, cx| {
            let listed = cx
                .background_executor()
                .spawn(async { device::host_volumes() })
                .await;
            match listed {
                Ok(volumes) if !volumes.is_empty() => {
                    this.update(cx, |this, cx| {
                        this.host_volumes = volumes;
                        cx.notify();
                    })
                    .ok();
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not map the host drives to their disks");
                }
            }
        });
        Self {
            items: Vec::new(),
            window_places: HashMap::new(),
            disks: Vec::new(),
            paths: Vec::new(),
            drive_roots: Vec::new(),
            remote_roots: Vec::new(),
            #[cfg(test)]
            test_drives: Vec::new(),
            failed_roots: Vec::new(),
            members: HashMap::new(),
            sealed: HashMap::new(),
            set_requests: HashMap::new(),
            scanning: true,
            polling: false,
            #[cfg(windows)]
            wpd_polling: false,
            #[cfg(windows)]
            wpd_known: Vec::new(),
            ios_polling: false,
            ios_known: Vec::new(),
            ios_names: IosNames::new(),
            ios_service_missing: false,
            host_roots: Vec::new(),
            #[cfg(test)]
            no_scans: false,
            host_volumes: Vec::new(),
            trash: Vec::new(),
            next_id: 0,
            next_disk: 0,
            cache,
            snapshots: HashMap::new(),
            snapshot_sources: HashMap::new(),
            snapshot_request: 0,
            helper_session: None,
            helper_tried: Vec::new(),
            helper_scan: 0,
            ejected: Vec::new(),
            archives: Vec::new(),
            archive_clock: 0,
            archive_request: 0,
            archive_cache,
            password_asks: VecDeque::new(),
            locked: Vec::new(),
            seconds: Vec::new(),
            journal_devices: Vec::new(),
            raw: Vec::new(),
            unlocked_keep: Vec::new(),
            stale_unlockers: Default::default(),
            unlocked_encrypted: Default::default(),
            through: Vec::new(),
            volume_ask: None,
            unlock_request: 0,
            opening: None,
            navigations: Vec::new(),
            writing: writing::Writers::new(),
            apfs_containers: writing::Containers::new(),
            write_busy: writing::Busy::new(),
            write_starting: writing::Busy::new(),
            discs: disc::Discs::new(),
            _quit: cx.on_app_quit(|this, cx| this.close_on_quit(cx)),
            _tasks: {
                #[allow(unused_mut)]
                let mut tasks = vec![
                    home_task,
                    roots_task,
                    disks_task,
                    volumes_task,
                    poll_task,
                    ios_task,
                ];
                #[cfg(windows)]
                tasks.push(wpd_task);
                tasks
            },
            _access: cx.observe_global::<DeviceAccess>(|this, cx| this.rescan_with_helper(cx)),
        }
    }

    /// Starts a poll of the portable devices: `None` while the first scan or an earlier poll
    /// still runs, else the devices seen last and the cache size.
    #[cfg(windows)]
    fn wpd_begin(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(Vec<crate::platform::wpd::WpdDevice>, u64)> {
        if self.scanning || self.wpd_polling {
            return None;
        }
        self.wpd_polling = true;
        Some((self.wpd_known.clone(), cache_budget(cx)))
    }

    /// Applies a poll of the portable devices: unplugged ones go (one `Removed` event), new ones
    /// are added, an unlocked phone replaces its "locked" row.
    #[cfg(windows)]
    fn wpd_apply(&mut self, polled: Option<WpdPolled>, cx: &mut Context<Self>) {
        self.wpd_polling = false;
        let Some(WpdPolled {
            now,
            removed,
            opened,
        }) = polled
        else {
            return;
        };
        let mut gone: Vec<SourceId> = Vec::new();
        for id in &removed {
            gone.extend(self.remove_disk(Path::new(id), cx));
        }
        if !gone.is_empty() {
            cx.emit(SourcesEvent::Removed(gone));
            cx.emit(SourcesEvent::Changed);
            cx.notify();
        }
        // Every iPhone row counts, waiting ones too: a locked or untrusted iPhone is still one
        // phone, and its row says what to do (X3 Z6).
        let phones: Vec<&str> = self.ios_known.iter().map(|ios| ios.udid.as_str()).collect();
        let apple = now.iter().filter(|d| is_apple_wpd(&d.id)).count();
        let twins: Vec<bool> = opened
            .iter()
            .map(|(device, _, _)| wpd_twin(&device.id, &phones, apple))
            .collect();
        for ((device, storages, replaces), twin) in opened.into_iter().zip(twins) {
            let id = device.id.clone();
            // The iPhone is shown through its own, fuller view.
            if twin {
                continue;
            }
            let kind = match device.kind {
                crate::platform::wpd::WpdKind::Phone => PortableKind::Phone,
                crate::platform::wpd::WpdKind::Camera => PortableKind::Camera,
                crate::platform::wpd::WpdKind::Other => PortableKind::Other,
            };
            let old = replaces.then(|| self.remove_disk(Path::new(&id), cx));
            let new = self.add_portable(
                PortableDisk {
                    path: PathBuf::from(&id),
                    device_id: id,
                    name: device.name,
                    kind,
                    format: portable_format(kind),
                    waiting: Availability::DeviceLocked,
                },
                storages,
                cx,
            );
            if let Some(old) = old {
                cx.emit(SourcesEvent::Replaced { old, new });
            }
        }
        // A phone or camera seen for the first time has its own AutoPlay choice, made as the
        // setting says so that its next connection follows it (Y5 S4).
        if now
            .iter()
            .any(|device| !self.wpd_known.iter().any(|known| known.id == device.id))
        {
            let mode = crate::lifecycle::on_arrival(cx);
            cx.background_executor()
                .spawn(async move { crate::platform::autoplay::keep(mode) })
                .detach();
        }
        self.wpd_known = now;
    }

    /// Forgets the WPD devices that were hidden as the same phone as the iPhones `udids`, which
    /// are going away: the next WPD poll sees them as new and shows them (photos only, with the
    /// hint), so a phone whose iPhone row goes is not lost while WPD still reaches it.
    #[cfg(windows)]
    fn forget_wpd_twins(&mut self, udids: &[&str]) {
        if udids.is_empty() {
            return;
        }
        let apple = self
            .wpd_known
            .iter()
            .filter(|d| is_apple_wpd(&d.id))
            .count();
        self.wpd_known.retain(|d| {
            !wpd_twin(&d.id, udids, apple) || self.disks.iter().any(|k| k.path == Path::new(&d.id))
        });
    }

    /// Windows Portable Devices exist only on Windows; nothing to forget elsewhere.
    #[cfg(not(windows))]
    fn forget_wpd_twins(&mut self, _udids: &[&str]) {}

    /// Starts a poll of the iPhones and iPads: `None` while the first scan or an earlier poll
    /// still runs, else what the last poll saw, the names it learned and the cache size.
    fn ios_begin(&mut self, cx: &mut Context<Self>) -> Option<(Vec<IosDevice>, IosNames, u64)> {
        if self.scanning || self.ios_polling {
            return None;
        }
        self.ios_polling = true;
        Some((
            self.ios_known.clone(),
            std::mem::take(&mut self.ios_names),
            cache_budget(cx),
        ))
    }

    /// Applies a poll of the iPhones and iPads: unplugged ones go, new ones are added, a device
    /// in another state (unlocked) replaces its old row.
    fn ios_apply(&mut self, polled: IosPolled, cx: &mut Context<Self>) {
        self.ios_polling = false;
        let IosPolled { names, outcome } = polled;
        self.ios_names = names;
        let (now, removed, opened) = match outcome {
            IosOutcome::ServiceMissing => {
                if !self.ios_service_missing {
                    tracing::info!(
                        hint = crate::platform::ios::service_hint(),
                        "iPhones and iPads cannot be listed: usbmuxd is not reachable"
                    );
                    // An Apple WPD row now says what to install (`disk_hint`).
                    cx.notify();
                }
                self.ios_service_missing = true;
                // The service stopped: the devices it listed cannot be read any more.
                let lost = std::mem::take(&mut self.ios_known);
                let udids: Vec<&str> = lost.iter().map(|d| d.udid.as_str()).collect();
                self.forget_wpd_twins(&udids);
                let gone: Vec<SourceId> = lost
                    .iter()
                    .flat_map(|device| self.remove_disk(&ios_path(&device.udid), cx))
                    .collect();
                if !gone.is_empty() {
                    cx.emit(SourcesEvent::Removed(gone));
                    cx.emit(SourcesEvent::Changed);
                    cx.notify();
                }
                return;
            }
            IosOutcome::Failed(text) => {
                tracing::debug!(error = %text, "could not list the iPhones and iPads");
                return;
            }
            IosOutcome::Listed {
                now,
                removed,
                opened,
            } => (now, removed, opened),
        };
        if std::mem::take(&mut self.ios_service_missing) {
            cx.notify();
        }
        let unplugged: Vec<&str> = removed.iter().map(String::as_str).collect();
        self.forget_wpd_twins(&unplugged);
        let mut gone: Vec<SourceId> = Vec::new();
        for udid in &removed {
            gone.extend(self.remove_disk(&ios_path(udid), cx));
        }
        if !gone.is_empty() {
            cx.emit(SourcesEvent::Removed(gone));
            cx.emit(SourcesEvent::Changed);
            cx.notify();
        }
        for (device, volumes, replaces) in opened {
            let path = ios_path(&device.udid);
            let (title, detail) = ios_wait_text(device.state, &device.name);
            let old = replaces.then(|| self.remove_disk(&path, cx));
            let new = self.add_portable(
                PortableDisk {
                    path,
                    device_id: device.udid,
                    name: device.name,
                    kind: PortableKind::Phone,
                    format: "AFC",
                    waiting: Availability::DeviceWaiting {
                        title: title.into(),
                        detail: detail.into(),
                    },
                },
                volumes,
                cx,
            );
            if let Some(old) = old {
                cx.emit(SourcesEvent::Replaced { old, new });
            }
        }
        // The same phone also shows through WPD (its photos only): the fuller view replaces it.
        #[cfg(windows)]
        {
            let ready: Vec<&str> = now.iter().map(|d| d.udid.as_str()).collect();
            // WPD disks only: an iPhone row's device id is its udid, never a PnP id.
            let wpd: Vec<(PathBuf, String)> = self
                .disks
                .iter()
                .filter_map(|disk| {
                    let portable = disk.portable.as_ref()?;
                    (disk.path != ios_path(&portable.device_id))
                        .then(|| (disk.path.clone(), portable.device_id.clone()))
                })
                .collect();
            let apple = wpd.iter().filter(|(_, id)| is_apple_wpd(id)).count();
            for (path, id) in wpd {
                if !wpd_twin(&id, &ready, apple) {
                    continue;
                }
                let udid = ready
                    .iter()
                    .find(|udid| same_iphone(&id, udid))
                    .or(ready.first())
                    .copied()
                    .unwrap_or_default();
                let old = self.remove_disk(&path, cx);
                let new = self
                    .disks
                    .iter()
                    .find(|disk| disk.path == ios_path(udid))
                    .and_then(Disk::first_source);
                cx.emit(SourcesEvent::Replaced { old, new });
                cx.emit(SourcesEvent::Changed);
                cx.notify();
            }
        }
        self.ios_known = now;
    }

    /// Adds a phone or camera with the storages it opened. A device with none (a locked phone)
    /// gets one source that says to unlock it. Returns its first source.
    fn add_portable(
        &mut self,
        device: PortableDisk,
        storages: Vec<PortableOpened>,
        cx: &mut Context<Self>,
    ) -> Option<SourceId> {
        let PortableDisk {
            path,
            device_id,
            name,
            kind,
            format,
            waiting,
        } = device;
        if self
            .disks
            .iter()
            .any(|disk| disk.group == SourceGroup::Disks && disk.path == path)
        {
            return None;
        }
        let disk = DiskId(self.next_disk);
        self.next_disk = self.next_disk.saturating_add(1);
        let label = SharedString::from(name);
        let size = storages
            .iter()
            .filter_map(|storage| storage.capacity)
            .fold(0u64, u64::saturating_add);
        let locked = storages.is_empty();
        let mut volumes = Vec::with_capacity(storages.len());
        for storage in storages {
            let id = self.next_source_id();
            volumes.push(id);
            let storage_label = SharedString::from(storage.name);
            let (fs, availability) = match storage.fs {
                Ok(fs) => (fs, Availability::Browsable),
                Err(text) => (
                    Unavailable::arc(&storage_label),
                    Availability::Failed(
                        format!("{storage_label} could not be read ({text}).").into(),
                    ),
                ),
            };
            self.items.push(Source {
                id,
                group: SourceGroup::Disks,
                label: storage_label,
                format: Some(SharedString::from(format)),
                fs,
                kind: SourceKind::Portable {
                    disk,
                    storage: storage.object_id,
                    writer: storage.writer,
                },
                availability,
                system: None,
                role: None,
                snapshot: None,
            });
        }
        let whole = locked.then(|| {
            let id = self.next_source_id();
            self.items.push(Source {
                id,
                group: SourceGroup::Disks,
                label: label.clone(),
                format: None,
                fs: Unavailable::arc(&label),
                kind: SourceKind::WholeDisk { disk },
                availability: waiting,
                system: None,
                role: None,
                snapshot: None,
            });
            id
        });
        self.disks.push(Disk {
            id: disk,
            group: SourceGroup::Disks,
            label,
            path,
            size,
            removable: false,
            bus: Bus::Other,
            optical: false,
            burner: false,
            media_present: true,
            scheme: None,
            unallocated: 0,
            volumes,
            whole,
            portable: Some(Portable { kind, device_id }),
            set: None,
            in_place: false,
        });
        cx.emit(SourcesEvent::Changed);
        cx.notify();
        self.disks.last().and_then(Disk::first_source)
    }

    /// Every source, in the order they were added.
    pub fn items(&self) -> &[Source] {
        &self.items
    }

    /// Every disk and image, in the order they were added.
    pub fn disks(&self) -> &[Disk] {
        &self.disks
    }

    /// The disk called `id`.
    pub fn disk(&self, id: DiskId) -> Option<&Disk> {
        self.disks.iter().find(|disk| disk.id == id)
    }

    /// The device the source `id` is read from or written to, for the transfer queue: the drive
    /// of its image or archive file, its raw disk, or its own key for a phone or camera (one for
    /// all of its storages). Only reads memory and the text of paths.
    pub fn device_of(&self, id: SourceId) -> String {
        let device = self.source(id).and_then(|source| match &source.kind {
            SourceKind::Archive { path } => Some(device_key(path)),
            SourceKind::Volume { disk, .. } | SourceKind::WholeDisk { disk } => {
                self.disk(*disk).map(|disk| device_key(&disk.path))
            }
            SourceKind::Portable { disk, .. } => Some(format!("portable:{}", disk.0)),
            SourceKind::Host => None,
        });
        device.unwrap_or_else(|| format!("source:{}", id.0))
    }

    /// The volumes of `disk` by the bytes they lie on, in map order: the volumes of a container
    /// are one span. Empty for a disk that failed as a whole.
    pub fn spans(&self, disk: &Disk) -> Vec<Span> {
        let volumes: Vec<(SourceId, u64, u64)> = disk
            .volumes
            .iter()
            .filter_map(|&id| match self.source(id)?.kind {
                SourceKind::Volume { start, len, .. } => Some((id, start, len)),
                SourceKind::Host
                | SourceKind::Archive { .. }
                | SourceKind::WholeDisk { .. }
                | SourceKind::Portable { .. } => None,
            })
            .collect();
        group_spans(&volumes)
    }

    /// Adds the host folder `path` as a source, as the startup tasks do for a drive. For the
    /// tests of the host's live sizes, which need a source whose root they own.
    #[cfg(test)]
    pub fn add_host_for_test(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Option<SourceId> {
        let before = self.host_roots.len();
        let probed = probe(path, String::from("Test"))?;
        self.add_roots(vec![probed], cx);
        (self.host_roots.len() > before)
            .then(|| self.host_roots.last().map(|(id, _)| *id))
            .flatten()
    }

    /// Lists the source `id` under `group`, to stand for an opened image in a test.
    #[cfg(test)]
    pub fn set_group_for_test(&mut self, id: SourceId, group: SourceGroup) {
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            source.group = group;
        }
    }

    /// [`Self::add_host_for_test`] for a folder that counts as a whole local drive.
    #[cfg(test)]
    pub fn add_host_drive_for_test(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Option<SourceId> {
        self.test_drives.push(path.clone());
        self.add_host_for_test(path, cx)
    }

    /// Adds the host folder `path` as a source of its own (a pinned folder or cloud place that lies
    /// in no source yet) and returns it; the existing source when `path` is already one. `None`
    /// when the folder cannot be opened.
    pub fn open_host_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Option<SourceId> {
        let existing = |this: &Self| {
            this.host_roots
                .iter()
                .find(|(_, root)| root == &path)
                .map(|(id, _)| *id)
        };
        if let Some(id) = existing(self) {
            return Some(id);
        }
        let label = crate::state::pins::display_name(&path.display().to_string());
        let probed = probe(path.clone(), label)?;
        self.add_roots(vec![probed], cx);
        existing(self)
    }

    /// The host path of `location`, when it lies in a host source.
    pub fn host_path_of(&self, location: &crate::state::navigation::Location) -> Option<PathBuf> {
        let mut path = self.host_root(location.source())?.to_path_buf();
        for crumb in location.crumbs().iter().skip(1) {
            path.push(crumb.name.as_ref());
        }
        Some(exact_path(path))
    }

    /// The host folder that is the top of the host source `id`.
    pub fn host_root(&self, id: SourceId) -> Option<&std::path::Path> {
        self.host_roots
            .iter()
            .find(|(source, _)| *source == id)
            .map(|(_, root)| root.as_path())
    }

    /// Whether this process may scan `id` (index it, or walk it to measure it): always, except in
    /// a test instance confined to a folder (`test-driver`), which scans only what lies below it.
    pub fn may_scan(&self, id: SourceId) -> bool {
        #[cfg(test)]
        if self.no_scans {
            return false;
        }
        #[cfg(feature = "test-driver")]
        {
            let at = self.source(id).and_then(|item| match &item.kind {
                SourceKind::Host => self.host_root(id),
                SourceKind::Archive { path } => Some(path.as_path()),
                SourceKind::Volume { disk, .. }
                | SourceKind::WholeDisk { disk }
                | SourceKind::Portable { disk, .. } => {
                    self.disk(*disk).map(|disk| disk.path.as_path())
                }
            });
            crate::platform::test_pipe::scans(at)
        }
        #[cfg(not(feature = "test-driver"))]
        {
            let _ = id;
            true
        }
    }

    /// Every whole local drive (not a network or optical one), with its root and the sidebar's
    /// name for it: what Settings, Storage measures.
    pub fn local_drives(&self) -> Vec<(SourceId, PathBuf, SharedString)> {
        self.host_roots
            .iter()
            .filter(|(id, _)| self.is_local_drive(*id))
            .map(|(id, root)| {
                let label = self.source(*id).map_or_else(
                    || SharedString::from(root.display().to_string()),
                    |s| s.label.clone(),
                );
                (*id, root.clone(), label)
            })
            .collect()
    }

    /// True when the host source `id` is a whole local drive (`C:\`, `/`), the kind indexed at
    /// launch (X3 Z1): not Home or a folder inside a drive, not a network or optical drive.
    pub fn is_local_drive(&self, id: SourceId) -> bool {
        self.host_root(id).is_some_and(|root| {
            #[cfg(test)]
            if self.test_drives.iter().any(|have| have == root) {
                return true;
            }
            root.parent().is_none() && !self.remote_roots.iter().any(|have| have == root)
        })
    }

    /// For a host source that is not itself a whole drive: the local drive source whose index
    /// covers it (its root is a path prefix of `id`'s root), and the folder names from the
    /// drive's root down to `id`'s root (S3: Home is answered from `C:\`'s index).
    pub fn covering_drive(&self, id: SourceId) -> Option<(SourceId, Vec<String>)> {
        let found = self.drive_around(id);
        // A confined test instance may not index the drive, so the folder stands alone: a
        // search in it would otherwise wait for an index that never comes.
        #[cfg(feature = "test-driver")]
        let found = found.filter(|(drive, _)| self.may_scan(*drive));
        found
    }

    /// [`Self::covering_drive`], whether or not the drive's index may be built.
    fn drive_around(&self, id: SourceId) -> Option<(SourceId, Vec<String>)> {
        if let Some(drive) = self.same_volume_drive(id) {
            return Some((drive, Vec::new()));
        }
        let root = self.host_root(id)?;
        if self.is_local_drive(id) {
            return None;
        }
        // The nearest drive wins (drives do not nest; tests make them from folders).
        self.host_roots
            .iter()
            .filter(|(drive, _)| *drive != id && self.is_local_drive(*drive))
            .filter_map(|(drive, drive_root)| {
                names_below(drive_root, root).map(|names| (*drive, names))
            })
            .min_by_key(|(_, names)| names.len())
    }

    /// Who reads the volume `id`: the host's driver ([`Reader::Windows`]) or Disk Atlas's own engine.
    /// `None` for a host drive or folder, which only the host ever reads.
    pub fn read_by(&self, id: SourceId) -> Option<Reader> {
        if self.through.iter().any(|(have, _)| *have == id) {
            Some(Reader::Windows)
        } else if self.host_root(id).is_some() {
            None
        } else {
            Some(Reader::DiskAtlas)
        }
    }

    /// For a source read through a Windows volume (a Volumes row of a disk the host mounts): the
    /// host source of the same volume, whose index answers for it. A volume has one identity and
    /// one index, however it is opened (Y1 V1). Matches the host source by drive letter or, for
    /// a volume without a letter, by its GUID path.
    pub fn same_volume_drive(&self, id: SourceId) -> Option<SourceId> {
        let (_, through) = self.through.iter().find(|(have, _)| *have == id)?;
        self.host_roots
            .iter()
            .filter(|(drive, _)| *drive != id && self.is_local_drive(*drive))
            .find(|(_, root)| same_volume_root(root, through))
            .map(|(drive, _)| *drive)
    }

    /// True when the host source `id` lives on a local drive: a whole local drive, or a folder
    /// on one such as Home. Its index can follow changes through a watcher (X3 Z1); a network
    /// or optical drive, or anything on one, cannot.
    pub fn is_local_host(&self, id: SourceId) -> bool {
        self.host_root(id)
            .is_some_and(|root| on_local_drive(root, &self.remote_roots))
    }

    /// True when listing the host source `id` can hang inside the OS: a network share (a UNC
    /// path or a mapped drive) or an optical drive. Such a folder is read through
    /// [`crate::platform::guarded`].
    pub fn is_hang_prone(&self, id: SourceId) -> bool {
        self.host_root(id)
            .is_some_and(|root| is_unc(root) || !on_local_drive(root, &self.remote_roots))
    }

    /// The pool a read of the source `id` must go through, with its limit: the network pool for
    /// a share or an optical drive, the device pool for a phone or camera; `None` for a source
    /// that cannot hang (Y5 S2b).
    pub fn hang_class(&self, id: SourceId) -> Option<(crate::platform::guarded::Class, Duration)> {
        use crate::platform::guarded::{Class, DEVICE_LIMIT, NETWORK_LIMIT};
        if self.is_hang_prone(id) {
            return Some((Class::Network, NETWORK_LIMIT));
        }
        self.source(id)
            .is_some_and(|source| matches!(source.kind, SourceKind::Portable { .. }))
            .then_some((Class::Device, DEVICE_LIMIT))
    }

    /// The label of the physical disk (its model) under the host root `id`, when the host mounts
    /// that root from a disk Disk Atlas listed.
    pub fn host_disk_label(&self, id: SourceId) -> Option<SharedString> {
        let (_, root) = self.host_roots.iter().find(|(source, _)| *source == id)?;
        let root = trim_root(root);
        let volume = self
            .host_volumes
            .iter()
            .find(|volume| trim_root(&volume.root).eq_ignore_ascii_case(&root))?;
        self.disks
            .iter()
            .find(|disk| disk.path == volume.disk)
            .map(|disk| disk.label.clone())
    }

    /// What the sidebar calls `disk`: its label, with the drive letters or device number added
    /// when another disk in the same group has the same label.
    pub fn disk_label(&self, disk: &Disk) -> SharedString {
        match self.disk_twin_note(disk) {
            Some(note) => SharedString::from(format!("{} \u{00b7} {note}", disk.label)),
            None => disk.label.clone(),
        }
    }

    /// The line under an iPhone that shows only through WPD because the Apple service is missing:
    /// it says what the row shows and what to install (`x2-look-reach-preview.md` 3.7).
    pub fn disk_hint(&self, disk: &Disk) -> Option<SharedString> {
        if let Some(set) = &disk.set {
            return sets::missing_text(set).map(Into::into);
        }
        let wpd = disk
            .portable
            .as_ref()
            .is_some_and(|portable| self.ios_service_missing && is_apple_wpd(&portable.device_id));
        wpd.then(|| ios_missing_hint(crate::platform::ios::service_hint()).into())
    }

    /// What tells `disk` apart from another disk of its group with the same label: its drive
    /// letters (`"C:"`), else its device number (`"Disk 1"`). `None` when its label is unique.
    pub fn disk_twin_note(&self, disk: &Disk) -> Option<String> {
        let key = disk.label.trim().to_lowercase();
        let shared = self.disks.iter().any(|other| {
            other.id != disk.id
                && other.group == disk.group
                && other.label.trim().to_lowercase() == key
        });
        if !shared {
            return None;
        }
        let roots: Vec<String> = self
            .host_volumes
            .iter()
            .filter(|volume| volume.disk == disk.path)
            .map(|volume| trim_root(&volume.root))
            .collect();
        let full = disambiguated_label(&disk.label, true, &roots, &disk.path);
        full.strip_prefix(disk.label.as_ref())
            .and_then(|rest| rest.strip_prefix(" \u{00b7} "))
            .map(str::to_owned)
    }

    /// The Trash and Desktop folders of volume `id` that hold something.
    pub fn trash(&self, id: SourceId) -> &[TrashFolder] {
        self.trash
            .iter()
            .find(|(source, _)| *source == id)
            .map_or(&[], |(_, rows)| rows.as_slice())
    }

    /// The source called `id`.
    pub fn source(&self, id: SourceId) -> Option<&Source> {
        self.items.iter().find(|source| source.id == id)
    }

    /// The volume `id` stands for on its disk: the live volume of a snapshot, else `id` itself.
    pub fn live_volume(&self, id: SourceId) -> SourceId {
        self.source(id)
            .and_then(|source| source.snapshot)
            .map_or(id, |snapshot| snapshot.volume)
    }

    /// The snapshots of `volume`, newest first, once listed. `None` when it has none.
    pub fn snapshots(&self, volume: SourceId) -> Option<&Arc<[SnapshotInfo]>> {
        self.snapshots.get(&volume)
    }

    /// The source of snapshot `id` of `volume`, when it has been opened.
    pub fn snapshot_source(&self, volume: SourceId, id: u64) -> Option<SourceId> {
        self.snapshot_sources.get(&(volume, id)).copied()
    }

    /// Opens snapshot `id` of `volume` in the background as a source of its own, then
    /// [`SourcesEvent::Selected`] names it. One already opened is selected at once. When the user
    /// picks another snapshot before this one is ready, this one is kept but not selected.
    pub fn open_snapshot(&mut self, volume: SourceId, id: u64, cx: &mut Context<Self>) {
        self.snapshot_request = self.snapshot_request.wrapping_add(1);
        if let Some(existing) = self.snapshot_source(volume, id) {
            cx.emit(SourcesEvent::Selected(existing));
            return;
        }
        let Some(parent) = self.source(volume).cloned() else {
            return;
        };
        let request = self.snapshot_request;
        let fs = Arc::clone(&parent.fs);
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn_caught("snapshot open", async move { fs.open_snapshot(id) })
                .await
                .unwrap_or_else(|| Err(Error::unsupported("the snapshot reader stopped")));
            this.update(cx, |this, cx| {
                // The same snapshot asked twice while it opened: the first one in wins.
                let added = match this.snapshot_source(volume, id) {
                    Some(existing) => existing,
                    None => this.add_snapshot(&parent, id, opened),
                };
                // Writing went on or off while it opened: it was opened from the old view.
                if let Some(now) = this.source(volume).map(|source| Arc::clone(&source.fs))
                    && !Arc::ptr_eq(&now, &parent.fs)
                {
                    this.reopen_snapshots(volume, &now, cx);
                }
                cx.emit(SourcesEvent::Changed);
                if this.snapshot_request == request {
                    cx.emit(SourcesEvent::Selected(added));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Adds the source of snapshot `id` of `parent`: browsable when it opened, else failed with
    /// the reason, so selecting it says what went wrong.
    fn add_snapshot(
        &mut self,
        parent: &Source,
        id: u64,
        opened: EngineResult<Arc<dyn FileSystem>>,
    ) -> SourceId {
        let source_id = self.next_source_id();
        let name = self
            .snapshots(parent.id)
            .and_then(|list| list.iter().find(|snapshot| snapshot.id == id))
            .map_or_else(
                || format!("snapshot {id}"),
                |snapshot| snapshot.name.clone(),
            );
        let (fs, availability, label) = match opened {
            Ok(fs) => {
                let label = fs.info().name;
                (fs, Availability::Browsable, label)
            }
            Err(error) => {
                let label = format!("{} \u{2014} {name}", parent.label);
                (
                    Unavailable::arc(&label),
                    Availability::Failed(
                        format!("This snapshot could not be read ({error}).").into(),
                    ),
                    label,
                )
            }
        };
        self.items.push(Source {
            id: source_id,
            group: parent.group,
            label: SharedString::from(label),
            format: parent.format.clone(),
            fs,
            kind: parent.kind.clone(),
            availability,
            system: parent.system,
            role: parent.role,
            snapshot: Some(SnapshotOf {
                volume: parent.id,
                id,
            }),
        });
        self.snapshot_sources.insert((parent.id, id), source_id);
        source_id
    }

    /// The snapshot source `id` could not be opened again: it says so instead of reading a view
    /// that goes stale.
    fn fail_snapshot(&mut self, id: SourceId, error: &Error) {
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            source.fs = Unavailable::arc(&source.label);
            source.availability =
                Availability::Failed(format!("This snapshot could not be read ({error}).").into());
        }
    }

    /// Asks every browsable volume in `volumes` for its snapshots, on the background executor,
    /// and records the ones that have any in one update.
    fn list_snapshots(&mut self, volumes: &[SourceId], cx: &mut Context<Self>) {
        let asked: Vec<(SourceId, Arc<dyn FileSystem>)> = volumes
            .iter()
            .filter_map(|&id| self.source(id))
            .filter(|source| source.availability.is_browsable())
            .map(|source| (source.id, Arc::clone(&source.fs)))
            .collect();
        if asked.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    asked
                        .into_iter()
                        .filter_map(|(id, fs)| match fs.snapshots() {
                            Ok(list) if !list.is_empty() => Some((id, newest_first(list))),
                            Ok(_) => None,
                            Err(error) => {
                                tracing::debug!(%error, "could not list a volume's snapshots");
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            if found.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                for (id, list) in found {
                    this.snapshots.insert(id, list.into());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// When a live helper session exists, reads every disk that waits for permission through
    /// it and replaces the disk with the result. Each disk is tried once per session.
    fn rescan_with_helper(&mut self, cx: &mut Context<Self>) {
        let Some(session) = DeviceAccess::live_session(cx) else {
            return;
        };
        let same = self
            .helper_session
            .as_ref()
            .is_some_and(|seen| seen.ptr_eq(&Arc::downgrade(&session)));
        if !same {
            self.helper_session = Some(Arc::downgrade(&session));
            self.helper_tried.clear();
        }
        let waiting: Vec<PathBuf> = self
            .disks
            .iter()
            .filter(|disk| {
                disk.group == SourceGroup::Disks
                    && !self.helper_tried.contains(&disk.path)
                    && disk
                        .whole
                        .and_then(|id| self.source(id))
                        .is_some_and(|source| source.availability == Availability::NeedsElevation)
            })
            .map(|disk| disk.path.clone())
            .collect();
        if waiting.is_empty() {
            return;
        }
        self.helper_tried.extend(waiting.iter().cloned());
        self.helper_scan = self.helper_scan.wrapping_add(1);
        let scan = self.helper_scan;
        let cache = Arc::clone(&self.cache);
        cx.spawn(async move |this, cx| {
            let scanned = cx
                .background_executor()
                .spawn(async move {
                    let listed = device::list().unwrap_or_default();
                    listed
                        .into_iter()
                        .filter(|info| waiting.contains(&info.path))
                        .map(|info| scan_device(&info, &cache, Some(Arc::clone(&session))))
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                if this.helper_scan != scan {
                    // A newer rescan started meanwhile: let it try these disks again.
                    this.helper_tried.clear();
                    this.rescan_with_helper(cx);
                    return;
                }
                for prepared in scanned {
                    if prepared.whole == Some(Availability::NeedsElevation) {
                        continue;
                    }
                    let path = prepared.found.path.clone();
                    let old = this.remove_disk(&path, cx);
                    let new = this.add_disk(prepared, cx);
                    cx.emit(SourcesEvent::Replaced { old, new });
                }
            })
            .ok();
        })
        .detach();
    }

    /// Starts a poll: `None` while the first scan or an earlier poll still runs, else the host
    /// paths not worth probing again.
    fn poll_begin(&mut self) -> Option<Vec<PathBuf>> {
        if self.scanning || self.polling {
            return None;
        }
        self.polling = true;
        Some(
            self.paths
                .iter()
                .chain(&self.failed_roots)
                .cloned()
                .collect(),
        )
    }

    /// Applies what a poll found: unplugged disks and drives go (one `Removed` event), new
    /// drives are added. Returns the disks to read, each with whether it replaces a listed one.
    /// Clears `polling` when there is nothing to read.
    fn poll_apply(
        &mut self,
        listed: EngineResult<Vec<DeviceInfo>>,
        roots: Vec<PathBuf>,
        fresh: Vec<Probed>,
        cx: &mut Context<Self>,
    ) -> Vec<(DeviceInfo, bool)> {
        let mut gone: Vec<SourceId> = Vec::new();
        // Drive letters.
        for path in self.drive_roots.clone() {
            if !roots.contains(&path) {
                gone.extend(self.remove_host_root(&path));
            }
        }
        self.drive_roots
            .extend(fresh.iter().map(|root| root.path.clone()));
        self.remote_roots.extend(
            fresh
                .iter()
                .filter(|root| root.remote)
                .map(|root| root.path.clone()),
        );
        self.add_roots(fresh, cx);
        self.failed_roots = roots
            .into_iter()
            .filter(|path| !self.paths.contains(path))
            .collect();

        // Physical disks.
        let mut to_scan = Vec::new();
        match listed {
            Ok(mut now) => {
                let at = Instant::now();
                self.ejected
                    .retain(|e| at.saturating_duration_since(e.at) < EJECT_QUIET);
                let ejected = &self.ejected;
                now.retain(|info| !is_quiet(ejected, &info.path, info.media_present, at));
                let known: Vec<DeviceKey> = self
                    .disks
                    .iter()
                    // Phones and cameras have their own poll: `device::list` never lists them.
                    .filter(|disk| {
                        disk.group == SourceGroup::Disks
                            && disk.portable.is_none()
                            && disk.set.is_none()
                    })
                    .map(|disk| DeviceKey {
                        path: disk.path.clone(),
                        size: disk.size,
                        media_present: disk.media_present,
                    })
                    .collect();
                let keys: Vec<DeviceKey> = now.iter().map(DeviceKey::of).collect();
                let diff = diff_devices(&known, &keys);
                for path in &diff.removed {
                    gone.extend(self.remove_disk(path, cx));
                }
                for info in now {
                    if diff.added.contains(&info.path) {
                        to_scan.push((info, false));
                    } else if diff.changed.contains(&info.path) && !self.disc_is_burning(&info.path)
                    {
                        // A disc that is being burned changes size under the burn: the burn
                        // reads the drive again itself when it is done.
                        to_scan.push((info, true));
                    }
                }
            }
            Err(error) => tracing::debug!(%error, "could not list the physical disks again"),
        }
        if !gone.is_empty() {
            cx.emit(SourcesEvent::Removed(gone));
            cx.emit(SourcesEvent::Changed);
            cx.notify();
            self.reassemble(cx);
        }
        if to_scan.is_empty() {
            self.polling = false;
        }
        to_scan
    }

    /// Ejects the disk `id`. A disk with media is closed first: its sources go (open windows show
    /// "Disconnected") and nothing of it stays open, then the engine ejects on the background
    /// executor. A refusal puts the disk back and says why. The caller has asked the user.
    pub fn eject_disk(&mut self, id: DiskId, cx: &mut Context<Self>) {
        let Some(disk) = self.disk(id).filter(|disk| disk.can_eject()) else {
            return;
        };
        let (path, media_present, optical) = (disk.path.clone(), disk.media_present, disk.optical);
        let volumes: Vec<SourceId> = disk.volumes.to_vec();
        let label = self.disk_label(disk).to_string();
        // A SquashFS or cramfs image keeps its changes until Apply: ejecting would lose them.
        if let Some(text) = self.pending_eject_refusal(&volumes) {
            cx.emit(SourcesEvent::Notice { text, failed: true });
            cx.notify();
            return;
        }
        // A volume elsewhere is being written with its journal on this disk.
        if let Some(other) = self.journal_held_on(id) {
            cx.emit(SourcesEvent::Notice {
                text: format!(
                    "Turn writing off for \u{201c}{other}\u{201d} first: its journal is on this disk."
                ),
                failed: true,
            });
            cx.notify();
            return;
        }
        let now = Instant::now();
        if is_quiet(&self.ejected, &path, media_present, now) {
            // Already on its way out.
            return;
        }
        // An empty optical drive has nothing open: its tray just opens.
        let close_first = !(optical && !media_present);
        self.ejected.push(Ejected {
            path: path.clone(),
            media_present,
            at: now,
        });
        // Writing is closed before the disk goes: the writers are taken now and closed on the
        // background executor ahead of the eject.
        let writers = self.take_writers_of(&volumes);
        if close_first {
            let gone = self.remove_disk(&path, cx);
            if !gone.is_empty() {
                cx.emit(SourcesEvent::Removed(gone));
            }
            // A set that used this disk holds it open: it must go before the eject.
            self.reassemble(cx);
            cx.emit(SourcesEvent::Changed);
            cx.emit(SourcesEvent::Notice {
                text: format!("Ejecting {label}\u{2026}"),
                failed: false,
            });
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    for writer in &writers {
                        writer.close()?;
                    }
                    device::eject(&target)
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    for e in this.ejected.iter_mut().filter(|e| e.path == path) {
                        e.at = Instant::now();
                    }
                    if !optical {
                        cx.emit(SourcesEvent::Notice {
                            text: format!("{label} can be removed safely."),
                            failed: false,
                        });
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "could not eject a disk");
                    this.ejected.retain(|e| e.path != path);
                    cx.emit(SourcesEvent::Notice {
                        text: eject_error_text(&label, &error),
                        failed: true,
                    });
                    if close_first {
                        this.rescan_disk(path, false, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Closes the tray of the optical drive `id`; the poll sees the disc arrive.
    pub fn close_tray(&mut self, id: DiskId, cx: &mut Context<Self>) {
        let Some(disk) = self.disk(id).filter(|disk| disk.can_close_tray()) else {
            return;
        };
        let path = disk.path.clone();
        let label = self.disk_label(disk).to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { device::load_media(&path) })
                .await;
            if let Err(error) = result {
                this.update(cx, |_, cx| {
                    cx.emit(SourcesEvent::Notice {
                        text: format!("Could not close the tray of {label}: {error}"),
                        failed: true,
                    });
                })
                .ok();
            }
        })
        .detach();
    }

    /// Reads the device at `path` again and lists it, as when it was plugged in.
    /// `select`: the disk's first source is shown when it is listed (after a burn made a blank
    /// disc's volume, so the tab does not keep showing the row that went).
    fn rescan_disk(&mut self, path: PathBuf, select: bool, cx: &mut Context<Self>) {
        let cache = Arc::clone(&self.cache);
        cx.spawn(async move |this, cx| {
            let Ok(helper) = this.update(cx, |_, cx| DeviceAccess::live_session(cx)) else {
                return;
            };
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let info = device::list()
                        .ok()?
                        .into_iter()
                        .find(|info| info.path == path)?;
                    Some(scan_device(&info, &cache, helper))
                })
                .await;
            if let Some(prepared) = prepared {
                // A disk the poll has already put back is not added twice.
                this.update(cx, |this, cx| {
                    if let Some(first) = this.add_disk(prepared, cx)
                        && select
                    {
                        cx.emit(SourcesEvent::Selected(first));
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    /// Removes the host root at `path`. Returns its source id.
    fn remove_host_root(&mut self, path: &Path) -> Option<SourceId> {
        let at = self.host_roots.iter().position(|(_, root)| root == path)?;
        let (id, _) = self.host_roots.remove(at);
        self.paths.retain(|have| have != path);
        self.drive_roots.retain(|have| have != path);
        self.remote_roots.retain(|have| have != path);
        self.items.retain(|source| source.id != id);
        self.trash.retain(|(have, _)| *have != id);
        self.through.retain(|(have, _)| *have != id);
        self.snapshots.retain(|have, _| *have != id);
        Some(id)
    }

    /// Removes the physical disk at `path` and its sources. Returns the removed source ids.
    fn remove_disk(&mut self, path: &Path, cx: &mut Context<Self>) -> Vec<SourceId> {
        let Some(at) = self
            .disks
            .iter()
            .position(|disk| disk.group == SourceGroup::Disks && disk.path == path)
        else {
            return Vec::new();
        };
        self.remove_disk_at(at, cx)
    }

    /// Removes the disk at index `at` of [`Sources::disks`] and its sources.
    fn remove_disk_at(&mut self, at: usize, cx: &mut Context<Self>) -> Vec<SourceId> {
        if at >= self.disks.len() {
            return Vec::new();
        }
        let disk = self.disks.remove(at);
        self.members.remove(&disk.id);
        self.sealed.retain(|(path, _), _| *path != disk.path);
        let mut ids: Vec<SourceId> = disk.volumes.iter().copied().chain(disk.whole).collect();
        // The snapshots opened on its volumes go with it.
        let snapshots: Vec<SourceId> = self
            .items
            .iter()
            .filter(|source| {
                source
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| ids.contains(&snapshot.volume))
            })
            .map(|source| source.id)
            .collect();
        ids.extend(snapshots);
        self.snapshot_sources
            .retain(|_, source| !ids.contains(source));
        self.items.retain(|source| !ids.contains(&source.id));
        self.trash.retain(|(id, _)| !ids.contains(id));
        self.unlocked_keep.retain(|(id, _)| !ids.contains(id));
        self.unlocked_encrypted.retain(|id, _| !ids.contains(id));
        self.locked.retain(|(id, _)| !ids.contains(id));
        self.seconds.retain(|second| !ids.contains(&second.volume));
        self.journal_devices.retain(|(id, _)| !ids.contains(id));
        self.raw.retain(|(id, _)| !ids.contains(id));
        self.through.retain(|(id, _)| !ids.contains(id));
        self.snapshots.retain(|id, _| !ids.contains(id));
        writing::forget(&mut self.writing, &ids);
        // A container whose volumes all went with the disk is forgotten with them.
        self.prune_containers();
        self.detach_devices(&ids, cx);
        ids
    }

    /// Opens the disk image at `path` in the background and adds it to Disk images; then
    /// [`SourcesEvent::Selected`] names its first source. An image already listed is not added
    /// again: it is selected.
    pub fn open_image(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(first) = self.find_image(&path) {
            cx.emit(SourcesEvent::Selected(first));
            return;
        }
        let cache = Arc::clone(&self.cache);
        cx.spawn(async move |this, cx| {
            let Some(prepared) = cx
                .background_executor()
                .spawn_caught("image scan", async move { scan_image(path, &cache) })
                .await
            else {
                return;
            };
            this.update(cx, |this, cx| {
                if let Some(first) = this.add_disk(prepared, cx) {
                    cx.emit(SourcesEvent::Selected(first));
                }
            })
            .ok();
        })
        .detach();
    }

    /// The first source of the image already listed for `path`.
    fn find_image(&self, path: &Path) -> Option<SourceId> {
        self.disks
            .iter()
            .find(|disk| disk.group == SourceGroup::DiskImages && disk.path == path)
            .and_then(Disk::first_source)
    }

    /// Tells the sources which folder a window shows, so an archive on screen is never closed.
    pub fn track_navigation(&mut self, navigation: &Entity<Navigation>) {
        self.navigations.retain(|weak| weak.upgrade().is_some());
        let weak = navigation.downgrade();
        if !self.navigations.iter().any(|have| have == &weak) {
            self.navigations.push(weak);
        }
    }

    /// Opens the archive file at `path` in the background as a source, then `navigation` goes to
    /// its top, with `outer` (the host folder holding the file) before it in the breadcrumb. An
    /// archive already open is reused. A password-protected one asks first
    /// ([`Self::archive_question`]); a failure is a footer notice.
    ///
    /// At most 8 archives stay open (spec 0.5, a few at a time): adding a 9th closes the least
    /// recently used one that no window shows. A closed source's filesystem stays alive in the
    /// history entries that hold it.
    pub fn open_archive(
        &mut self,
        path: PathBuf,
        outer: Location,
        navigation: WeakEntity<Navigation>,
        cx: &mut Context<Self>,
    ) {
        self.begin_archive(path, ArchiveThen::Show { outer, navigation }, None, cx);
    }

    /// Opens the archive file at `path` in the background (an archive already open is reused,
    /// and one opened only for this is not added as a source) and queues the extract of its top
    /// level as a transfers job. A password-protected one asks first, like `open_archive`; a
    /// failure is a footer notice.
    pub fn extract_archive(
        &mut self,
        path: PathBuf,
        request: ExtractRequest,
        cx: &mut Context<Self>,
    ) {
        self.begin_archive(path, ArchiveThen::Extract(request), None, cx);
    }

    /// The encrypted volume waiting for its secret (the unlock sheet's question).
    pub fn volume_question(&self) -> Option<PasswordQuestion> {
        let ask = self.volume_ask.as_ref()?;
        Some(PasswordQuestion {
            name: ask.name.clone(),
            wrong: ask.wrong,
            volume: true,
            source: Some(ask.id),
            window: ask.window,
            on: self.disk_of_volume(ask.id),
            format: ask.format.clone(),
            failure: ask.failure.clone(),
            hint: ask.hint.clone(),
            trying: ask.trying,
            write: ask.write,
        })
    }

    /// The label of the disk or image the volume `id` lies on.
    fn disk_of_volume(&self, id: SourceId) -> Option<SharedString> {
        let SourceKind::Volume { disk, .. } = self.source(id)?.kind else {
            return None;
        };
        self.disk(disk).map(|disk| self.disk_label(disk))
    }

    /// The first archive question `window` shows: its own, or one no window owns.
    fn archive_ask_at(&self, window: WindowId) -> Option<usize> {
        self.password_asks
            .iter()
            .position(|ask| ask.window.is_none_or(|asked| asked == window))
    }

    /// The archive waiting for its password in `window` (the strip's question).
    pub fn archive_question(&self, window: WindowId) -> Option<PasswordQuestion> {
        let ask = &self.password_asks[self.archive_ask_at(window)?];
        Some({
            let name = ask.path.file_name().map_or_else(
                || ask.path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            PasswordQuestion {
                name: SharedString::from(name),
                wrong: ask.wrong,
                volume: false,
                source: None,
                window: ask.window,
                on: None,
                format: SharedString::default(),
                failure: None,
                hint: None,
                trying: false,
                write: false,
            }
        })
    }

    /// True when `id` is an encrypted volume waiting for its password.
    pub fn is_locked(&self, id: SourceId) -> bool {
        self.locked.iter().any(|(have, _)| *have == id)
            && self
                .source(id)
                .is_some_and(|source| source.availability == Availability::Locked)
    }

    /// True when the volume `id` was unlocked here and can be locked again: "Lock" is offered
    /// (not while writing is on, which must be turned off first).
    pub fn can_lock(&self, id: SourceId) -> bool {
        self.unlocked_keep.iter().any(|(have, _)| *have == id)
            && (self.raw.iter().any(|(have, _)| *have == id)
                || self
                    .source(id)
                    .is_some_and(|source| source.availability == Availability::Browsable))
    }

    /// The encryption (the container's format: "LUKS", "BitLocker", "Core Storage", "APFS") the
    /// volume `id` was unlocked through here, for Properties. `None` for a volume that is not
    /// encrypted or was unlocked by someone else.
    pub fn unlocked_container(&self, id: SourceId) -> Option<SharedString> {
        self.unlocked_keep
            .iter()
            .any(|(have, _)| *have == id)
            .then(|| self.source(id).and_then(|source| source.format.clone()))
            .flatten()
    }

    /// The cipher the encryption of the volume `id` reports (LUKS's header, VeraCrypt's after the unlock,
    /// BitLocker's method), as the format writes it. `None` when not unlocked here or not reported.
    pub fn unlocked_cipher(&self, id: SourceId) -> Option<String> {
        self.unlocked_keep
            .iter()
            .find(|(have, _)| *have == id)
            .and_then(|(_, unlocker)| unlocker.cipher())
    }

    /// Locks the volume `id` again (the sidebar's "Lock"): its windows leave it, its file system
    /// is let go (and with it the key it held) and the row asks for the password again.
    pub fn lock_volume(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if !self.can_lock(id) {
            return;
        }
        if self.is_writing(id) || self.write_busy.contains(&id) {
            cx.emit(SourcesEvent::Notice {
                text: "Turn writing off before locking this volume.".to_owned(),
                failed: true,
            });
            return;
        }
        self.relock(id, cx);
    }

    /// Puts the unlocked volume `id` back to its locked row. Windows showing it go to the
    /// locked row's root, as they do when it unlocks.
    pub(super) fn relock(&mut self, id: SourceId, cx: &mut Context<Self>) {
        let Some(at) = self.unlocked_keep.iter().position(|(have, _)| *have == id) else {
            return;
        };
        let (_, unlocker) = self.unlocked_keep.remove(at);
        let Some(source) = self.items.iter_mut().find(|source| source.id == id) else {
            return;
        };
        source.fs = Unavailable::arc(&source.label);
        source.availability = Availability::Locked;
        self.locked.retain(|(have, _)| *have != id);
        self.locked.push((id, unlocker));
        // Its unlocker predates anything written meanwhile: the next unlock mounts afresh.
        self.stale_unlockers.insert(id);
        self.unlocked_encrypted.remove(&id);
        self.trash.retain(|(have, _)| *have != id);
        // It holds the decrypted bytes, and with them the key.
        self.seconds.retain(|second| second.volume != id);
        self.raw.retain(|(have, _)| *have != id);
        self.journal_devices.retain(|(have, _)| *have != id);
        self.detach_devices(&[id], cx);
        cx.emit(SourcesEvent::Changed);
        cx.emit(SourcesEvent::Replaced {
            old: vec![id],
            new: Some(id),
        });
        cx.notify();
    }

    /// The unrecognised volume `id` is now a locked volume of `format` (the person said so): its row
    /// shows locked and the sheet asks for the secret.
    pub(super) fn become_locked(
        &mut self,
        id: SourceId,
        format: &'static str,
        unlocker: Arc<dyn LockedVolume>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.items.iter_mut().find(|source| source.id == id) else {
            return;
        };
        source.format = Some(SharedString::from(format));
        source.availability = Availability::Locked;
        self.locked.retain(|(have, _)| *have != id);
        self.locked.push((id, unlocker));
        cx.emit(SourcesEvent::Changed);
        // The windows that show the volume read "cannot read Unknown yet" until they are told it changed (as
        // `relock` does): they now show "is encrypted" with its Unlock… button.
        cx.emit(SourcesEvent::Replaced {
            old: vec![id],
            new: Some(id),
        });
        cx.notify();
        self.ask_unlock(id, cx);
    }

    /// Asks the password of the locked volume `id` (the sidebar's "Unlock…"). Nothing happens for
    /// a volume that is not locked.
    pub fn ask_unlock(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if !self.is_locked(id) {
            return;
        }
        let Some(source) = self.source(id) else {
            return;
        };
        if self.container_under_write(id) {
            // A read mount made now would read blocks the writer reuses.
            cx.emit(SourcesEvent::Notice {
                text: "Turn writing off for this disk\u{2019}s other volumes before unlocking this one."
                    .to_owned(),
                failed: true,
            });
            return;
        }
        let name = source.label.clone();
        let format = source.format.clone().unwrap_or_default();
        let hint = self
            .locked
            .iter()
            .find(|(have, _)| *have == id)
            .and_then(|(_, locked)| locked.hint())
            .filter(|hint| !hint.trim().is_empty())
            .map(SharedString::from);
        self.unlock_request = self.unlock_request.wrapping_add(1);
        self.volume_ask = Some(VolumeAsk {
            id,
            window: asking_window(cx),
            name,
            format,
            hint,
            failure: None,
            wrong: false,
            trying: false,
            write: false,
        });
        cx.notify();
    }

    /// The window `window`, whose history is `navigation`, now shows `here`. A question asked
    /// there about somewhere else goes, as by Cancel: neither the sheet nor the strip stays over
    /// other places, and a password still being tried is ignored when it comes back.
    pub fn window_moved(
        &mut self,
        window: Option<WindowId>,
        navigation: EntityId,
        here: &Location,
        cx: &mut Context<Self>,
    ) {
        let place = (here.source(), here.node());
        // Only a move counts: a question asked from elsewhere (the sidebar's "Unlock...") must
        // not go on the next unrelated change of the history.
        if self.window_places.insert(window, place) == Some(place) {
            return;
        }
        if self.volume_ask.as_ref().is_some_and(|ask| {
            ask.window.is_none_or(|asked| Some(asked) == window) && ask.id != here.source()
        }) {
            self.cancel_volume_ask(cx);
        }
        let before = self.password_asks.len();
        self.password_asks.retain(|ask| match &ask.then {
            ArchiveThen::Show {
                navigation: asked, ..
            } => asked.entity_id() != navigation || ask.from.is_none_or(|from| from == place),
            // An extract is a job, not a place: its question stays.
            ArchiveThen::Extract(_) => true,
        });
        if self.password_asks.len() != before {
            cx.notify();
        }
    }

    /// The window `window` is gone, and with it what only it asked.
    pub fn window_closed(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.window_places.remove(&Some(window));
        if self
            .volume_ask
            .as_ref()
            .is_some_and(|ask| ask.window == Some(window))
        {
            self.cancel_volume_ask(cx);
        }
        self.password_asks.retain(|ask| {
            !matches!(ask.then, ArchiveThen::Show { .. }) || ask.window != Some(window)
        });
        // An extract it asked for is still wanted: the other windows ask now.
        for ask in &mut self.password_asks {
            if ask.window == Some(window) {
                ask.window = None;
            }
        }
        cx.notify();
    }

    /// Drops the unlock question; a password still being tried is ignored when it comes back.
    pub fn cancel_volume_ask(&mut self, cx: &mut Context<Self>) {
        if self.volume_ask.take().is_some() {
            self.unlock_request = self.unlock_request.wrapping_add(1);
            cx.notify();
        }
    }

    /// Asks the password of the unlocked BitLocker volume `id` once more, to write to it.
    fn ask_write_password(&mut self, id: SourceId, cx: &mut Context<Self>) {
        let Some(name) = self.write_label(id) else {
            return;
        };
        let format = self
            .source(id)
            .and_then(|source| source.format.clone())
            .unwrap_or_default();
        self.unlock_request = self.unlock_request.wrapping_add(1);
        self.volume_ask = Some(VolumeAsk {
            id,
            window: asking_window(cx),
            name,
            format,
            failure: None,
            hint: None,
            wrong: false,
            trying: false,
            write: true,
        });
        cx.notify();
    }

    /// Tries the password the sheet collected on the volume it asked about. The key derivation
    /// runs on the background executor; a refused password asks again, a volume that opens
    /// replaces its locked row.
    pub fn submit_volume_password(&mut self, password: String, cx: &mut Context<Self>) {
        let Some(ask) = self.volume_ask.as_mut() else {
            return;
        };
        if ask.trying {
            return;
        }
        let id = ask.id;
        if ask.write {
            self.submit_write_password(id, password, cx);
            return;
        }
        let Some(locked) = self
            .locked
            .iter()
            .find(|(have, _)| *have == id)
            .map(|(_, locked)| Arc::clone(locked))
        else {
            self.volume_ask = None;
            cx.notify();
            return;
        };
        ask.trying = true;
        ask.wrong = false;
        ask.failure = None;
        // What the row said it was before unlocking names the container in messages.
        let container = match self
            .source(id)
            .and_then(|source| source.format.as_ref())
            .map(SharedString::as_str)
        {
            Some("BitLocker") => "BitLocker",
            Some("Core Storage") => "Core Storage",
            Some("VeraCrypt" | writing::VERACRYPT_SYSTEM) => "VeraCrypt",
            _ => "LUKS",
        };
        self.unlock_request = self.unlock_request.wrapping_add(1);
        let request = self.unlock_request;
        let fresh = self.fresh_mount(id);
        let helper = DeviceAccess::live_session(cx);
        let cache = Arc::clone(&self.cache);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (opened, used) = cx
                .background_executor()
                .spawn(async move {
                    // A volume locked again after writes is mounted afresh first.
                    let used = match fresh {
                        Some(fresh) => match writing::fresh_unlocker(&fresh, helper, &cache) {
                            Some(used) => used,
                            // The stale unlocker would serve blocks from before the writes.
                            None => {
                                return (
                                    Err(Error::Unsupported(
                                        "The disk could not be read again. Try once more.".into(),
                                    )),
                                    locked,
                                );
                            }
                        },
                        None => locked,
                    };
                    (
                        disk_atlas_lib::fs::probe::unlock(used.as_ref(), &password, container),
                        used,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                if this.unlock_request == request {
                    this.finish_unlock(id, opened, used, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// An unlocked volume that is a member of a set (LVM inside LUKS): the set is put together
    /// from the decrypted bytes and listed like any other, read-only.
    fn add_unlocked_member(
        &mut self,
        id: SourceId,
        member: Member,
        bytes: Arc<dyn BlockSource>,
        cx: &mut Context<Self>,
    ) {
        self.volume_ask = None;
        let place = self.source(id).and_then(|source| match source.kind {
            SourceKind::Volume {
                disk, start, len, ..
            } => Some((disk, start, len)),
            _ => None,
        });
        let Some((disk, start, len)) = place else {
            cx.notify();
            return;
        };
        let Some(path) = self.disk(disk).map(|disk| disk.path.clone()) else {
            cx.notify();
            return;
        };
        let bytes = cached(Arc::clone(&bytes), &self.cache, "volume").unwrap_or(bytes);
        self.locked.retain(|(have, _)| *have != id);
        self.stale_unlockers.remove(&id);
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            source.availability = Availability::Failed(sets::member_text(&member).into());
        }
        self.sealed.insert((path, start), len);
        self.members
            .entry(disk)
            .or_default()
            .push((member, bytes, start));
        cx.emit(SourcesEvent::Changed);
        cx.emit(SourcesEvent::Replaced {
            old: vec![id],
            new: Some(id),
        });
        self.reassemble(cx);
        cx.notify();
    }

    /// The unlocked volume `id` holds no files: its decrypted bytes are kept, so that it can be
    /// picked as the second device of another volume.
    fn add_unlocked_raw(
        &mut self,
        id: SourceId,
        data: Arc<dyn BlockSource>,
        journal: Option<[u8; 16]>,
        used: Arc<dyn LockedVolume>,
        cx: &mut Context<Self>,
    ) {
        self.volume_ask = None;
        self.locked.retain(|(have, _)| *have != id);
        self.stale_unlockers.remove(&id);
        self.unlocked_keep.retain(|(have, _)| *have != id);
        self.unlocked_keep.push((id, used));
        let through = cached(Arc::clone(&data), &self.cache, "volume").unwrap_or(data);
        self.raw.retain(|(have, _)| *have != id);
        self.raw.push((id, through));
        let Some(source) = self.items.iter_mut().find(|source| source.id == id) else {
            return;
        };
        let label = source.label.clone();
        let text = if let Some(uuid) = journal {
            source.availability = Availability::Failed(second_device::JOURNAL_DEVICE_TEXT.into());
            self.journal_devices.push((id, uuid));
            format!("\u{201c}{label}\u{201d} is unlocked: it is the journal of an ext volume.")
        } else {
            source.availability = Availability::Unsupported {
                format: "Unknown".into(),
            };
            format!(
                "\u{201c}{label}\u{201d} is unlocked. Disk Atlas does not recognise what is inside."
            )
        };
        cx.emit(SourcesEvent::Notice {
            text,
            failed: false,
        });
        cx.emit(SourcesEvent::Changed);
        cx.emit(SourcesEvent::Replaced {
            old: vec![id],
            new: Some(id),
        });
        cx.notify();
    }

    fn finish_unlock(
        &mut self,
        id: SourceId,
        opened: EngineResult<Unlocked>,
        used: Arc<dyn LockedVolume>,
        cx: &mut Context<Self>,
    ) {
        // An XFS volume with a realtime section: the same volume, and what picking its
        // realtime device will need.
        let realtime = match &opened {
            Ok(Unlocked::Realtime { data, bytes, .. }) => {
                let through = cached(Arc::clone(data), &self.cache, "volume");
                Some((through.unwrap_or_else(|_| Arc::clone(data)), *bytes))
            }
            _ => None,
        };
        match opened {
            Ok(Unlocked::Member(member, bytes)) => self.add_unlocked_member(id, *member, bytes, cx),
            Ok(Unlocked::Raw { data, journal }) => {
                self.add_unlocked_raw(id, data, journal, used, cx)
            }
            Ok(Unlocked::Volume(fs) | Unlocked::Realtime { fs, .. }) => {
                self.volume_ask = None;
                if self.locked.iter().any(|(have, _)| *have == id) {
                    self.locked.retain(|(have, _)| *have != id);
                    self.stale_unlockers.remove(&id);
                    self.unlocked_keep.retain(|(have, _)| *have != id);
                    self.unlocked_keep.push((id, used));
                }
                let merge_sidecars = cx
                    .try_global::<crate::state::settings::Settings>()
                    .is_none_or(|settings| settings.bool_of("merge_sidecars"));
                let trash = sidebar_trash(fs.as_ref());
                let info = fs.info();
                let (name, inside) = (info.name, info.format);
                if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
                    // Writing goes through the volume's own encryption: BitLocker for NTFS, FAT
                    // and exFAT inside it (BitLocker To Go holds FAT32 or exFAT), LUKS for every
                    // format with a writer, Core Storage for HFS+, APFS for itself.
                    if let Some(encryption) = source
                        .format
                        .as_ref()
                        .and_then(|format| writing::Encryption::of_container(format.as_str()))
                        && let Some(inside) = inside.and_then(|name| encryption.writes(name))
                    {
                        self.unlocked_encrypted.insert(id, (encryption, inside));
                    }
                    source.fs = if merge_sidecars {
                        SidecarFs::wrap(fs)
                    } else {
                        fs
                    };
                    source.availability = Availability::Browsable;
                    if !name.trim().is_empty() {
                        source.label = SharedString::from(name.trim().to_owned());
                    }
                }
                if !trash.is_empty() {
                    self.trash.push((id, trash));
                }
                if let Some((data, bytes)) = realtime {
                    let label = self.source(id).map(|source| source.label.clone());
                    let need = second_device::Need::Realtime { bytes };
                    self.need_device(id, Some(data), need, label.unwrap_or_default(), cx);
                }
                cx.emit(SourcesEvent::Changed);
                // The root of the unlocked volume is not the locked row's: a window showing the
                // row goes to the new root.
                cx.emit(SourcesEvent::Replaced {
                    old: vec![id],
                    new: Some(id),
                });
                cx.notify();
            }
            Err(Error::WrongPassword) => {
                if let Some(ask) = self.volume_ask.as_mut() {
                    ask.wrong = true;
                    ask.trying = false;
                }
                cx.notify();
            }
            Err(error) => {
                // The sheet stays and says why: another secret will not help, but the person
                // should read it where they typed.
                tracing::warn!(%error, "a volume could not be unlocked");
                if let Some(ask) = self.volume_ask.as_mut() {
                    ask.trying = false;
                    ask.failure = Some(SharedString::from(format!(
                        "{} could not be unlocked: {error}.",
                        ask.name
                    )));
                }
                cx.notify();
            }
        }
    }

    /// The name of the archive being opened for a window, while it opens.
    pub fn opening(&self) -> Option<&SharedString> {
        self.opening.as_ref()
    }

    /// Tries the password the strip of `window` collected.
    pub fn submit_archive_password(
        &mut self,
        window: WindowId,
        password: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ask) = self
            .archive_ask_at(window)
            .and_then(|at| self.password_asks.remove(at))
        else {
            return;
        };
        cx.notify();
        self.begin_archive(ask.path, ask.then, Some(password), cx);
    }

    /// Drops the question without opening the archive.
    pub fn cancel_archive_password(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.archive_request = self.archive_request.wrapping_add(1);
        if let Some(at) = self.archive_ask_at(window) {
            self.password_asks.remove(at);
            cx.notify();
        }
    }

    fn begin_archive(
        &mut self,
        path: PathBuf,
        then: ArchiveThen,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let for_window = matches!(then, ArchiveThen::Show { .. });
        // Only the latest open for a window counts: a newer one drops the older answer and
        // question. Extracts are not stale for that reason; each runs.
        let request = if for_window {
            self.archive_request = self.archive_request.wrapping_add(1);
            self.password_asks
                .retain(|ask| !matches!(ask.then, ArchiveThen::Show { .. }));
            self.archive_request
        } else {
            self.archive_request
        };
        if password.is_none()
            && let Some(id) = self.find_archive(&path)
        {
            self.touch_archive(id);
            self.arrived(id, &path, then, cx);
            return;
        }
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        if for_window {
            self.opening = Some(SharedString::from(name));
            cx.notify();
        }
        let cache_bytes = cache_budget(cx);
        let cache = Arc::clone(&self.archive_cache);
        let dir = crate::state::search::cache_sibling("archives");
        let tried = password.is_some();
        // Asked for from here; a question that comes back after the window moved is not put.
        let window = asking_window(cx);
        let from = match &then {
            ArchiveThen::Show { navigation, .. } => place_of(navigation, cx),
            ArchiveThen::Extract(_) => None,
        };
        let secret = Arc::new(Mutex::new(password));
        let background = (path.clone(), Arc::clone(&secret));
        cx.spawn(async move |this, cx| {
            let (file, secret) = background;
            let opened = cx
                .background_executor()
                .spawn_caught("archive open", async move {
                    open_archive_file(&file, dir, cache_bytes, &cache, secret)
                })
                .await
                .unwrap_or_else(|| Err(Error::unsupported("the archive reader stopped")));
            this.update(cx, |this, cx| {
                if for_window && this.archive_request != request {
                    return;
                }
                this.finish_archive(path, then, tried, (window, from), opened, cx);
            })
            .ok();
        })
        .detach();
    }

    fn finish_archive(
        &mut self,
        path: PathBuf,
        then: ArchiveThen,
        tried: bool,
        (window, from): (Option<WindowId>, Option<(SourceId, NodeId)>),
        opened: EngineResult<Arc<ArchiveFs>>,
        cx: &mut Context<Self>,
    ) {
        if matches!(then, ArchiveThen::Show { .. }) {
            self.opening = None;
            cx.notify();
        }
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        match opened {
            Ok(fs) => match then {
                ArchiveThen::Show { .. } => {
                    let id = match self.find_archive(&path) {
                        Some(existing) => existing,
                        None => self.add_archive(path.clone(), &name, fs, cx),
                    };
                    self.touch_archive(id);
                    self.arrived(id, &path, then, cx);
                }
                ArchiveThen::Extract(request) => {
                    let fs: Arc<dyn FileSystem> = match self.find_archive(&path) {
                        Some(id) => self.source(id).map_or(fs, |source| source.fs.clone()),
                        None => fs,
                    };
                    start_extract(&path, fs, &request, cx);
                }
            },
            Err(Error::PasswordRequired | Error::WrongPassword) => {
                // The window left while the archive was being opened: nothing to ask there.
                if let ArchiveThen::Show { navigation, .. } = &then
                    && from.is_some_and(|from| place_of(navigation, cx) != Some(from))
                {
                    return;
                }
                self.password_asks.push_back(PasswordAsk {
                    path,
                    then,
                    wrong: tried,
                    window,
                    from,
                });
                cx.notify();
            }
            Err(error) => cx.emit(SourcesEvent::Notice {
                text: open_failure_text(&name, &error),
                failed: true,
            }),
        }
    }

    /// The archive `id` is open: show it, or start the extract.
    fn arrived(&mut self, id: SourceId, path: &Path, then: ArchiveThen, cx: &mut Context<Self>) {
        match then {
            ArchiveThen::Show { outer, navigation } => {
                self.opening = None;
                cx.notify();
                self.show_archive(id, outer, &navigation, cx);
            }
            ArchiveThen::Extract(request) => {
                if let Some(fs) = self.source(id).map(|source| source.fs.clone()) {
                    start_extract(path, fs, &request, cx);
                }
            }
        }
    }

    fn find_archive(&self, path: &Path) -> Option<SourceId> {
        self.items.iter().find_map(|source| match &source.kind {
            SourceKind::Archive { path: have } if have == path => Some(source.id),
            _ => None,
        })
    }

    fn touch_archive(&mut self, id: SourceId) {
        self.archive_clock = self.archive_clock.saturating_add(1);
        let clock = self.archive_clock;
        if let Some(entry) = self.archives.iter_mut().find(|(have, _)| *have == id) {
            entry.1 = clock;
        }
    }

    fn show_archive(
        &mut self,
        id: SourceId,
        outer: Location,
        navigation: &WeakEntity<Navigation>,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.source(id) else {
            return;
        };
        let to = Location::archive_root(source, outer);
        navigation
            .update(cx, |navigation, cx| navigation.navigate(to, cx))
            .ok();
    }

    /// Adds an opened archive as a source, closing the least recently used one first when 8 are
    /// open.
    fn add_archive(
        &mut self,
        path: PathBuf,
        name: &str,
        fs: Arc<ArchiveFs>,
        cx: &mut Context<Self>,
    ) -> SourceId {
        let shown: Vec<SourceId> = self
            .navigations
            .iter()
            .filter_map(WeakEntity::upgrade)
            .filter_map(|navigation| navigation.read(cx).current().map(Location::source))
            .collect();
        if let Some(evicted) = eviction_choice(&self.archives, &shown) {
            self.archives.retain(|(id, _)| *id != evicted);
            self.items.retain(|source| source.id != evicted);
        }
        let id = self.next_source_id();
        let format = fs.format().name();
        self.items.push(Source {
            id,
            group: SourceGroup::Archives,
            label: SharedString::from(name.to_owned()),
            format: Some(SharedString::from(format)),
            fs,
            kind: SourceKind::Archive { path },
            availability: Availability::Browsable,
            system: None,
            role: None,
            snapshot: None,
        });
        self.archives.push((id, self.archive_clock));
        cx.emit(SourcesEvent::Changed);
        cx.notify();
        id
    }

    fn next_source_id(&mut self) -> SourceId {
        let id = SourceId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Adds a disk and its sources and tells observers, one notify for the whole disk. A disk
    /// already listed (the same image opened twice while the first was still being read) is not
    /// added again. Returns the first source of the disk, new or existing.
    fn add_disk(&mut self, prepared: PreparedDisk, cx: &mut Context<Self>) -> Option<SourceId> {
        let first = self.add_disk_as(prepared, None, cx);
        self.reassemble(cx);
        first
    }

    /// [`Sources::add_disk`] without looking at the sets again, for a disk that is itself a set.
    fn add_disk_as(
        &mut self,
        prepared: PreparedDisk,
        set: Option<sets::DiskSet>,
        cx: &mut Context<Self>,
    ) -> Option<SourceId> {
        let PreparedDisk {
            found,
            scheme,
            volumes,
            whole,
            members,
        } = prepared;
        if let Some(existing) = self
            .disks
            .iter()
            .find(|disk| disk.group == found.group && disk.path == found.path)
        {
            return existing.first_source();
        }

        let disk = DiskId(self.next_disk);
        self.next_disk = self.next_disk.saturating_add(1);
        let label = SharedString::from(found.label);

        // The setting is read when the disk is added: a change applies to disks opened after it.
        let merge_sidecars = cx
            .try_global::<crate::state::settings::Settings>()
            .is_none_or(|settings| settings.bool_of("merge_sidecars"));
        let unallocated = scheme.map_or(0, |_| {
            let parts: Vec<(u64, u64)> = volumes
                .iter()
                .map(|volume| (volume.plan.start, volume.plan.len))
                .collect();
            unallocated(&parts, found.size)
        });
        let mut volume_ids = Vec::with_capacity(volumes.len());
        for PreparedVolume {
            plan,
            fs,
            availability,
            trash,
            role,
            locked,
            through,
            need,
            journal_of,
        } in volumes
        {
            let id = self.next_source_id();
            volume_ids.push(id);
            if let Some(unlocker) = locked {
                self.locked.push((id, unlocker));
            }
            if let Some(through) = through {
                self.through.push((id, through));
            }
            if !trash.is_empty() {
                self.trash.push((id, trash));
            }
            if let Some(need) = need {
                self.need_device(id, None, need, plan.label.clone().into(), cx);
            }
            if let Some(uuid) = journal_of {
                self.journal_devices.push((id, uuid));
            }
            self.items.push(Source {
                id,
                group: found.group,
                fs: fs.map_or_else(
                    || Unavailable::arc(&plan.label),
                    |fs| {
                        if merge_sidecars {
                            SidecarFs::wrap(fs)
                        } else {
                            fs
                        }
                    },
                ),
                label: SharedString::from(plan.label),
                format: Some(SharedString::from(plan.format)),
                kind: SourceKind::Volume {
                    disk,
                    start: plan.start,
                    len: plan.len,
                },
                availability,
                system: plan.system,
                role,
                snapshot: None,
            });
        }
        let whole = whole.map(|availability| {
            let id = self.next_source_id();
            self.items.push(Source {
                id,
                group: found.group,
                label: label.clone(),
                format: None,
                fs: Unavailable::arc(&label),
                kind: SourceKind::WholeDisk { disk },
                availability,
                system: None,
                role: None,
                snapshot: None,
            });
            id
        });
        self.disks.push(Disk {
            id: disk,
            group: found.group,
            label,
            path: found.path,
            size: found.size,
            removable: found.removable,
            bus: found.bus,
            optical: found.optical,
            burner: found.burner,
            media_present: found.media_present,
            scheme,
            volumes: volume_ids,
            unallocated,
            whole,
            portable: None,
            set,
            in_place: found.in_place,
        });
        if !members.is_empty() {
            self.members.insert(disk, members);
        }
        let first = self.disks.last().and_then(Disk::first_source);
        let listed = self
            .disks
            .last()
            .map(|disk| disk.volumes.clone())
            .unwrap_or_default();
        self.list_snapshots(&listed, cx);
        cx.emit(SourcesEvent::Changed);
        cx.notify();
        first
    }

    /// Appends the roots not already present, then tells observers.
    fn add_roots(&mut self, roots: Vec<Probed>, cx: &mut Context<Self>) {
        let before = self.items.len();
        for root in roots {
            if self.paths.contains(&root.path) {
                continue;
            }
            let id = self.next_source_id();
            let letterless = root.path.to_string_lossy().starts_with(r"\\?\Volume{");
            self.host_roots.push((id, root.path.clone()));
            self.paths.push(root.path);
            self.items.push(Source {
                id,
                group: SourceGroup::ThisComputer,
                label: SharedString::from(root.label),
                format: None,
                fs: root.fs,
                kind: SourceKind::Host,
                availability: Availability::Browsable,
                system: letterless.then_some(SystemKind::NoLetter),
                role: None,
                snapshot: None,
            });
        }
        if self.items.len() != before {
            cx.emit(SourcesEvent::Changed);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unc_path_is_a_share_however_it_is_spelled() {
        for share in [r"\\server\share", r"\\?\UNC\server\share", r"\\?\unc\s\x"] {
            assert!(is_unc(Path::new(share)), "{share}");
        }
        for local in [
            r"C:\Users",
            r"\\?\C:\Users",
            r"\\.\PhysicalDrive0",
            "/home/a",
            r"\\?\é",
        ] {
            assert!(!is_unc(Path::new(local)), "{local}");
        }
    }

    #[test]
    fn home_on_a_local_drive_is_local_and_a_folder_on_a_share_is_not() {
        let remote = [PathBuf::from(if cfg!(windows) {
            r"Z:\"
        } else {
            "/mnt/share"
        })];
        let (home, on_share, lookalike) = if cfg!(windows) {
            (r"C:\Users\someone", r"Z:\Users\someone", r"C:\Z")
        } else {
            ("/home/someone", "/mnt/share/someone", "/mnt/shared")
        };
        assert!(on_local_drive(Path::new(home), &remote));
        assert!(!on_local_drive(Path::new(on_share), &remote));
        assert!(!on_local_drive(&remote[0], &remote));
        assert!(on_local_drive(Path::new(lookalike), &remote));
    }

    fn ios(udid: &str, state: IosState) -> IosDevice {
        IosDevice {
            udid: udid.to_owned(),
            name: "Phone".to_owned(),
            model: None,
            state,
            capacity: None,
            free: None,
        }
    }

    #[test]
    fn ios_diff_finds_plugs_unplugs_and_unlocks() {
        let known = [ios("a", IosState::Locked), ios("b", IosState::Ready)];
        let now = [ios("a", IosState::Ready), ios("c", IosState::Locked)];
        let diff = diff_ios(&known, &now);
        assert_eq!(diff.removed, vec!["b".to_owned()]);
        assert_eq!(diff.added, vec!["c".to_owned()]);
        assert_eq!(diff.changed, vec!["a".to_owned()]);
        assert_eq!(diff_ios(&now, &now), PortableDiff::default());
    }

    #[test]
    fn ios_wait_text_says_what_to_do() {
        let (title, detail) = ios_wait_text(IosState::Locked, "Ann's iPhone");
        assert_eq!(title, "Unlock Ann's iPhone");
        assert!(detail.contains("unlocked"));
        for state in [IosState::TrustRequired, IosState::NotPaired] {
            let (title, detail) = ios_wait_text(state, "X");
            assert_eq!(title, "Trust this computer on X");
            assert!(detail.starts_with("Unlock it and tap Trust"));
        }
    }

    #[test]
    fn an_apple_wpd_interface_is_the_one_ready_iphone() {
        // As Windows 11 lists an iPhone 12 over USB: the WPD id is the interface, no serial.
        let wpd = r"\\?\usb#vid_05ac&pid_12a8&mi_00#7&64e2e35&1&0000#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
        let udid = "00008101-00115C6801E0001E";
        assert!(wpd_twin(wpd, &[udid], 1));
        // Two Apple devices or two iPhones: only a serial match counts.
        assert!(!wpd_twin(wpd, &[udid], 2));
        assert!(!wpd_twin(wpd, &[udid, "00008030-001A35E22E88802E"], 1));
        // No ready iPhone, or not an Apple device.
        assert!(!wpd_twin(wpd, &[], 1));
        assert!(!wpd_twin(r"\\?\usb#vid_04e8&pid_6860#r58m#{x}", &[udid], 1));
    }

    #[test]
    fn same_iphone_matches_the_serial_in_a_pnp_id() {
        let pnp = r"\\?\usb#vid_05ac&pid_12a8#00008030001a35e22e88802e#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
        assert!(same_iphone(pnp, "00008030-001A35E22E88802E"));
        let old = "0123456789abcdef0123456789abcdef01234567";
        assert!(same_iphone(&format!(r"\\?\usb#vid_05ac#{old}#{{x}}"), old));
        assert!(!same_iphone(
            pnp,
            "0123456789abcdef0123456789abcdef01234567"
        ));
        assert!(!same_iphone("abc", "abc"));
    }

    fn device(id: &str, storages: &[&str]) -> (String, Vec<String>) {
        (
            id.to_owned(),
            storages.iter().map(|s| (*s).to_owned()).collect(),
        )
    }

    #[test]
    fn portable_diff_finds_plugs_unplugs_and_unlocks() {
        let known = [
            device("a", &[]),
            device("b", &["s1", "s2"]),
            device("c", &["x"]),
        ];
        let now = [
            device("a", &["s1"]),
            device("b", &["s2", "s1"]),
            device("d", &[]),
        ];
        let diff = diff_portable(&known, &now);
        assert_eq!(diff.removed, vec!["c".to_owned()]);
        assert_eq!(diff.added, vec!["d".to_owned()]);
        assert_eq!(diff.changed, vec!["a".to_owned()]);
        assert_eq!(diff_portable(&now, &now), PortableDiff::default());
        assert_eq!(portable_format(PortableKind::Camera), "PTP");
        assert_eq!(portable_format(PortableKind::Phone), "MTP");
    }

    #[test]
    fn spool_sweep_removes_only_matching_files() {
        let dir = std::env::temp_dir().join(format!("atlas-sweep-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "atlas-wpd-1-0.bin",
            "atlas-wpd-2-1.bin",
            "atlas-ios-3-2.bin",
            "keep.bin",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        sweep_spool(&dir, "atlas-wpd-");
        sweep_spool(&dir, crate::platform::ios::SPOOL_PREFIX);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(left, vec!["keep.bin".to_owned()]);
    }

    fn key(path: &str, size: u64, media_present: bool) -> DeviceKey {
        DeviceKey {
            path: PathBuf::from(path),
            size,
            media_present,
        }
    }

    #[test]
    fn eject_is_offered_for_removable_optical_and_usb_disks_only() {
        let g = SourceGroup::Disks;
        assert!(can_eject(g, true, false, Bus::Sata));
        assert!(can_eject(g, false, true, Bus::Sata));
        assert!(can_eject(g, false, false, Bus::Usb));
        assert!(can_eject(g, false, false, Bus::Sd));
        assert!(!can_eject(g, false, false, Bus::Nvme));
        assert!(!can_eject(SourceGroup::DiskImages, true, false, Bus::Usb));
    }

    #[test]
    fn the_poll_ignores_an_ejected_disk_until_its_media_changes_or_time_passes() {
        let start = Instant::now();
        let ejected = [Ejected {
            path: PathBuf::from("d1"),
            media_present: true,
            at: start,
        }];
        let soon = start + Duration::from_secs(2);
        assert!(is_quiet(&ejected, Path::new("d1"), true, soon));
        assert!(!is_quiet(&ejected, Path::new("d1"), false, soon));
        assert!(!is_quiet(&ejected, Path::new("d2"), true, soon));
        assert!(!is_quiet(
            &ejected,
            Path::new("d1"),
            true,
            start + EJECT_QUIET
        ));
    }

    #[test]
    fn eject_errors_name_who_holds_the_disk() {
        let busy = |holders: &[&str]| Error::InUse {
            holders: holders.iter().map(|name| (*name).to_owned()).collect(),
        };
        assert_eq!(
            eject_error_text("Stick", &busy(&["a.exe", "b.exe"])),
            "Stick is in use by a.exe, b.exe. Close them and try again."
        );
        assert_eq!(
            eject_error_text("Stick", &busy(&[])),
            "Stick is in use by another program."
        );
        assert!(
            eject_error_text("Stick", &Error::unsupported("x"))
                .starts_with("Could not eject Stick: ")
        );
    }

    #[test]
    fn diff_finds_a_plugged_in_and_an_unplugged_disk() {
        let known = [key("d1", 10, true), key("d2", 20, true)];
        let now = [key("d2", 20, true), key("d3", 30, true)];
        let diff = diff_devices(&known, &now);
        assert_eq!(diff.added, [PathBuf::from("d3")]);
        assert_eq!(diff.removed, [PathBuf::from("d1")]);
        assert!(diff.changed.is_empty());
    }

    #[test]
    fn diff_sees_a_disc_inserted_and_leaves_the_rest_alone() {
        let known = [key("cd0", 0, false), key("d1", 10, true)];
        let now = [key("cd0", 700 << 20, true), key("d1", 10, true)];
        let diff = diff_devices(&known, &now);
        assert_eq!(diff.changed, [PathBuf::from("cd0")]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert_eq!(diff_devices(&now, &now), DeviceDiff::default());
    }

    #[test]
    fn the_helpers_list_is_matched_by_exact_device_path() {
        let device = |path: &str| Device {
            path: path.to_owned(),
            model: None,
            size: 1,
            sector_size: 512,
            removable: false,
        };
        let list = [device(r"\.PhysicalDrive1"), device(r"\.PhysicalDrive10")];
        let found = find_device(&list, Path::new(r"\.PhysicalDrive1"));
        assert_eq!(found.map(|d| d.path.as_str()), Some(r"\.PhysicalDrive1"));
        assert!(find_device(&list, Path::new(r"\.PhysicalDrive2")).is_none());
    }
    use disk_atlas_lib::io::block::MemSource;
    use disk_atlas_lib::partition::Guid;

    const SS: usize = 512;
    const HFS_PLUS_AT: usize = 1024;

    /// CRC-32 (IEEE), the checksum GPT headers and entry arrays carry.
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = 0u32.wrapping_sub(crc & 1);
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    /// One GPT entry: type, first and last sector (inclusive), name.
    struct Entry {
        type_guid: Guid,
        first: u64,
        last: u64,
        name: &'static str,
    }

    /// A disk of `total_sectors` 512-byte sectors with a primary and a backup GPT.
    fn gpt_disk(total_sectors: usize, entries: &[Entry]) -> Vec<u8> {
        const COUNT: usize = 128;
        let mut disk = vec![0u8; SS * total_sectors];
        let mut array = vec![0u8; COUNT * 128];
        for (i, entry) in entries.iter().enumerate() {
            let e = &mut array[i * 128..(i + 1) * 128];
            e[..16].copy_from_slice(&entry.type_guid.0);
            e[16..32].copy_from_slice(&[i as u8 + 1; 16]);
            e[32..40].copy_from_slice(&entry.first.to_le_bytes());
            e[40..48].copy_from_slice(&entry.last.to_le_bytes());
            for (j, unit) in entry.name.encode_utf16().enumerate() {
                e[56 + j * 2..58 + j * 2].copy_from_slice(&unit.to_le_bytes());
            }
        }
        let array_sectors = array.len().div_ceil(SS);
        let last_lba = total_sectors - 1;
        let backup_array_lba = last_lba - array_sectors;
        let array_crc = crc32(&array);
        let header = |my: usize, alt: usize, entries_lba: usize| {
            let mut h = vec![0u8; 92];
            h[..8].copy_from_slice(b"EFI PART");
            h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
            h[12..16].copy_from_slice(&92u32.to_le_bytes());
            h[24..32].copy_from_slice(&(my as u64).to_le_bytes());
            h[32..40].copy_from_slice(&(alt as u64).to_le_bytes());
            h[40..48].copy_from_slice(&((2 + array_sectors) as u64).to_le_bytes());
            h[48..56].copy_from_slice(&((backup_array_lba - 1) as u64).to_le_bytes());
            h[56..72].copy_from_slice(&[0xD1; 16]);
            h[72..80].copy_from_slice(&(entries_lba as u64).to_le_bytes());
            h[80..84].copy_from_slice(&(COUNT as u32).to_le_bytes());
            h[84..88].copy_from_slice(&128u32.to_le_bytes());
            h[88..92].copy_from_slice(&array_crc.to_le_bytes());
            let crc = crc32(&h);
            h[16..20].copy_from_slice(&crc.to_le_bytes());
            h
        };
        let primary = header(1, last_lba, 2);
        disk[SS..SS + 92].copy_from_slice(&primary);
        disk[2 * SS..2 * SS + array.len()].copy_from_slice(&array);
        let backup = header(last_lba, 1, backup_array_lba);
        disk[last_lba * SS..last_lba * SS + 92].copy_from_slice(&backup);
        disk[backup_array_lba * SS..backup_array_lba * SS + array.len()].copy_from_slice(&array);
        disk
    }

    /// Writes an HFS+ volume header signature at the start of the volume at `volume_start`.
    fn put_hfs_plus(disk: &mut [u8], volume_start: usize) {
        let at = volume_start + HFS_PLUS_AT;
        disk[at..at + 2].copy_from_slice(b"H+");
        disk[at + 2..at + 4].copy_from_slice(&4u16.to_be_bytes());
    }

    fn mem(bytes: Vec<u8>) -> Arc<dyn BlockSource> {
        Arc::new(MemSource::new(bytes))
    }

    fn entry(type_guid: Guid, first: u64, last: u64, name: &'static str) -> Entry {
        Entry {
            type_guid,
            first,
            last,
            name,
        }
    }

    #[test]
    fn gpt_volumes_get_names_and_formats() {
        let mut disk = gpt_disk(
            4096,
            &[
                entry(Guid::HFS_PLUS, 64, 999, "Macintosh HD"),
                entry(Guid::EFI_SYSTEM, 1000, 1999, ""),
            ],
        );
        put_hfs_plus(&mut disk, 64 * SS);
        let layout = lay_out(&mem(disk), "Samsung T7", true);
        assert_eq!(layout.scheme, Some(Scheme::Gpt));
        assert_eq!(layout.failure, None);
        assert_eq!(
            layout.volumes,
            vec![
                VolumePlan {
                    label: "Macintosh HD".into(),
                    start: 64 * 512,
                    len: 936 * 512,
                    format: "HFS+",
                    content: Content::HfsPlus,
                    system: None,
                    member: None,
                },
                // No name in the map: a system partition takes its kind's name. All zeros: Empty.
                VolumePlan {
                    label: "EFI System".into(),
                    start: 1000 * 512,
                    len: 1000 * 512,
                    format: "Empty",
                    content: Content::Empty,
                    system: Some(SystemKind::Efi),
                    member: None,
                },
            ]
        );
    }

    /// A GPT type GUID from its text form: the first three fields are stored little-endian.
    fn guid(text: &str) -> Guid {
        let hex: Vec<u8> = text
            .replace('-', "")
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&[hex[3], hex[2], hex[1], hex[0]]);
        bytes[4..6].copy_from_slice(&[hex[5], hex[4]]);
        bytes[6..8].copy_from_slice(&[hex[7], hex[6]]);
        bytes[8..].copy_from_slice(&hex[8..]);
        Guid(bytes)
    }

    #[test]
    fn system_partitions_are_recognised_by_type() {
        let disk = gpt_disk(
            8192,
            &[
                entry(guid("E3C9E316-0B5C-4DB8-817D-F92DF00215AE"), 64, 99, ""),
                entry(
                    guid("21686148-6449-6E6F-744E-656564454649"),
                    100,
                    199,
                    "boot",
                ),
                entry(
                    guid("426F6F74-0000-11AA-AA11-00306543ECAC"),
                    200,
                    299,
                    "Recovery HD",
                ),
                entry(Guid::LINUX_DATA, 300, 999, "Data"),
            ],
        );
        let layout = lay_out(&mem(disk), "disk", true);
        let kinds: Vec<_> = layout.volumes.iter().map(|v| v.system).collect();
        assert_eq!(
            kinds,
            [
                Some(SystemKind::MicrosoftReserved),
                Some(SystemKind::BiosBoot),
                Some(SystemKind::AppleBoot),
                None
            ]
        );
        assert_eq!(layout.volumes[0].label, "Microsoft Reserved");
        assert_eq!(layout.volumes[1].label, "boot");
    }

    #[test]
    fn names_below_finds_the_path_from_a_drive_to_a_folder() {
        let names = |a: &str, b: &str| names_below(Path::new(a), Path::new(b));
        if cfg!(windows) {
            let julian = vec!["Users".to_owned(), "someone".to_owned()];
            assert_eq!(names(r"C:\", r"C:\Users\someone"), Some(julian.clone()));
            assert_eq!(
                names(r"c:\", r"C:\users\someone"),
                Some(vec!["users".to_owned(), "someone".to_owned()])
            );
            assert_eq!(names(r"D:\", r"C:\Users\someone"), None);
            assert_eq!(names(r"C:\Users\some", r"C:\Users\someone"), None);
            assert_eq!(names(r"C:\", r"C:\"), None);
        } else {
            assert_eq!(
                names("/", "/home/julian"),
                Some(vec!["home".to_owned(), "julian".to_owned()])
            );
            assert_eq!(names("/home/jul", "/home/julian"), None);
            assert_eq!(names("/mnt/a", "/home/julian"), None);
            assert_eq!(names("/", "/"), None);
        }
    }

    #[test]
    fn host_roots_match_without_their_trailing_slash() {
        assert_eq!(trim_root(Path::new("C:\\")), "C:");
        assert_eq!(trim_root(Path::new("C:")), "C:");
    }

    #[test]
    fn a_partition_with_unrecognised_bytes_is_unknown() {
        let mut disk = gpt_disk(
            4096,
            &[
                entry(Guid::LINUX_DATA, 64, 999, "Data"),
                entry(Guid::LINUX_DATA, 1000, 1999, "More"),
            ],
        );
        disk[64 * SS + 5] = 0x42;
        let layout = lay_out(&mem(disk), "disk", true);
        let formats: Vec<_> = layout.volumes.iter().map(|v| v.format).collect();
        assert_eq!(formats, ["Unknown", "Empty"]);
    }

    /// An Apple partition map with the map itself, a data partition and free space.
    fn apm_disk() -> Vec<u8> {
        let mut disk = vec![0u8; 1 << 20];
        disk[..2].copy_from_slice(b"ER");
        disk[2..4].copy_from_slice(&512u16.to_be_bytes());
        let entries: [(&str, &str, u32, u32); 3] = [
            ("Apple", "Apple_partition_map", 1, 63),
            ("Macintosh HD", "Apple_HFS", 64, 100),
            ("", "Apple_Free", 164, 200),
        ];
        for (i, (name, kind, start, len)) in entries.iter().enumerate() {
            let at = SS * (i + 1);
            let e = &mut disk[at..at + 80];
            e[..2].copy_from_slice(b"PM");
            e[4..8].copy_from_slice(&3u32.to_be_bytes());
            e[8..12].copy_from_slice(&start.to_be_bytes());
            e[12..16].copy_from_slice(&len.to_be_bytes());
            e[16..16 + name.len()].copy_from_slice(name.as_bytes());
            e[48..48 + kind.len()].copy_from_slice(kind.as_bytes());
        }
        put_hfs_plus(&mut disk, 64 * SS);
        disk
    }

    #[test]
    fn apm_not_data_partitions_are_skipped() {
        let layout = lay_out(&mem(apm_disk()), "Old disk", true);
        assert_eq!(layout.scheme, Some(Scheme::Apm));
        assert_eq!(layout.failure, None);
        assert_eq!(
            layout.volumes,
            vec![VolumePlan {
                label: "Macintosh HD".into(),
                start: 64 * 512,
                len: 100 * 512,
                format: "HFS+",
                content: Content::HfsPlus,
                system: None,
                member: None,
            }]
        );
    }

    #[test]
    fn a_bare_volume_is_one_volume_named_for_the_disk() {
        let mut bytes = vec![0u8; 1 << 20];
        put_hfs_plus(&mut bytes, 0);
        let layout = lay_out(&mem(bytes), "floppy.img", true);
        assert_eq!(layout.scheme, None);
        assert_eq!(layout.failure, None);
        assert_eq!(
            layout.volumes,
            vec![VolumePlan {
                label: "floppy.img".into(),
                start: 0,
                len: 1 << 20,
                format: "HFS+",
                content: Content::HfsPlus,
                system: None,
                member: None,
            }]
        );
    }

    #[test]
    fn a_damaged_partition_map_fails_the_disk() {
        let mut disk = gpt_disk(2048, &[entry(Guid::HFS_PLUS, 64, 999, "Macintosh HD")]);
        // Spoil both headers' CRCs.
        disk[SS + 48] ^= 0xFF;
        disk[2047 * SS + 48] ^= 0xFF;
        let layout = lay_out(&mem(disk), "Samsung T7", true);
        assert!(layout.volumes.is_empty());
        assert_eq!(layout.scheme, None);
        let Some(Availability::Failed(text)) = layout.failure else {
            panic!("expected a failure, got {:?}", layout.failure);
        };
        assert!(
            text.starts_with("This disk's partition map could not be read ("),
            "{text}"
        );
        assert!(text.ends_with(")."), "{text}");
    }

    fn found(group: SourceGroup) -> Found {
        Found::plain(group, "Test".into(), PathBuf::from("test"), 1 << 20)
    }

    #[test]
    fn disambiguated_label_is_quiet_unless_shared() {
        let drive = Path::new(r"\\.\PhysicalDrive1");
        assert_eq!(disambiguated_label("Lexar", false, &[], drive), "Lexar");
        let roots = vec!["D:".to_owned(), "E:".to_owned()];
        assert_eq!(
            disambiguated_label("Lexar", true, &roots, drive),
            "Lexar \u{00b7} D:, E:"
        );
        assert_eq!(
            disambiguated_label("Lexar", true, &[], drive),
            "Lexar \u{00b7} Disk 1"
        );
        assert_eq!(
            disambiguated_label("Lexar", true, &[], Path::new(r"\\.\PhysicalDrive0")),
            "Lexar \u{00b7} Disk 0"
        );
    }

    #[test]
    fn a_volume_matches_its_drive_by_letter_or_guid_path_in_any_case_and_slash() {
        let through = Through {
            guid_path: PathBuf::from("//?/Volume{a}/"),
            mounts: vec![PathBuf::from("X:/"), PathBuf::from("Y:/mnt")],
        };
        assert!(same_volume_root(Path::new("x:"), &through));
        assert!(same_volume_root(Path::new("X:/"), &through));
        assert!(same_volume_root(Path::new("//?/volume{A}"), &through));
        assert!(!same_volume_root(Path::new("C:/"), &through));
        assert!(!same_volume_root(Path::new("Y:/"), &through));
    }

    /// Y5 D1: a password question goes when the window that asked leaves what it asked about:
    /// the volume for the sheet, the folder the archive was opened from for the strip. Another
    /// window's moves leave both alone, and closing the window drops them.
    #[gpui::test]
    fn a_password_question_goes_with_the_window_that_asked(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let dir = std::env::temp_dir().join(format!("disk-atlas-d1-ask-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let sources = cx.new(Sources::new);
        let navigation = cx.new(|_| Navigation::new());
        let transfers = cx.new(|_| Transfers::new());
        sources.update(cx, |sources, cx| {
            let host = sources.add_host_drive_for_test(dir.clone(), cx).unwrap();
            let outer = Location::root(sources.source(host).unwrap());
            let fs = Arc::clone(outer.fs());
            let sub = fs.lookup(fs.root(), "sub").unwrap().unwrap();
            let elsewhere = outer.child(sub, "sub");
            let locked = sources.next_source_id();
            let mut volume = sources.source(host).unwrap().clone();
            volume.id = locked;
            let there = Location::root(&volume);
            let (mine, other) = (WindowId::from(1), WindowId::from(2));
            let unknown = EntityId::from(u64::MAX);
            let ask = |sources: &mut Sources| {
                sources.password_asks.clear();
                sources.password_asks.push_back(PasswordAsk {
                    path: dir.join("secret.zip"),
                    then: ArchiveThen::Show {
                        outer: outer.clone(),
                        navigation: navigation.downgrade(),
                    },
                    wrong: false,
                    window: Some(mine),
                    from: Some((outer.source(), outer.node())),
                });
                sources.volume_ask = Some(VolumeAsk {
                    id: locked,
                    window: Some(mine),
                    name: "Partition 1".into(),
                    format: "BitLocker".into(),
                    hint: None,
                    failure: None,
                    wrong: false,
                    trying: true,
                    write: false,
                });
            };
            ask(sources);
            let request = sources.unlock_request;

            // Another window moves: neither question is its business.
            sources.window_moved(Some(other), unknown, &elsewhere, cx);
            assert!(sources.volume_question().is_some());
            assert!(sources.archive_question(mine).is_some());
            assert!(
                sources.archive_question(other).is_none(),
                "not its question"
            );

            // The asking window is on the volume (a click goes there and asks at once).
            sources.window_moved(Some(mine), unknown, &there, cx);
            assert_eq!(
                sources.volume_question().and_then(|ask| ask.source),
                Some(locked)
            );
            assert_eq!(sources.unlock_request, request);

            // It leaves: the sheet's question for the volume, the strip's for the folder.
            sources.window_moved(Some(mine), navigation.entity_id(), &outer, cx);
            assert!(sources.volume_question().is_none());
            assert_ne!(
                sources.unlock_request, request,
                "a try in flight is ignored"
            );
            assert!(
                sources.archive_question(mine).is_some(),
                "still in its folder"
            );
            sources.window_moved(Some(mine), navigation.entity_id(), &elsewhere, cx);
            assert!(sources.archive_question(mine).is_none());

            // Asked from elsewhere, and the history only notifies: nothing moved.
            ask(sources);
            sources.window_moved(Some(mine), navigation.entity_id(), &elsewhere, cx);
            assert!(sources.volume_question().is_some());
            assert!(sources.archive_question(mine).is_some());

            sources.password_asks.push_back(PasswordAsk {
                path: dir.join("other.zip"),
                then: ArchiveThen::Extract(ExtractRequest {
                    mode: ExtractMode::Folder,
                    dest: dir.clone(),
                    transfers: transfers.clone(),
                    origin: None,
                }),
                wrong: false,
                window: Some(mine),
                from: None,
            });
            sources.window_closed(mine, cx);
            assert!(sources.volume_question().is_none());
            // The archive opened as a folder is dropped with its window; the extract asks on.
            assert_eq!(
                sources.archive_question(other).map(|ask| ask.name),
                Some("other.zip".into())
            );
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn a_volume_row_is_answered_by_the_host_source_of_its_drive(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let dir = std::env::temp_dir().join(format!("disk-atlas-v1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sources = cx.new(Sources::new);
        sources.update(cx, |sources, cx| {
            let drive = sources.add_host_drive_for_test(dir.clone(), cx).unwrap();
            let same = sources.next_source_id();
            let other = sources.next_source_id();
            let through = |mount: PathBuf| Through {
                guid_path: PathBuf::from("//?/Volume{a}/"),
                mounts: vec![mount],
            };
            sources
                .through
                .push((same, through(PathBuf::from(format!("{}/", dir.display())))));
            sources
                .through
                .push((other, through(PathBuf::from("/nowhere"))));
            assert_eq!(sources.same_volume_drive(same), Some(drive));
            // The whole volume: no folder names below the drive.
            assert_eq!(sources.covering_drive(same), Some((drive, Vec::new())));
            assert_eq!(sources.same_volume_drive(other), None);
            assert_eq!(sources.covering_drive(other), None);
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn two_disks_with_equal_models_stay_two(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let sources = cx.new(Sources::new);
        for n in 0..2 {
            sources.update(cx, |sources, cx| {
                let mut f = found(SourceGroup::Disks);
                f.label = "Lexar SSD".into();
                f.path = PathBuf::from(format!(r"\\.\PhysicalDrive{n}"));
                sources.add_disk(
                    PreparedDisk {
                        found: f,
                        scheme: None,
                        volumes: Vec::new(),
                        whole: None,
                        members: Vec::new(),
                    },
                    cx,
                );
            });
        }
        cx.update(|cx| {
            let sources = sources.read(cx);
            assert_eq!(sources.disks().len(), 2);
            let names: Vec<_> = sources
                .disks()
                .iter()
                .map(|d| sources.disk_label(d).to_string())
                .collect();
            assert_eq!(
                names,
                ["Lexar SSD \u{00b7} Disk 0", "Lexar SSD \u{00b7} Disk 1"]
            );
        });
    }

    #[test]
    fn prepare_keeps_an_unopenable_disk_as_one_entry() {
        let prepared = prepare(found(SourceGroup::Disks), Err(Availability::NeedsElevation));
        assert!(prepared.volumes.is_empty());
        assert_eq!(prepared.whole, Some(Availability::NeedsElevation));
        assert_eq!(prepared.scheme, None);
    }

    #[test]
    fn prepare_lays_out_an_opened_disk() {
        let mut disk = gpt_disk(4096, &[entry(Guid::HFS_PLUS, 64, 999, "Mac")]);
        put_hfs_plus(&mut disk, 64 * SS);
        let prepared = prepare(found(SourceGroup::DiskImages), Ok(mem(disk)));
        assert_eq!(prepared.whole, None);
        assert_eq!(prepared.scheme, Some(Scheme::Gpt));
        assert_eq!(prepared.volumes.len(), 1);
    }

    #[test]
    fn unavailable_reads_nothing() {
        let fs = Unavailable::arc("Mac");
        assert_eq!(fs.info().name, "Mac");
        assert_eq!(fs.root(), NodeId(0));
        assert!(matches!(fs.metadata(NodeId(0)), Err(Error::Unsupported(_))));
        assert!(matches!(
            fs.lookup(NodeId(0), "x"),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(fs.read_dir(NodeId(0)), Err(Error::Unsupported(_))));
    }

    /// A temp file removed on drop.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, bytes: &[u8]) -> Self {
            let path = std::env::temp_dir()
                .join(format!("disk-atlas-sources-{}-{name}", std::process::id()));
            std::fs::write(&path, bytes).expect("temp file is written");
            Self(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn an_unsupported_feature_of_a_readable_format_is_named() {
        // A UDIF trailer whose version field is 0: the format has a reader, this version does not.
        let mut bytes = vec![0u8; 2048];
        bytes[2048 - 512..2048 - 508].copy_from_slice(b"koly");
        let file = TempFile::new("udif", &bytes);
        let prepared = scan_image(file.0.clone(), &Arc::new(ChunkCache::new(1 << 20)));
        assert_eq!(
            prepared.whole,
            Some(Availability::Failed(
                "Disk Atlas cannot read UDIF version 0 yet.".into()
            ))
        );
    }

    #[test]
    fn an_encrypted_image_is_named() {
        let mut bytes = vec![0u8; 1024];
        bytes[..8].copy_from_slice(b"encrcdsa");
        let file = TempFile::new("encrypted", &bytes);
        let prepared = scan_image(file.0.clone(), &Arc::new(ChunkCache::new(1 << 20)));
        assert_eq!(
            prepared.whole,
            Some(Availability::Failed(
                "Disk Atlas cannot read encrypted disk images yet.".into()
            ))
        );
    }

    #[test]
    fn a_missing_image_fails_with_a_sentence() {
        let path = std::env::temp_dir().join("disk-atlas-sources-does-not-exist.img");
        let prepared = scan_image(path, &Arc::new(ChunkCache::new(1 << 20)));
        let Some(Availability::Failed(text)) = prepared.whole else {
            panic!("expected a failure");
        };
        assert!(
            text.starts_with("This image could not be opened ("),
            "{text}"
        );
    }

    /// Y4 B6: Enable writing was greyed out on FAT16 and AFFS images because the sidebar named
    /// the volume "FAT": the name a mounted volume reports must reach the offer.
    #[test]
    fn a_fat_image_is_offered_writing_under_the_variant_it_reports() {
        use atlas_fat::boot::FatKind;
        let image = atlas_fat::test_volume::standard(FatKind::Fat16).image;
        let file = TempFile::new("fat16.img", &image);
        let prepared = scan_image(file.0.clone(), &Arc::new(ChunkCache::new(1 << 20)));
        let volume = &prepared.volumes[0];
        assert_eq!(volume.plan.format, "FAT16");
        let offer = writing::write_offer(&writing::OfferFacts {
            format: Some(volume.plan.format),
            browsable: true,
            snapshot: false,
            group: SourceGroup::DiskImages,
            writing: false,
            busy: false,
            helper: false,
        });
        assert_eq!(offer, WriteOffer::Enable);
    }
    #[test]
    fn a_raw_image_is_laid_out() {
        let mut bytes = vec![0u8; 1 << 20];
        put_hfs_plus(&mut bytes, 0);
        let file = TempFile::new("raw.img", &bytes);
        let prepared = scan_image(file.0.clone(), &Arc::new(ChunkCache::new(1 << 20)));
        assert_eq!(prepared.found.size, 1 << 20);
        assert_eq!(prepared.whole, None);
        assert_eq!(prepared.volumes.len(), 1);
        let volume = &prepared.volumes[0];
        assert_eq!(volume.plan.format, "HFS+");
        assert!(volume.plan.label.ends_with("raw.img"));
        // A signature alone is not a volume: mounting fails, and says so.
        assert!(volume.fs.is_none());
        let Availability::Failed(text) = &volume.availability else {
            panic!("expected a failure, got {:?}", volume.availability);
        };
        assert!(
            text.starts_with("This volume could not be read ("),
            "{text}"
        );
    }

    fn apfs_plan() -> VolumePlan {
        VolumePlan {
            label: "Container disk2".into(),
            start: 4096,
            len: 1 << 30,
            format: "APFS",
            content: Content::Apfs,
            system: None,
            member: None,
        }
    }

    /// An NTFS partition the engine read (with a stale Recycle Bin row) that Windows has mounted
    /// as a volume labelled `label` at `mounts`, standing in for a temporary folder.
    fn swapped_to_windows(label: &str, mounts: Vec<PathBuf>) -> (PreparedVolume, TempTree) {
        let root = std::env::temp_dir().join(format!(
            "disk-atlas-x6-{}-{label}-{}",
            std::process::id(),
            mounts.len()
        ));
        for dir in [".Trashes/501", "$RECYCLE.BIN/S-1-5-21-1"] {
            std::fs::create_dir_all(root.join(dir)).expect("temp folders");
            std::fs::write(root.join(dir).join("old.txt"), b"x").expect("temp file");
        }
        let volume = PreparedVolume {
            plan: VolumePlan {
                label: "NTFS volume".into(),
                start: 4096,
                len: 1 << 20,
                format: "NTFS",
                content: Content::Unknown,
                system: None,
                member: None,
            },
            fs: Some(Unavailable::arc("reader")),
            availability: Availability::Browsable,
            trash: vec![TrashFolder {
                label: "User S-1-5-21-1".into(),
                node: NodeId(987_654),
                kind: TrashKind::Windows,
            }],
            role: None,
            locked: None,
            through: None,
            need: None,
            journal_of: None,
        };
        let volume = read_through(volume, &root, &mounts, label);
        (volume, TempTree(root))
    }

    struct TempTree(PathBuf);

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_volume_of_an_unfinished_format_read_through_windows_takes_the_hosts_format_name() {
        // ReFS: the probe says "Unknown", no reader exists, Windows mounted it.
        let (mut volume, _tree) = swapped_to_windows("Data", vec![PathBuf::from("/")]);
        assert!(volume.through.is_some());
        volume.plan.content = Content::Unknown;
        volume.plan.format = "Unknown";
        let volume = swapped_format(volume, host_format_name("ReFS"));
        assert_eq!(volume.plan.format, "ReFS");
        // A format the probe named keeps its own name.
        let (mut volume, _tree) = swapped_to_windows("Data", vec![PathBuf::from("/")]);
        volume.plan.content = Content::Fat;
        volume.plan.format = "FAT";
        assert_eq!(swapped_format(volume, Some("FAT32")).plan.format, "FAT");
        assert_eq!(host_format_name("Something"), None);
    }

    #[test]
    fn nothing_is_finished_that_the_matrix_does_not_describe() {
        use disk_atlas_lib::fs::capabilities::content_is_finished;
        // ReFS and unknown bytes have no reader: they go through the host.
        assert!(!content_is_finished(Content::Unknown));
    }

    #[test]
    fn the_reader_words_are_the_properties_row() {
        assert_eq!(Reader::Windows.who(), "Windows");
        assert_eq!(Reader::DiskAtlas.who(), "Disk Atlas");
    }

    #[test]
    fn trash_rows_of_a_windows_volume_open_and_leave_out_the_recycle_bin() {
        let (volume, _tree) = swapped_to_windows("Data", vec![PathBuf::from("/")]);
        let fs = volume.fs.expect("read through Windows");
        let labels: Vec<_> = volume.trash.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["Trash"]);
        for row in &volume.trash {
            assert!(fs.read_dir(row.node).is_ok(), "{} does not open", row.label);
        }
    }

    /// Windows only: elsewhere `C:\` is not a root.
    #[cfg(windows)]
    #[test]
    fn an_unlabelled_volume_is_called_by_its_drive_letter() {
        let drive = || vec![PathBuf::from(r"C:\")];
        assert_eq!(swapped_to_windows("", drive()).0.plan.label, "C:");
        assert_eq!(swapped_to_windows("Server", drive()).0.plan.label, "Server");
        // No drive letter: the map's name stays.
        assert_eq!(
            swapped_to_windows("", Vec::new()).0.plan.label,
            "NTFS volume"
        );
    }

    #[test]
    fn a_system_partition_ignores_the_data_partitions_default_name() {
        let disk = gpt_disk(
            4096,
            &[
                entry(Guid::EFI_SYSTEM, 64, 99, "Basic data partition"),
                entry(Guid::MICROSOFT_BASIC_DATA, 100, 199, "Basic data partition"),
            ],
        );
        let layout = lay_out(&mem(disk), "Disk", true);
        let labels: Vec<&str> = layout.volumes.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["EFI System", "Basic data partition"]);
    }

    #[test]
    fn unallocated_space_is_what_no_partition_covers() {
        // This machine's two disks (X8 spec §0).
        let size = 4_096_805_658_624;
        let disk0 = [
            (1_048_576, 104_857_600),
            (105_906_176, 16_777_216),
            (1_048_698_683_392, 3_047_174_438_912),
            (4_095_873_122_304, 931_135_488),
        ];
        let disk1 = [(17_408, 16_759_808), (16_777_216, 4_096_787_480_576)];
        assert_eq!(unallocated(&disk0, size), 1_048_576_000_000);
        assert_eq!(unallocated(&disk1, size), 0);
        // No partitions at all, and a gap at the end.
        assert_eq!(unallocated(&[], size), size);
        assert_eq!(unallocated(&[(0, 1 << 30)], 3 << 30), 2 << 30);
        // Hostile extents: past the end, overflowing, overlapping and out of order.
        assert_eq!(unallocated(&[(u64::MAX, u64::MAX)], 2 << 30), 2 << 30);
        assert_eq!(unallocated(&[], 0), 0);
        assert_eq!(unallocated(&[(1, u64::MAX), (0, 1)], size), 0);
        assert_eq!(unallocated(&[(0, 10 << 30), (1 << 30, 1)], 10 << 30), 0);
    }

    #[test]
    fn a_container_gives_one_volume_each_data_first() {
        let ready = |name: &str, role| {
            ContainerVolume::new(name, role, VolumeState::Ready(Unavailable::arc(name)))
        };
        let volumes = vec![
            ready("Macintosh HD", Some(VolumeRole::System)),
            ready("Preboot", Some(VolumeRole::Preboot)),
            ready("Macintosh HD - Data", Some(VolumeRole::Data)),
            ContainerVolume::new(
                "VM",
                Some(VolumeRole::Vm),
                VolumeState::Failed(Error::unsupported("encrypted volume")),
            ),
            ready("  ", None),
        ];
        let prepared = container_volumes(&apfs_plan(), volumes);
        let rows: Vec<_> = prepared
            .iter()
            .map(|v| (v.plan.label.as_str(), v.role, v.availability.is_browsable()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Macintosh HD - Data", Some(VolumeRole::Data), true),
                // No name: the partition's label.
                ("Container disk2", None, true),
                ("Macintosh HD", Some(VolumeRole::System), true),
                ("Preboot", Some(VolumeRole::Preboot), true),
                ("VM", Some(VolumeRole::Vm), false),
            ]
        );
        // Every volume lies on the partition's bytes and keeps its format.
        assert!(
            prepared
                .iter()
                .all(|v| v.plan.start == 4096 && v.plan.len == 1 << 30 && v.plan.format == "APFS")
        );
        assert!(prepared[..4].iter().all(|v| v.fs.is_some()));
        let Availability::Failed(text) = &prepared[4].availability else {
            panic!("expected a failure");
        };
        assert!(
            text.starts_with("This volume could not be read ("),
            "{text}"
        );
    }

    #[test]
    fn an_empty_container_stays_listed_as_a_failure() {
        let prepared = container_volumes(&apfs_plan(), Vec::new());
        assert_eq!(prepared.len(), 1);
        assert_eq!(prepared[0].plan, apfs_plan());
        assert_eq!(
            prepared[0].availability,
            Availability::Failed("This container holds no volumes.".into())
        );
    }

    #[test]
    fn quiet_roles_are_preboot_recovery_and_vm() {
        assert!(!is_quiet_role(None));
        assert!(!is_quiet_role(Some(VolumeRole::Data)));
        assert!(!is_quiet_role(Some(VolumeRole::System)));
        assert!(is_quiet_role(Some(VolumeRole::Preboot)));
        assert!(is_quiet_role(Some(VolumeRole::Recovery)));
        assert!(is_quiet_role(Some(VolumeRole::Vm)));
    }

    #[test]
    fn volumes_on_the_same_bytes_are_one_span() {
        let id = SourceId::for_test;
        let spans = group_spans(&[
            (id(0), 0, 100),
            (id(1), 100, 900),
            (id(2), 100, 900),
            (id(3), 100, 900),
            (id(4), 1000, 50),
        ]);
        assert_eq!(
            spans,
            vec![
                Span {
                    start: 0,
                    len: 100,
                    volumes: vec![id(0)]
                },
                Span {
                    start: 100,
                    len: 900,
                    volumes: vec![id(1), id(2), id(3)]
                },
                Span {
                    start: 1000,
                    len: 50,
                    volumes: vec![id(4)]
                },
            ]
        );
        let shared = &spans[1];
        // The current volume leads its span; otherwise the first in sidebar order.
        assert_eq!(shared.lead(Some(id(3))), Some(id(3)));
        assert_eq!(shared.lead(Some(id(0))), Some(id(1)));
        assert_eq!(shared.lead(None), Some(id(1)));
        assert!(shared.holds(Some(id(2))));
        assert!(!shared.holds(Some(id(4))) && !shared.holds(None));
        assert!(group_spans(&[]).is_empty());
    }

    /// A volume with three snapshots, of which only 7 opens.
    struct Snapshotted;

    impl FileSystem for Snapshotted {
        fn info(&self) -> VolumeInfo {
            VolumeInfo::new("Data")
        }

        fn root(&self) -> NodeId {
            NodeId(0)
        }

        fn metadata(&self, _node: NodeId) -> EngineResult<Metadata> {
            Err(cannot_read_yet())
        }

        fn lookup(&self, _dir: NodeId, _name: &str) -> EngineResult<Option<NodeId>> {
            Err(cannot_read_yet())
        }

        fn read_dir(&self, _dir: NodeId) -> EngineResult<Box<dyn DirStream>> {
            Err(cannot_read_yet())
        }

        fn snapshots(&self) -> EngineResult<Vec<SnapshotInfo>> {
            let snap = |id, name: &str, at: Option<i64>| SnapshotInfo {
                id,
                name: name.to_owned(),
                created: at.map(|seconds| disk_atlas_lib::fs::Timestamp::from_unix(seconds, 0)),
            };
            Ok(vec![
                snap(3, "old", Some(100)),
                snap(5, "undated", None),
                snap(7, "new", Some(200)),
            ])
        }

        fn open_snapshot(&self, id: u64) -> EngineResult<Arc<dyn FileSystem>> {
            if id == 7 {
                Ok(Unavailable::arc("Data \u{2014} new"))
            } else {
                Err(Error::unsupported("a snapshot that holds no data"))
            }
        }
    }

    #[gpui::test]
    fn snapshots_list_newest_first_and_open_as_sources(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        use std::cell::RefCell;
        use std::rc::Rc;

        cx.executor().allow_parking();
        let sources = cx.new(Sources::new);
        let selected = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let selected = Rc::clone(&selected);
            cx.subscribe(&sources, move |_, event: &SourcesEvent, _| {
                if let SourcesEvent::Selected(id) = event {
                    selected.borrow_mut().push(*id);
                }
            })
            .detach();
        });
        let volume = sources
            .update(cx, |sources, cx| {
                sources.add_disk(
                    PreparedDisk {
                        found: found(SourceGroup::DiskImages),
                        scheme: None,
                        volumes: vec![PreparedVolume {
                            plan: apfs_plan(),
                            fs: Some(Arc::new(Snapshotted)),
                            availability: Availability::Browsable,
                            trash: Vec::new(),
                            role: Some(VolumeRole::Data),
                            locked: None,
                            through: None,
                            need: None,
                            journal_of: None,
                        }],
                        whole: None,
                        members: Vec::new(),
                    },
                    cx,
                )
            })
            .expect("the disk has a volume");
        selected.borrow_mut().clear();
        cx.run_until_parked();
        let listed = cx.update(|cx| {
            sources
                .read(cx)
                .snapshots(volume)
                .map(|list| list.iter().map(|s| s.id).collect::<Vec<_>>())
        });
        assert_eq!(listed, Some(vec![7, 3, 5]), "newest first, undated last");

        // Two picks in a row: both are kept, only the second is shown.
        sources.update(cx, |sources, cx| {
            sources.open_snapshot(volume, 3, cx);
            sources.open_snapshot(volume, 7, cx);
        });
        cx.run_until_parked();
        let (failed, opened) = cx.update(|cx| {
            let sources = sources.read(cx);
            (
                sources.snapshot_source(volume, 3).expect("3 is kept"),
                sources.snapshot_source(volume, 7).expect("7 is kept"),
            )
        });
        assert_eq!(*selected.borrow(), vec![opened]);
        cx.update(|cx| {
            let sources = sources.read(cx);
            let new = sources.source(opened).unwrap();
            assert_eq!(new.label.as_ref(), "Data \u{2014} new");
            assert!(new.availability.is_browsable());
            assert_eq!(new.snapshot, Some(SnapshotOf { volume, id: 7 }));
            assert_eq!(new.kind, sources.source(volume).unwrap().kind);
            assert_eq!(sources.live_volume(opened), volume);
            assert_eq!(sources.live_volume(volume), volume);
            let old = sources.source(failed).unwrap();
            assert_eq!(old.label.as_ref(), "Container disk2 \u{2014} old");
            let Availability::Failed(text) = &old.availability else {
                panic!("expected a failure");
            };
            assert!(
                text.starts_with("This snapshot could not be read ("),
                "{text}"
            );
            // Snapshots are not volumes of the disk: no row and no span of their own.
            let disk = sources
                .disks()
                .iter()
                .find(|disk| disk.volumes.contains(&volume))
                .unwrap();
            assert_eq!(disk.volumes, vec![volume]);
        });

        // Asked again: the same source, selected at once.
        let count = cx.update(|cx| sources.read(cx).items().len());
        sources.update(cx, |sources, cx| sources.open_snapshot(volume, 3, cx));
        assert_eq!(selected.borrow().last(), Some(&failed));
        assert_eq!(cx.update(|cx| sources.read(cx).items().len()), count);

        // Writing turned on or off gives the volume another filesystem: its open snapshots are
        // opened again from it.
        let before = cx.update(|cx| Arc::clone(&sources.read(cx).source(opened).unwrap().fs));
        sources.update(cx, |sources, cx| {
            let fs: Arc<dyn FileSystem> = Arc::new(Snapshotted);
            sources
                .items
                .iter_mut()
                .find(|source| source.id == volume)
                .unwrap()
                .fs = Arc::clone(&fs);
            sources.swap_fs_in_windows(volume, &fs, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let now = &sources.read(cx).source(opened).unwrap().fs;
            assert!(!Arc::ptr_eq(&before, now));
        });
    }

    #[test]
    fn a_format_without_a_reader_is_unsupported() {
        let mut disk = gpt_disk(4096, &[entry(Guid::LINUX_DATA, 64, 999, "Data")]);
        disk[64 * SS + 5] = 0x42;
        let prepared = prepare(found(SourceGroup::Disks), Ok(mem(disk)));
        assert_eq!(prepared.volumes.len(), 1);
        assert!(prepared.volumes[0].fs.is_none());
        assert_eq!(
            prepared.volumes[0].availability,
            Availability::Unsupported {
                format: "Unknown".into()
            }
        );
    }
}
