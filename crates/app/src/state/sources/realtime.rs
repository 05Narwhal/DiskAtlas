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

//! XFS realtime devices (Y5 L3). A volume with a realtime section keeps the data of its realtime
//! files on a second device. That device carries no superblock, so it cannot be found: the person
//! picks it in the volume's menu, among the volumes no format recognises that are large enough.
//! Both are opened again, for reading only, and the volume takes the new filesystem.

use std::sync::Arc;

use disk_atlas_lib::error::{Error, Result as EngineResult};
use disk_atlas_lib::fs::{FileSystem, xfs};
use disk_atlas_lib::io::block::{BlockSource, Slice};
use disk_atlas_lib::io::cache::ChunkCache;
use disk_atlas_lib::mac::sidecar_fs::SidecarFs;
use gpui::{Context, SharedString};

use super::writing::{WriteTarget, open_disk_read};
use super::{Availability, SourceId, SourceKind, Sources, SourcesEvent, cached};
use crate::state::device_access::DeviceAccess;
use disk_atlas_lib::ipc::HelperSession;

/// What a volume with a realtime section needs, and what was picked for it.
pub(super) struct Realtime {
    pub(super) volume: SourceId,
    /// The bytes the volume is read from when they are not the disk's own: an unlocked
    /// volume's decrypted bytes.
    pub(super) data: Option<Arc<dyn BlockSource>>,
    /// Bytes the realtime section takes on its device.
    pub(super) bytes: u64,
    /// The volume in use as the device.
    pub(super) device: Option<SourceId>,
    /// The number of the latest pick: an earlier one that finishes later is dropped.
    pub(super) request: u64,
}

/// What the volume's menu offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeOffer {
    /// The volumes that can be the device, with what the menu calls them.
    pub devices: Vec<(SourceId, SharedString)>,
    /// The one in use.
    pub current: Option<SourceId>,
}

/// Opens `target`'s own bytes for reading. Blocking.
fn open_volume(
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
    /// Records that the volume `id` (`label`) keeps files on a realtime device of `bytes` bytes,
    /// and says so. `data` is what it is read from when that is not the disk's own bytes.
    pub(super) fn need_realtime(
        &mut self,
        id: SourceId,
        data: Option<Arc<dyn BlockSource>>,
        bytes: u64,
        label: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.realtime.retain(|need| need.volume != id);
        self.realtime.push(Realtime {
            volume: id,
            data,
            bytes,
            device: None,
            request: 0,
        });
        cx.emit(SourcesEvent::Notice {
            text: format!(
                "Some files of \u{201c}{label}\u{201d} are on another device: right-click it, \
                 Realtime device."
            ),
            failed: false,
        });
    }

    /// What the menu of `id` offers for its realtime device; `None` for a volume without a
    /// realtime section.
    pub fn realtime_offer(&self, id: SourceId) -> Option<RealtimeOffer> {
        let need = self.realtime.iter().find(|need| need.volume == id)?;
        let devices = self
            .items
            .iter()
            .filter(|source| source.id != id && source.snapshot.is_none())
            .filter(|source| {
                matches!(&source.availability, Availability::Unsupported { format } if format.as_str() == "Unknown")
            })
            .filter_map(|source| {
                let SourceKind::Volume { disk, len, .. } = source.kind else {
                    return None;
                };
                if len < need.bytes {
                    return None;
                }
                let size = crate::format::size(len);
                let name = match self.disk(disk) {
                    Some(disk) if disk.label != source.label => {
                        format!("{} on {} ({size})", source.label, disk.label)
                    }
                    _ => format!("{} ({size})", source.label),
                };
                Some((source.id, SharedString::from(name)))
            })
            .collect();
        Some(RealtimeOffer {
            devices,
            current: need.device,
        })
    }

    /// Reads the realtime files of the volume `id` from the volume `device`. Both are opened on
    /// the background executor; a footer line says how it went.
    pub fn use_realtime_device(&mut self, id: SourceId, device: SourceId, cx: &mut Context<Self>) {
        let (Some(data), Some(realtime)) = (self.read_target(id), self.read_target(device)) else {
            return;
        };
        let Some(need) = self.realtime.iter_mut().find(|need| need.volume == id) else {
            return;
        };
        need.request = need.request.wrapping_add(1);
        let request = need.request;
        let unlocked = need.data.clone();
        let helper = DeviceAccess::live_session(cx);
        let cache = Arc::clone(&self.cache);
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move {
                    let data = match unlocked {
                        Some(data) => data,
                        None => open_volume(&data, helper.clone(), &cache)?,
                    };
                    let realtime = open_volume(&realtime, helper, &cache)?;
                    let fs = xfs::mount_with_realtime(data, Some(realtime))?;
                    Ok::<Arc<dyn FileSystem>, Error>(Arc::new(fs))
                })
                .await;
            this.update(cx, |this, cx| {
                this.finish_realtime(id, device, request, opened, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Where the bytes of the volume `id` lie.
    fn read_target(&self, id: SourceId) -> Option<WriteTarget> {
        let source = self.source(id)?;
        let SourceKind::Volume { disk, .. } = source.kind else {
            return None;
        };
        let disk = self.disk(disk)?;
        Some(self.fresh_mount_of(source, disk, None, false).target)
    }

    fn finish_realtime(
        &mut self,
        id: SourceId,
        device: SourceId,
        request: u64,
        opened: EngineResult<Arc<dyn FileSystem>>,
        cx: &mut Context<Self>,
    ) {
        let name = self.source(device).map(|source| source.label.clone());
        let merge_sidecars = cx
            .try_global::<crate::state::settings::Settings>()
            .is_none_or(|settings| settings.bool_of("merge_sidecars"));
        // The volume or the device was removed, or another device was picked since.
        let Some(need) = self
            .realtime
            .iter_mut()
            .find(|need| need.volume == id && need.request == request)
        else {
            return;
        };
        let (Some(source), Some(name)) =
            (self.items.iter_mut().find(|source| source.id == id), name)
        else {
            return;
        };
        let fs = match opened {
            Ok(fs) if merge_sidecars => SidecarFs::wrap(fs),
            Ok(fs) => fs,
            Err(error) => {
                tracing::warn!(%error, "a realtime device could not be used");
                cx.emit(SourcesEvent::Notice {
                    text: format!(
                        "\u{201c}{name}\u{201d} cannot be the realtime device ({error})."
                    ),
                    failed: true,
                });
                return;
            }
        };
        need.device = Some(device);
        source.fs = Arc::clone(&fs);
        let label = source.label.clone();
        self.swap_fs_in_windows(id, &fs, cx);
        cx.emit(SourcesEvent::Reread(id));
        cx.emit(SourcesEvent::Changed);
        cx.emit(SourcesEvent::Notice {
            text: format!(
                "\u{201c}{name}\u{201d} is now the realtime device of \u{201c}{label}\u{201d}. Files \
                 look wrong? Pick another."
            ),
            failed: false,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};

    use atlas_xfs::test_image::{Sparse, realtime_images};
    use disk_atlas_lib::fs::Stream;
    use gpui::AppContext as _;

    use super::*;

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
            let offer = sources.realtime_offer(volume).expect("a realtime section");
            let offered: Vec<SourceId> = offer.devices.iter().map(|(id, _)| *id).collect();
            assert!(offered.contains(&picked));
            assert!(!offered.contains(&volume));
            assert!(!offered.contains(&named("short.img").expect("the short image")));
            assert_eq!(offer.current, None);
            assert_eq!(sources.realtime_offer(picked), None);
            assert!(small(&sources.source(volume).unwrap().fs).is_err());
            (volume, picked)
        });

        sources.update(cx, |sources, cx| {
            sources.use_realtime_device(volume, picked, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let sources = sources.read(cx);
            let fs = &sources.source(volume).unwrap().fs;
            assert_eq!(small(fs).unwrap(), b"hello realtime\n");
            assert_eq!(
                sources.realtime_offer(volume).unwrap().current,
                Some(picked)
            );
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
            assert!(sources.realtime_offer(volume).is_some());
            sources.use_realtime_device(volume, picked, cx);
        });
        cx.run_until_parked();
        sources.update(cx, |sources, cx| {
            let fs = &sources.source(volume).unwrap().fs;
            assert_eq!(small(fs).unwrap(), b"hello realtime\n");
            sources.relock(volume, cx);
            assert_eq!(sources.realtime_offer(volume), None);
        });
        drop(sources);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
