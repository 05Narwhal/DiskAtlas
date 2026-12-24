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

//! Volumes that keep part of themselves on a second device, picked in the volume's menu: the
//! realtime files of an XFS volume (Y5 L3) and the journal of an ext volume (Y5 L14). An XFS
//! realtime device carries no superblock, so it is picked among the volumes no format recognises
//! that are large enough; an ext journal device names the journal by UUID, so only that one is
//! offered. Picking opens both again for reading; Enable writing on an ext volume then writes both.

use std::sync::Arc;

use disk_atlas_lib::error::{Error, Result as EngineResult};
use disk_atlas_lib::fs::{FileSystem, ext, xfs};
use disk_atlas_lib::io::block::{BlockSource, Slice};
use disk_atlas_lib::io::cache::ChunkCache;
use disk_atlas_lib::mac::sidecar_fs::SidecarFs;
use gpui::{Context, SharedString};

use super::sets;
use super::writing::{WriteTarget, open_disk_read};
use super::{Availability, Disk, DiskId, SourceId, SourceKind, Sources, SourcesEvent, cached};
use crate::state::device_access::DeviceAccess;
use crate::state::hfs_writer::ReadHold;
use disk_atlas_lib::ipc::HelperSession;

/// What the row of an ext journal device says in place of files.
pub(super) const JOURNAL_DEVICE_TEXT: &str =
    "The journal of an ext volume. Right-click that volume, then Journal device.";

/// What a volume needs from a second device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Need {
    /// The realtime section of an XFS volume, this many bytes long.
    Realtime { bytes: u64 },
    /// The journal of an ext volume, on the journal device that carries this UUID.
    Journal { uuid: [u8; 16] },
}

/// What a volume with a second device needs, and what was picked for it.
pub(super) struct SecondDevice {
    pub(super) volume: SourceId,
    pub(super) need: Need,
    /// The bytes the volume is read from when they are not the disk's own: an unlocked
    /// volume's decrypted bytes.
    pub(super) data: Option<Arc<dyn BlockSource>>,
    /// The volume in use as the device.
    pub(super) device: Option<SourceId>,
    /// The number of the latest pick: an earlier one that finishes later is dropped.
    pub(super) request: u64,
}

/// Which second device the menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRole {
    /// "Realtime device".
    Realtime,
    /// "Journal device".
    Journal,
}

/// What the volume's menu offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceOffer {
    pub role: DeviceRole,
    /// The volumes that can be the device, with what the menu calls them.
    pub devices: Vec<(SourceId, SharedString)>,
    /// The one in use.
    pub current: Option<SourceId>,
}

/// Where the bytes of one side of a pair are read from: already at hand (decrypted), or on a disk.
enum Side {
    Bytes(Arc<dyn BlockSource>),
    Disk(WriteTarget),
}

impl Side {
    /// Opens the side for reading. Blocking.
    fn open(
        self,
        helper: Option<Arc<HelperSession>>,
        cache: &Arc<ChunkCache>,
    ) -> EngineResult<Arc<dyn BlockSource>> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            Self::Disk(target) => open_volume(&target, helper, cache),
        }
    }
}

/// Opens `target`'s own bytes for reading. Blocking.
pub(super) fn open_volume(
    target: &WriteTarget,
    helper: Option<Arc<HelperSession>>,
    cache: &Arc<ChunkCache>,
) -> EngineResult<Arc<dyn BlockSource>> {
    let base = open_disk_read(target, helper)?;
    let base = cached(base, cache, "disk").map_err(|why| {
        Error::unsupported(match why {
            Availability::Failed(text) => text.to_string(),
            _ => "the disk could not be read".to_owned(),
        })
    })?;
    Ok(Arc::new(Slice::new(base, target.start, target.len)?))
}

impl Sources {
    /// Records that the volume `id` (`label`) keeps something on a second device, and says so.
    /// `data` is what it is read from when that is not the disk's own bytes.
    pub(super) fn need_device(
        &mut self,
        id: SourceId,
        data: Option<Arc<dyn BlockSource>>,
        need: Need,
        label: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.seconds.retain(|second| second.volume != id);
        self.seconds.push(SecondDevice {
            volume: id,
            need,
            data,
            device: None,
            request: 0,
        });
        let text = match need {
            Need::Realtime { .. } => format!(
                "Some files of \u{201c}{label}\u{201d} are on another device: right-click it, \
                 Realtime device."
            ),
            Need::Journal { .. } => format!(
                "\u{201c}{label}\u{201d} keeps its journal on another device: right-click it, \
                 Journal device."
            ),
        };
        cx.emit(SourcesEvent::Notice {
            text,
            failed: false,
        });
    }

    fn second(&self, id: SourceId) -> Option<&SecondDevice> {
        self.seconds.iter().find(|second| second.volume == id)
    }

    /// What the menu calls the volume `source`: its name, its disk's when that differs, its size.
    fn device_name(&self, id: SourceId) -> Option<SharedString> {
        let source = self.source(id)?;
        let SourceKind::Volume { disk, len, .. } = source.kind else {
            return None;
        };
        let size = crate::format::size(len);
        Some(SharedString::from(match self.disk(disk) {
            Some(disk) if disk.label != source.label => {
                format!("{} on {} ({size})", source.label, disk.label)
            }
            _ => format!("{} ({size})", source.label),
        }))
    }

    /// True when `id` can be the device for `need`.
    fn can_be_device(&self, id: SourceId, need: Need) -> bool {
        let Some(source) = self.source(id) else {
            return false;
        };
        let SourceKind::Volume { len, .. } = source.kind else {
            return false;
        };
        if source.snapshot.is_some() {
            return false;
        }
        match need {
            // A device with nothing written to it yet reads as empty.
            Need::Realtime { bytes } => {
                matches!(&source.availability, Availability::Unsupported { format } if matches!(format.as_str(), "Unknown" | "Empty"))
                    && self.raw_bytes(id).map_or(len, |data| data.len()) >= bytes
            }
            Need::Journal { uuid } => self
                .journal_devices
                .iter()
                .any(|(have, has)| *have == id && *has == uuid),
        }
    }

    /// The decrypted bytes of the unlocked volume `id`, when it holds no files of its own.
    fn raw_bytes(&self, id: SourceId) -> Option<&Arc<dyn BlockSource>> {
        self.raw
            .iter()
            .find(|(have, _)| *have == id)
            .map(|(_, data)| data)
    }

    /// What the menu of `id` offers for its second device; `None` for a volume without one.
    pub fn device_offer(&self, id: SourceId) -> Option<DeviceOffer> {
        let second = self.second(id)?;
        let devices = self
            .items
            .iter()
            .filter(|source| source.id != id && self.can_be_device(source.id, second.need))
            .filter_map(|source| Some((source.id, self.device_name(source.id)?)))
            .collect();
        Some(DeviceOffer {
            role: match second.need {
                Need::Realtime { .. } => DeviceRole::Realtime,
                Need::Journal { .. } => DeviceRole::Journal,
            },
            devices,
            current: second.device,
        })
    }

    /// Where the bytes of the volume `id` lie.
    pub(super) fn read_target(&self, id: SourceId) -> Option<WriteTarget> {
        let source = self.source(id)?;
        let SourceKind::Volume { disk, .. } = source.kind else {
            return None;
        };
        let disk = self.disk(disk)?;
        Some(self.fresh_mount_of(source, disk, None, false).target)
    }

    /// Reads the volume `id` together with the volume `device`. Both are opened on the
    /// background executor; a footer line says how it went.
    pub fn use_second_device(&mut self, id: SourceId, device: SourceId, cx: &mut Context<Self>) {
        // A writer holds the pair it was opened with: a read mount must not take its place.
        if self.is_writing(id) || self.write_busy.contains(&id) {
            cx.emit(SourcesEvent::Notice {
                text: "Turn writing off before picking another device.".to_owned(),
                failed: true,
            });
            return;
        }
        let data = match self.second(id).and_then(|second| second.data.clone()) {
            Some(bytes) => Some(Side::Bytes(bytes)),
            None => self.read_target(id).map(Side::Disk),
        };
        // An unlocked device is read decrypted: the disk under it holds ciphertext, which a
        // realtime section (no superblock) would take without a word.
        let other = match self.raw_bytes(device) {
            Some(bytes) => Some(Side::Bytes(Arc::clone(bytes))),
            None => self.read_target(device).map(Side::Disk),
        };
        let (Some(data), Some(second_side)) = (data, other) else {
            return;
        };
        let Some(second) = self.seconds.iter_mut().find(|second| second.volume == id) else {
            return;
        };
        second.request = second.request.wrapping_add(1);
        let (request, need) = (second.request, second.need);
        let helper = DeviceAccess::live_session(cx);
        let cache = Arc::clone(&self.cache);
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move {
                    let data = data.open(helper.clone(), &cache)?;
                    let other = second_side.open(helper, &cache)?;
                    mount_pair(data, other, need)
                })
                .await;
            this.update(cx, |this, cx| {
                this.finish_second(id, device, request, opened, cx);
            })
            .ok();
        })
        .detach();
    }

    fn finish_second(
        &mut self,
        id: SourceId,
        device: SourceId,
        request: u64,
        opened: EngineResult<Arc<dyn FileSystem>>,
        cx: &mut Context<Self>,
    ) {
        // Writing was turned on meanwhile: the writer keeps its place.
        if self.is_writing(id) || self.write_busy.contains(&id) {
            return;
        }
        let name = self.source(device).map(|source| source.label.clone());
        // The volume or the device was removed, or another device was picked since.
        let Some(role) = self
            .seconds
            .iter()
            .find(|second| second.volume == id && second.request == request)
            .map(|second| match second.need {
                Need::Realtime { .. } => "realtime device",
                Need::Journal { .. } => "journal device",
            })
        else {
            return;
        };
        let Some(name) = name else {
            return;
        };
        let fs = match opened {
            Ok(fs) => fs,
            Err(error) => {
                tracing::warn!(%error, role, "a second device could not be used");
                cx.emit(SourcesEvent::Notice {
                    text: format!("\u{201c}{name}\u{201d} cannot be the {role} ({error})."),
                    failed: true,
                });
                return;
            }
        };
        let Some(label) = self.swap_read_fs(id, fs, cx) else {
            return;
        };
        if let Some(second) = self.seconds.iter_mut().find(|second| second.volume == id) {
            second.device = Some(device);
        }
        let tail = if role == "realtime device" {
            " Files look wrong? Pick another."
        } else {
            ""
        };
        cx.emit(SourcesEvent::Notice {
            text: format!(
                "\u{201c}{name}\u{201d} is now the {role} of \u{201c}{label}\u{201d}.{tail}"
            ),
            failed: false,
        });
        cx.notify();
    }

    /// Puts the read mount `fs` in place of the volume `id`'s, and returns its name.
    fn swap_read_fs(
        &mut self,
        id: SourceId,
        fs: Arc<dyn FileSystem>,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        let merge_sidecars = cx
            .try_global::<crate::state::settings::Settings>()
            .is_none_or(|settings| settings.bool_of("merge_sidecars"));
        let fs = if merge_sidecars {
            SidecarFs::wrap(fs)
        } else {
            fs
        };
        let source = self.items.iter_mut().find(|source| source.id == id)?;
        ReadHold::carry(&source.fs, &fs);
        source.fs = Arc::clone(&fs);
        let label = source.label.clone();
        self.swap_fs_in_windows(id, &fs, cx);
        cx.emit(SourcesEvent::Reread(id));
        cx.emit(SourcesEvent::Changed);
        Some(label)
    }

    /// The journal device picked for `id`, as the writer opens it. `None` for a volume without
    /// an external journal or without a pick.
    pub(super) fn journal_target(&self, id: SourceId) -> Option<WriteTarget> {
        let second = self.second(id)?;
        if !matches!(second.need, Need::Journal { .. }) {
            return None;
        }
        let device = second.device?;
        if self.raw_bytes(device).is_some() {
            return None;
        }
        let source = self.source(device)?;
        let SourceKind::Volume { disk, .. } = source.kind else {
            return None;
        };
        super::writing::journal_target(source, self.disk(disk)?)
    }

    /// Why writing cannot be turned on for `id` on account of its journal device.
    pub(super) fn journal_refusal(&self, id: SourceId, cx: &gpui::App) -> Option<String> {
        let second = self.second(id)?;
        if !matches!(second.need, Need::Journal { .. }) {
            return None;
        }
        let Some(device) = second.device else {
            return Some("Pick its journal device first: right-click, Journal device".into());
        };
        if self.raw_bytes(device).is_some() {
            return Some("Its journal is inside an encrypted volume, which is not written".into());
        }
        let source = self.source(device)?;
        let SourceKind::Volume { disk, start, .. } = source.kind else {
            return None;
        };
        let disk = self.disk(disk)?;
        if cfg!(windows)
            && disk.group == super::SourceGroup::Disks
            && DeviceAccess::live_session(cx).is_none()
        {
            return Some("Allow access to disks first".into());
        }
        if let Some(set) = &disk.set
            && let Err(why) = sets::write_in(set, start, Some("ext"), false)
        {
            return Some(why);
        }
        None
    }

    /// Which second device `id` has, and the number of that pick.
    pub(super) fn picked(&self, id: SourceId) -> Option<(SourceId, u64)> {
        let second = self.second(id)?;
        Some((second.device?, second.request))
    }

    /// The disks and places writing `id` writes: its own volume, then its journal device's.
    pub(super) fn written_places(&self, id: SourceId) -> Vec<(&Disk, Option<(u64, bool)>)> {
        let device = self
            .second(id)
            .filter(|second| matches!(second.need, Need::Journal { .. }))
            .and_then(|second| second.device);
        std::iter::once(id)
            .chain(device)
            .filter_map(|one| {
                let source = self.source(one)?;
                let SourceKind::Volume { disk, start, .. } = source.kind else {
                    return None;
                };
                let apfs = self.format_to_write(source) == Some("APFS");
                Some((self.disk(disk)?, Some((start, apfs))))
            })
            .collect()
    }

    /// The name of a volume, not on `disk` itself, that is being written with its journal on
    /// `disk`: the disk must stay until writing is off.
    pub(super) fn journal_held_on(&self, disk: DiskId) -> Option<SharedString> {
        let on = |id: SourceId| {
            matches!(
                self.source(id).map(|source| &source.kind),
                Some(SourceKind::Volume { disk: at, .. }) if *at == disk
            )
        };
        self.seconds
            .iter()
            .filter(|second| matches!(second.need, Need::Journal { .. }))
            .filter(|second| {
                self.is_writing(second.volume) || self.write_busy.contains(&second.volume)
            })
            .filter(|second| !on(second.volume))
            .filter(|second| second.device.is_some_and(on))
            .find_map(|second| {
                self.source(second.volume)
                    .map(|source| source.label.clone())
            })
    }

    /// The sources `gone` are leaving (a disk pulled out or closed, a volume locked again).
    /// What they were the second device of is read alone again, and a writer that was writing
    /// to one of them is closed.
    pub(super) fn detach_devices(&mut self, gone: &[SourceId], cx: &mut Context<Self>) {
        let left: Vec<(SourceId, Need)> = self
            .seconds
            .iter_mut()
            .filter(|second| {
                !gone.contains(&second.volume)
                    && second.device.is_some_and(|device| gone.contains(&device))
            })
            .map(|second| {
                second.device = None;
                second.request = second.request.wrapping_add(1);
                (second.volume, second.need)
            })
            .collect();
        for (id, need) in left {
            // A writer that is being turned off already is left to that.
            let writer = (!self.write_busy.contains(&id))
                .then(|| self.take_writer_with_mounts(id))
                .flatten();
            let data = match self.second(id).and_then(|second| second.data.clone()) {
                Some(bytes) => Some(Side::Bytes(bytes)),
                None => self.read_target(id).map(Side::Disk),
            };
            let closing = writer.is_some();
            if closing {
                // Busy until it has closed: nothing is picked or written meanwhile.
                self.write_busy.insert(id);
                cx.emit(SourcesEvent::WritingChanged);
                cx.emit(SourcesEvent::Notice {
                    text: "Writing is off: the journal device is gone.".to_owned(),
                    failed: true,
                });
            } else if data.is_none() {
                continue;
            }
            let request = self.second(id).map_or(0, |second| second.request);
            let helper = DeviceAccess::live_session(cx);
            let cache = Arc::clone(&self.cache);
            cx.spawn(async move |this, cx| {
                let (opened, mounts) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut mounts = Vec::new();
                        if let Some((writer, unmounted)) = writer {
                            // The device is gone: closing can fail, and the journal is then
                            // replayed at the next mount.
                            if let Err(error) = writer.close() {
                                tracing::warn!(%error, "closing a volume without its journal failed");
                            }
                            mounts = unmounted;
                        }
                        let opened = data.map(|data| {
                            data.open(helper, &cache)
                                .and_then(|data| mount_alone(data, need))
                        });
                        (opened, mounts)
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if closing {
                        this.write_busy.remove(&id);
                    }
                    let current = this
                        .second(id)
                        .is_some_and(|second| second.request == request);
                    match opened {
                        Some(Ok(fs)) if current && !this.is_writing(id) => {
                            this.swap_read_fs(id, fs, cx);
                        }
                        Some(Err(error)) => {
                            tracing::warn!(%error, "reading a volume alone failed");
                        }
                        _ => {}
                    }
                    cx.notify();
                })
                .ok();
                // After the swap, so that the writer's handle is gone.
                cx.background_executor()
                    .spawn(async move { super::writing::remount(&mounts) })
                    .await;
            })
            .detach();
        }
    }
}

/// The volume `data` read with its second device `other`. Blocking.
pub(super) fn mount_pair(
    data: Arc<dyn BlockSource>,
    other: Arc<dyn BlockSource>,
    need: Need,
) -> EngineResult<Arc<dyn FileSystem>> {
    Ok(match need {
        Need::Realtime { .. } => Arc::new(xfs::mount_with_realtime(data, Some(other))?),
        Need::Journal { .. } => Arc::new(ext::mount_with_journal(data, other)?),
    })
}

/// The volume `data` read without its second device. Blocking.
fn mount_alone(data: Arc<dyn BlockSource>, need: Need) -> EngineResult<Arc<dyn FileSystem>> {
    Ok(match need {
        Need::Realtime { .. } => Arc::new(xfs::mount(data)?),
        Need::Journal { .. } => Arc::new(ext::mount(data)?),
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};

    use atlas_xfs::test_image::{Sparse, realtime_images};
    use disk_atlas_lib::fs::{DirBatch, DirProgress, Stream};
    use disk_atlas_lib::io::block::MemSource;
    use gpui::AppContext as _;

    use super::super::writing::{WriteOffer, confirm_text_for};
    use super::*;
    use crate::state::settings::{SettingValue, Settings};

    /// `image` as a file in `dir`.
    fn on_disk(dir: &Path, name: &str, image: &Sparse) -> PathBuf {
        let path = dir.join(name);
        let mut file = std::fs::File::create(&path).unwrap();
        file.set_len(image.len()).unwrap();
        for (at, len) in image.spans() {
            let mut bytes = vec![0; len];
            image.read_at(at, &mut bytes).unwrap();
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(&bytes).unwrap();
        }
        path
    }

    /// The content of the realtime file `small.txt`.
    fn small(fs: &Arc<dyn FileSystem>) -> EngineResult<Vec<u8>> {
        let node = fs.lookup(fs.root(), "small.txt")?.expect("small.txt");
        let stream = fs.open(node, Stream::Data)?;
        let mut out = vec![0; usize::try_from(stream.len()).unwrap()];
        stream.read_at(0, &mut out)?;
        Ok(out)
    }

    /// A realtime file is refused until the person picks the device, among the unrecognised
    /// volumes large enough to be it, and reads as the kernel wrote it afterwards.
    #[gpui::test]
    fn a_picked_realtime_device_opens_the_realtime_files(cx: &mut gpui::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("disk-atlas-rt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (data, device) = realtime_images();
        let data = on_disk(&dir, "data.img", &data);
        let device = on_disk(&dir, "rt.img", &device);
        let short = dir.join("short.img");
        std::fs::write(&short, vec![0x5a; 1 << 20]).unwrap();

        let sources = cx.new(Sources::new);
        for path in [&data, &device, &short] {
            sources.update(cx, |sources, cx| sources.open_image(path.clone(), cx));
            cx.run_until_parked();
        }
        let (volume, picked) = cx.update(|cx| {
            let sources = sources.read(cx);
            let named = |name: &str| {
                sources
                    .items()
                    .iter()
                    .find(|source| source.label.as_ref() == name)
                    .map(|source| source.id)
            };
            let volume = sources
                .items()
                .iter()
                .find(|source| source.format.as_ref().is_some_and(|f| f.as_ref() == "XFS"))
                .expect("the XFS volume")
                .id;
            let picked = named("rt.img").expect("the device");
            let offer = sources.device_offer(volume).expect("a realtime section");
            let offered: Vec<SourceId> = offer.devices.iter().map(|(id, _)| *id).collect();
            assert!(offered.contains(&picked));
            assert!(!offered.contains(&volume));
            assert!(!offered.contains(&named("short.img").expect("the short image")));
            assert_eq!(offer.current, None);
            assert_eq!(sources.device_offer(picked), None);
            assert!(small(&sources.source(volume).unwrap().fs).is_err());
            (volume, picked)
        });

        sources.update(cx, |sources, cx| {
            sources.use_second_device(volume, picked, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let sources = sources.read(cx);
            let fs = &sources.source(volume).unwrap().fs;
            assert_eq!(small(fs).unwrap(), b"hello realtime\n");
            assert_eq!(sources.device_offer(volume).unwrap().current, Some(picked));
        });
        // The readers hold the files open on Windows: the folder goes when they do.
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A locked volume that is XFS with a realtime section once open.
    struct Opened;

    impl disk_atlas_lib::fs::LockedVolume for Opened {
        fn hint(&self) -> Option<String> {
            None
        }

        fn unlock(&self, _: &str) -> EngineResult<Arc<dyn FileSystem>> {
            Err(Error::WrongPassword)
        }
    }

    /// The realtime files of an unlocked volume are read from its decrypted bytes, not from the
    /// disk under it, and locking it again drops them.
    #[gpui::test]
    fn an_unlocked_volume_reads_its_realtime_files_from_the_decrypted_bytes(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("disk-atlas-rt-sealed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (data, device) = realtime_images();
        let device = on_disk(&dir, "rt.img", &device);
        // What lies on the disk is ciphertext.
        let sealed = dir.join("sealed.img");
        std::fs::write(&sealed, vec![0x5a; 1 << 20]).unwrap();

        let sources = cx.new(Sources::new);
        for path in [&sealed, &device] {
            sources.update(cx, |sources, cx| sources.open_image(path.clone(), cx));
            cx.run_until_parked();
        }
        let (volume, picked) = cx.update(|cx| {
            let sources = sources.read(cx);
            let named = |name: &str| {
                sources
                    .items()
                    .iter()
                    .find(|source| source.label.as_ref() == name)
                    .map(|source| source.id)
                    .expect(name)
            };
            (named("sealed.img"), named("rt.img"))
        });
        sources.update(cx, |sources, cx| {
            let used: Arc<dyn disk_atlas_lib::fs::LockedVolume> = Arc::new(Opened);
            sources.locked.push((volume, Arc::clone(&used)));
            let data: Arc<dyn BlockSource> = data;
            let fs = xfs::mount(Arc::clone(&data)).unwrap();
            let bytes = fs.realtime_bytes().expect("a realtime section");
            let opened = disk_atlas_lib::fs::probe::Unlocked::Realtime {
                fs: Arc::new(fs),
                data,
                bytes,
            };
            sources.finish_unlock(volume, Ok(opened), used, cx);
            assert!(sources.device_offer(volume).is_some());
            sources.use_second_device(volume, picked, cx);
        });
        cx.run_until_parked();
        sources.update(cx, |sources, cx| {
            let fs = &sources.source(volume).unwrap().fs;
            assert_eq!(small(fs).unwrap(), b"hello realtime\n");
            sources.relock(volume, cx);
            assert_eq!(sources.device_offer(volume), None);
        });
        drop(sources);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The names in `/d` of an ext volume.
    fn names_in_d(fs: &Arc<dyn FileSystem>) -> Vec<String> {
        let dir = fs.lookup(fs.root(), "d").unwrap().expect("/d");
        let mut stream = fs.read_dir(dir).unwrap();
        let mut batch = DirBatch::new();
        let mut out = Vec::new();
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, 64).unwrap();
            out.extend(batch.iter().map(|entry| entry.name.to_owned()));
            if progress == DirProgress::Done {
                break;
            }
        }
        out.sort();
        out
    }

    /// The kernel-made ext pair (a crashed volume and its journal device) as two image files,
    /// listed, with writing offered.
    fn ext_pair(
        tag: &str,
        cx: &mut gpui::TestAppContext,
    ) -> (PathBuf, gpui::Entity<Sources>, SourceId, SourceId) {
        let dir = std::env::temp_dir().join(format!("disk-atlas-xj-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, fixture) in [("ext.img", "xjv"), ("journal.img", "xjj")] {
            std::fs::write(dir.join(name), atlas_ext::test_image::fixture(fixture)).unwrap();
        }
        cx.update(|cx| {
            cx.set_global(Settings::defaults());
            Settings::set(cx, "experimental.enabled", SettingValue::Bool(true));
        });
        let sources = cx.new(Sources::new);
        for name in ["ext.img", "journal.img"] {
            sources.update(cx, |sources, cx| sources.open_image(dir.join(name), cx));
            cx.run_until_parked();
        }
        let (volume, journal) = sources.read_with(cx, |sources, _| {
            let volume = sources
                .items()
                .iter()
                .find(|source| source.format.as_ref().is_some_and(|f| f.as_ref() == "ext"))
                .expect("the ext volume")
                .id;
            let journal = sources
                .items()
                .iter()
                .find(|source| {
                    matches!(&source.availability, Availability::Failed(text)
                        if text.as_ref() == JOURNAL_DEVICE_TEXT)
                })
                .expect("the journal device")
                .id;
            (volume, journal)
        });
        (dir, sources, volume, journal)
    }

    /// Before its journal device is picked the volume is read as it lies and not written; with
    /// it, what waited in the journal shows, and writing goes to both.
    #[gpui::test]
    async fn a_picked_journal_device_is_replayed_and_written(cx: &mut gpui::TestAppContext) {
        let (dir, sources, volume, journal) = ext_pair("write", cx);
        let replayed = ["base", "moved", "new"];
        sources.read_with(cx, |sources, cx| {
            let offer = sources.device_offer(volume).expect("a journal elsewhere");
            assert_eq!(offer.role, DeviceRole::Journal);
            let offered: Vec<SourceId> = offer.devices.iter().map(|(id, _)| *id).collect();
            assert_eq!(offered, [journal]);
            assert_eq!(offer.current, None);
            assert_eq!(sources.device_offer(journal), None);
            assert_ne!(names_in_d(&sources.source(volume).unwrap().fs), replayed);
            assert!(matches!(
                sources.write_offer(volume, cx),
                Some(WriteOffer::Blocked(why)) if why.contains("journal device")
            ));
        });
        sources.update(cx, |sources, cx| {
            sources.use_second_device(volume, journal, cx);
        });
        cx.run_until_parked();
        sources.read_with(cx, |sources, cx| {
            assert_eq!(names_in_d(&sources.source(volume).unwrap().fs), replayed);
            assert_eq!(sources.device_offer(volume).unwrap().current, Some(journal));
            assert_eq!(sources.write_offer(volume, cx), Some(WriteOffer::Enable));
        });
        let look = sources.read_with(cx, |sources, cx| sources.preflight_write(volume, cx));
        let found = look.expect("a volume").await;
        assert_eq!(found.refused, None);
        let (_, detail) = confirm_text_for("ext", &found);
        assert!(detail.contains("journal.img"), "{detail}");

        sources.update(cx, |sources, cx| sources.enable_writing(volume, cx));
        cx.run_until_parked();
        sources.update(cx, |sources, cx| {
            assert!(sources.is_writing(volume));
            let disk_of = |id| match sources.source(id).unwrap().kind {
                SourceKind::Volume { disk, .. } => disk,
                _ => unreachable!("a volume"),
            };
            assert!(sources.journal_held_on(disk_of(journal)).is_some());
            assert_eq!(sources.journal_held_on(disk_of(volume)), None);
            // Picking again while the writer holds the pair changes nothing.
            sources.use_second_device(volume, journal, cx);
            let writer = sources.writing.get(&volume).unwrap().writer.clone();
            let root = sources.source(volume).unwrap().fs.root();
            writer.create_folder(root, "made").unwrap();
        });
        sources.update(cx, |sources, cx| sources.disable_writing(volume, cx));
        cx.run_until_parked();
        sources.read_with(cx, |sources, _| {
            assert!(!sources.is_writing(volume));
            let fs = &sources.source(volume).unwrap().fs;
            assert!(fs.lookup(fs.root(), "made").unwrap().is_some());
            assert_eq!(names_in_d(fs), replayed);
        });
        // The pair on the disk says the same.
        let side = |name: &str| -> Arc<dyn BlockSource> {
            Arc::new(MemSource::new(std::fs::read(dir.join(name)).unwrap()))
        };
        let fs: Arc<dyn FileSystem> =
            Arc::new(ext::mount_with_journal(side("ext.img"), side("journal.img")).unwrap());
        assert!(fs.lookup(fs.root(), "made").unwrap().is_some());
        drop(sources);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A journal device that goes away takes writing with it, and the volume is read alone.
    #[gpui::test]
    fn a_journal_device_that_goes_ends_writing(cx: &mut gpui::TestAppContext) {
        let (dir, sources, volume, journal) = ext_pair("gone", cx);
        sources.update(cx, |sources, cx| {
            sources.use_second_device(volume, journal, cx);
        });
        cx.run_until_parked();
        sources.update(cx, |sources, cx| sources.enable_writing(volume, cx));
        cx.run_until_parked();
        let written = sources.read_with(cx, |sources, _| {
            Arc::clone(&sources.source(volume).unwrap().fs)
        });
        sources.update(cx, |sources, cx| {
            assert!(sources.is_writing(volume));
            let at = sources
                .disks
                .iter()
                .position(|disk| disk.volumes.contains(&journal))
                .expect("its disk");
            sources.remove_disk_at(at, cx);
        });
        cx.run_until_parked();
        sources.read_with(cx, |sources, cx| {
            assert!(!sources.is_writing(volume));
            assert!(!sources.write_busy.contains(&volume));
            let offer = sources.device_offer(volume).expect("a journal elsewhere");
            assert!(offer.devices.is_empty());
            assert_eq!(offer.current, None);
            assert!(matches!(
                sources.write_offer(volume, cx),
                Some(WriteOffer::Blocked(_))
            ));
            // Read alone again, not through the mount that was written.
            let fs = &sources.source(volume).unwrap().fs;
            assert!(!Arc::ptr_eq(fs, &written));
            // Turning writing on had replayed the journal into the volume.
            assert_eq!(names_in_d(fs), ["base", "moved", "new"]);
        });
        drop(sources);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two volumes that name one journal device (a cloned disk) are not written together: both
    /// would write that device, whether it lies in an image or on a physical disk.
    #[gpui::test]
    fn one_journal_device_is_written_by_one_volume_at_a_time(cx: &mut gpui::TestAppContext) {
        let (dir, sources, volume, journal) = ext_pair("shared", cx);
        std::fs::copy(dir.join("ext.img"), dir.join("clone.img")).unwrap();
        sources.update(cx, |sources, cx| {
            sources.open_image(dir.join("clone.img"), cx);
        });
        cx.run_until_parked();
        let clone = sources.read_with(cx, |sources, _| {
            sources
                .items()
                .iter()
                .find(|source| {
                    source.id != volume
                        && source.id != journal
                        && source.format.as_ref().is_some_and(|f| f.as_ref() == "ext")
                })
                .expect("the clone")
                .id
        });
        for one in [volume, clone] {
            sources.update(cx, |sources, cx| {
                sources.use_second_device(one, journal, cx)
            });
            cx.run_until_parked();
        }
        sources.update(cx, |sources, cx| sources.enable_writing(volume, cx));
        cx.run_until_parked();
        sources.read_with(cx, |sources, cx| {
            assert!(sources.is_writing(volume));
            assert!(matches!(
                sources.write_offer(clone, cx),
                Some(WriteOffer::Blocked(why)) if why.contains("same journal device")
            ));
            let mine = sources.written_places(clone);
            let theirs = sources.written_places(volume);
            assert!(super::super::sets::writes_one_place(mine[1], theirs[1]));
            assert!(!super::super::sets::writes_one_place(mine[0], theirs[0]));
        });
        sources.update(cx, |sources, cx| sources.disable_writing(volume, cx));
        cx.run_until_parked();
        drop(sources);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// For an outside check: writes a folder, through the app's own path, to the pair in
    /// `DISK_ATLAS_XJ_DIR` (`ext.img`, `journal.img`), for `e2fsck -fn -j journal.img ext.img`.
    #[gpui::test]
    #[ignore = "writes the images in DISK_ATLAS_XJ_DIR"]
    fn writes_a_kernel_made_pair_for_e2fsck(cx: &mut gpui::TestAppContext) {
        let dir = PathBuf::from(std::env::var_os("DISK_ATLAS_XJ_DIR").expect("the pair's folder"));
        cx.update(|cx| {
            cx.set_global(Settings::defaults());
            Settings::set(cx, "experimental.enabled", SettingValue::Bool(true));
        });
        let sources = cx.new(Sources::new);
        for name in ["ext.img", "journal.img"] {
            sources.update(cx, |sources, cx| sources.open_image(dir.join(name), cx));
            cx.run_until_parked();
        }
        let (volume, journal) = sources.read_with(cx, |sources, _| {
            let id_of = |found: &dyn Fn(&super::super::Source) -> bool| {
                sources
                    .items()
                    .iter()
                    .find(|source| found(source))
                    .map(|source| source.id)
            };
            let volume =
                id_of(&|source| source.format.as_ref().is_some_and(|f| f.as_ref() == "ext"));
            let journal = id_of(&|source| {
                matches!(&source.availability, Availability::Failed(text)
                    if text.as_ref() == JOURNAL_DEVICE_TEXT)
            });
            (
                volume.expect("the volume"),
                journal.expect("the journal device"),
            )
        });
        sources.update(cx, |sources, cx| {
            sources.use_second_device(volume, journal, cx)
        });
        cx.run_until_parked();
        sources.update(cx, |sources, cx| sources.enable_writing(volume, cx));
        cx.run_until_parked();
        sources.update(cx, |sources, _| {
            let writer = sources
                .writing
                .get(&volume)
                .expect("writing")
                .writer
                .clone();
            let root = sources.source(volume).unwrap().fs.root();
            writer.create_folder(root, "Written by Disk Atlas").unwrap();
        });
        sources.update(cx, |sources, cx| sources.disable_writing(volume, cx));
        cx.run_until_parked();
        sources.read_with(cx, |sources, _| {
            assert!(!sources.is_writing(volume));
            let fs = &sources.source(volume).unwrap().fs;
            assert!(
                fs.lookup(fs.root(), "Written by Disk Atlas")
                    .unwrap()
                    .is_some()
            );
        });
    }

    /// A realtime device inside an encrypted volume is read from its decrypted bytes once that
    /// is unlocked, and locking it again takes the realtime files with it.
    #[gpui::test]
    fn a_realtime_device_inside_an_encrypted_volume_is_read_decrypted(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("disk-atlas-rt-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (data, device) = realtime_images();
        let data = on_disk(&dir, "data.img", &data);
        // What lies on the disk is ciphertext.
        let sealed = dir.join("sealed.img");
        std::fs::write(&sealed, vec![0x5a; 1 << 20]).unwrap();

        let sources = cx.new(Sources::new);
        for path in [&data, &sealed] {
            sources.update(cx, |sources, cx| sources.open_image(path.clone(), cx));
            cx.run_until_parked();
        }
        let (volume, locked) = sources.read_with(cx, |sources, _| {
            let named = |name: &str| {
                sources
                    .items()
                    .iter()
                    .find(|source| source.label.as_ref() == name)
                    .map(|source| source.id)
            };
            let volume = sources
                .items()
                .iter()
                .find(|source| source.format.as_ref().is_some_and(|f| f.as_ref() == "XFS"))
                .expect("the XFS volume")
                .id;
            (volume, named("sealed.img").expect("the sealed image"))
        });
        sources.update(cx, |sources, cx| {
            let used: Arc<dyn disk_atlas_lib::fs::LockedVolume> = Arc::new(Opened);
            sources.locked.push((locked, Arc::clone(&used)));
            let opened = disk_atlas_lib::fs::probe::Unlocked::Raw {
                data: device,
                journal: None,
            };
            sources.finish_unlock(locked, Ok(opened), used, cx);
            assert!(sources.can_lock(locked));
            assert!(!sources.can_open_as_veracrypt(locked));
            let offered = sources.device_offer(volume).expect("a realtime section");
            assert!(offered.devices.iter().any(|(id, _)| *id == locked));
            sources.use_second_device(volume, locked, cx);
        });
        cx.run_until_parked();
        sources.update(cx, |sources, cx| {
            let fs = &sources.source(volume).unwrap().fs;
            assert_eq!(small(fs).unwrap(), b"hello realtime\n");
            sources.relock(locked, cx);
        });
        cx.run_until_parked();
        sources.read_with(cx, |sources, _| {
            let offer = sources.device_offer(volume).unwrap();
            assert_eq!(offer.current, None);
            assert!(!offer.devices.iter().any(|(id, _)| *id == locked));
            assert!(small(&sources.source(volume).unwrap().fs).is_err());
        });
        drop(sources);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
