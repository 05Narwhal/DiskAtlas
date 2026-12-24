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

//! Ejecting a disk (Y6 EJ3): Disk Atlas lets go of everything it has open on it, and keeps what
//! it needs to put it back until the disk is really gone.
//!
//! In three steps. The windows park their tabs on the disk, and its host-side sources (drive
//! letters, folders on them, the disk's volumes) come off the lists, so indexes, size walks and
//! watchers stop. The drive letters are then locked and dismounted, which fails while another
//! program holds a file there. Only then is the disk itself let go and ejected. A refusal at any
//! step puts the sources and the tabs back.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use disk_atlas_lib::error::{Error, Result as EngineResult};
use disk_atlas_lib::io::device;
use gpui::{Context, Entity, WeakEntity};

use super::writing::Closer;
use super::{
    DiskId, EJECT_QUIET, Source, SourceGroup, SourceId, SourceKind, Sources, SourcesEvent,
    eject_error_text,
};
use crate::state::transfer_queue::device_key;
use crate::state::transfers::Transfers;

/// How long an eject tries again while something still holds the disk: what Disk Atlas let go of
/// closes its handles in the background.
const RELEASE_WAIT: Duration = Duration::from_secs(5);
const RETRY_EVERY: Duration = Duration::from_millis(250);

/// A step of an eject, for the windows ([`SourcesEvent::Eject`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EjectStep {
    /// The disk at `disk` is about to go. A window parks its tabs on `park` at Home, to put them
    /// back if the disk stays, and every history forgets `closed`: the images and archives opened
    /// from files on the disk, which stay closed. Several disks can be on their way at once.
    Started {
        disk: PathBuf,
        park: Vec<SourceId>,
        closed: Vec<SourceId>,
    },
    /// The drive letters are locked. Every history forgets the disk's volumes: they hold the
    /// disk itself open.
    Forget(Vec<SourceId>),
    /// The eject of `disk` ended: the tabs parked for it close when it went, and come back when
    /// it did not.
    Ended { disk: PathBuf, ejected: bool },
}

/// A disk the user is ejecting or has just ejected: the poll does not add it back while it is
/// still listed in the same media state.
#[derive(Debug, Clone)]
pub(super) struct Ejected {
    path: PathBuf,
    media_present: bool,
    at: Instant,
    /// The eject has not ended yet.
    pending: bool,
    /// Where the host has the disk's volumes (`device::drive_roots_on`).
    roots: Vec<PathBuf>,
}

impl Ejected {
    /// Whether the poll still leaves this disk alone at `now`.
    pub(super) fn holds_off(&self, now: Instant) -> bool {
        self.pending || now.saturating_duration_since(self.at) < EJECT_QUIET
    }

    /// Whether the eject of the disk at `path` is still under way.
    pub(super) fn is_ejecting(&self, path: &Path) -> bool {
        self.pending && self.path == path
    }
}

/// True when the poll should ignore the listed device `path`: it is being ejected, or was a moment
/// ago and its media state is the one it had then. An optical drive whose disc came out lists as
/// another state, so it shows up again as "No disc".
pub(super) fn is_quiet(
    ejected: &[Ejected],
    path: &Path,
    media_present: bool,
    now: Instant,
) -> bool {
    ejected
        .iter()
        .any(|e| e.path == path && e.media_present == media_present && e.holds_off(now))
}

/// The drive letters and volume paths of the disks being ejected.
pub(super) fn leaving_roots(ejected: &[Ejected], now: Instant) -> impl Iterator<Item = &PathBuf> {
    ejected
        .iter()
        .filter(move |e| e.holds_off(now))
        .flat_map(|e| &e.roots)
}

/// [`leaving_roots`] as [`device_key`] names them, for [`on_drives`].
pub(super) fn leaving_drives(ejected: &[Ejected], now: Instant) -> Vec<String> {
    leaving_roots(ejected, now)
        .map(|root| device_key(root))
        .collect()
}

/// Whether `path` lies on one of `drives` (the [`device_key`]s of drive letters and volume paths).
pub(super) fn on_drives(path: &Path, drives: &[String]) -> bool {
    !drives.is_empty() && drives.contains(&device_key(path))
}

/// `attempt`, tried again for [`RELEASE_WAIT`] while the disk is in use. Blocking.
fn while_in_use<T>(mut attempt: impl FnMut() -> EngineResult<T>) -> EngineResult<T> {
    let until = Instant::now() + RELEASE_WAIT;
    loop {
        match attempt() {
            Err(Error::InUse { .. }) if Instant::now() < until => std::thread::sleep(RETRY_EVERY),
            other => return other,
        }
    }
}

/// The sources an eject took off the lists, to put back if the disk stays.
#[derive(Default)]
struct Shelf {
    /// With their places in the list.
    items: Vec<(usize, Source)>,
    /// Host roots, and whether each is a drive letter.
    roots: Vec<(SourceId, PathBuf, bool)>,
}

/// What an eject carries from step to step.
struct Ejection {
    path: PathBuf,
    label: String,
    optical: bool,
    shelf: Shelf,
    /// The disk's own volumes.
    volumes: Vec<SourceId>,
    /// The images and archives closed for it.
    closed: Vec<SourceId>,
}

impl Sources {
    /// The queue an eject looks into: a disk with a transfer on it is not ejected.
    pub fn watch_transfers(&mut self, transfers: &Entity<Transfers>) {
        self.transfers = Some(transfers.downgrade());
    }

    /// Ejects the disk `id`. Everything Disk Atlas has open on it is closed first (see the module
    /// text); while something is being written or copied it is refused. The caller has asked the
    /// user.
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
        self.ejected.push(Ejected {
            path: path.clone(),
            media_present,
            at: now,
            pending: true,
            roots: Vec::new(),
        });
        // An empty optical drive has nothing open: its tray just opens.
        if optical && !media_present {
            self.open_tray(path, label, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let roots = cx
                .background_executor()
                .spawn(async move { device::drive_roots_on(&target) })
                .await;
            this.update(cx, |this, cx| {
                this.let_go_and_eject(path, label, optical, roots, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Opens the tray of the empty optical drive at `path`.
    fn open_tray(&mut self, path: PathBuf, label: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { device::eject(&target) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => this.settle(&path),
                Err(error) => {
                    tracing::warn!(%error, "could not eject a disk");
                    this.ejected.retain(|e| e.path != path);
                    cx.emit(SourcesEvent::Notice {
                        text: eject_error_text(&label, &error),
                        failed: true,
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    /// The eject of `path` is over: the poll stays off it a little longer.
    fn settle(&mut self, path: &Path) {
        for e in self.ejected.iter_mut().filter(|e| e.path == path) {
            e.pending = false;
            e.at = Instant::now();
        }
    }

    /// The disk at `path`, whose volumes the host has at `roots`: refused while something is
    /// being written, else let go of and ejected.
    fn let_go_and_eject(
        &mut self,
        path: PathBuf,
        label: String,
        optical: bool,
        roots: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let drives: Vec<String> = roots.iter().map(|root| device_key(root)).collect();
        if let Some(text) = self.eject_refusal(&path, &label, &drives, cx) {
            self.ejected.retain(|e| e.path != path);
            cx.emit(SourcesEvent::Notice { text, failed: true });
            cx.notify();
            return;
        }
        for e in self.ejected.iter_mut().filter(|e| e.path == path) {
            e.roots.clone_from(&roots);
        }
        // Writing is closed before the disk goes: the writers are taken now and closed on the
        // background executor ahead of the lock.
        let writers = self.take_writers_of(&self.volumes_leaving(&path, &drives));
        let mut volumes = self
            .disks
            .iter()
            .filter(|disk| disk.group == SourceGroup::Disks && disk.path == path)
            .flat_map(|disk| disk.volumes.iter().copied().chain(disk.whole))
            .collect::<Vec<_>>();
        // The snapshots opened on them read the disk too.
        let snapshots: Vec<SourceId> = self
            .items
            .iter()
            .filter(|source| {
                source
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| volumes.contains(&snapshot.volume))
            })
            .map(|source| source.id)
            .collect();
        volumes.extend(snapshots);
        let closed = self.close_files_on(&drives, cx);
        let mut park: Vec<SourceId> = self
            .host_roots
            .iter()
            .filter(|(_, root)| on_drives(root, &drives))
            .map(|(id, _)| *id)
            .collect();
        park.extend(&volumes);
        cx.emit(SourcesEvent::Eject(EjectStep::Started {
            disk: path.clone(),
            park: park.clone(),
            closed: closed.clone(),
        }));
        let shelf = self.shelve(&park);
        cx.emit(SourcesEvent::Changed);
        cx.emit(SourcesEvent::Notice {
            text: format!("Ejecting {label}\u{2026}"),
            failed: false,
        });
        cx.notify();
        let ejection = Ejection {
            path,
            label,
            optical,
            shelf,
            volumes,
            closed,
        };
        self.lock_and_eject(ejection, writers, cx);
    }

    /// Locks the drive letters, then ejects, each on the background executor.
    fn lock_and_eject(&mut self, ejection: Ejection, writers: Vec<Closer>, cx: &mut Context<Self>) {
        let drives = leaving_drives(&self.ejected, Instant::now());
        cx.spawn(async move |this, cx| {
            let path = ejection.path.clone();
            let locked = cx
                .background_executor()
                .spawn(async move {
                    // The process's own folder keeps a volume busy too.
                    if std::env::current_dir().is_ok_and(|here| on_drives(&here, &drives)) {
                        std::env::set_current_dir(std::env::temp_dir()).ok();
                    }
                    for writer in &writers {
                        writer.close()?;
                    }
                    while_in_use(|| device::lock_for_eject(&path))
                })
                .await;
            let held = this.update(cx, |this, cx| match locked {
                Ok(lock) => Some((lock, this.let_go_of_disk(ejection, cx))),
                Err(error) => {
                    this.put_back(ejection, &error, cx);
                    None
                }
            });
            let Ok(Some((mut lock, ejection))) = held else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { while_in_use(|| lock.eject()) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => this.disk_left(ejection, cx),
                Err(error) => this.put_back(ejection, &error, cx),
            })
            .ok();
        })
        .detach();
    }

    /// The letters are locked: the disk's own volumes are dropped, with all that reads the disk.
    fn let_go_of_disk(&mut self, mut ejection: Ejection, cx: &mut Context<Self>) -> Ejection {
        cx.emit(SourcesEvent::Eject(EjectStep::Forget(
            ejection.volumes.clone(),
        )));
        ejection
            .shelf
            .items
            .retain(|(_, source)| !ejection.volumes.contains(&source.id));
        self.remove_disk(&ejection.path, cx);
        // A set that used this disk holds it open: it must go before the eject.
        self.reassemble(cx);
        cx.emit(SourcesEvent::Changed);
        cx.notify();
        ejection
    }

    /// The disk went: what was shelved is forgotten, as for a disk that was unplugged.
    fn disk_left(&mut self, ejection: Ejection, cx: &mut Context<Self>) {
        self.settle(&ejection.path);
        let roots: Vec<PathBuf> = ejection
            .shelf
            .roots
            .iter()
            .map(|(_, root, _)| root.clone())
            .collect();
        self.unshelve(ejection.shelf);
        let mut gone = ejection.volumes;
        gone.extend(ejection.closed);
        for root in &roots {
            gone.extend(self.remove_host_root(root));
        }
        cx.emit(SourcesEvent::Removed(gone));
        cx.emit(SourcesEvent::Eject(EjectStep::Ended {
            disk: ejection.path,
            ejected: true,
        }));
        cx.emit(SourcesEvent::Changed);
        if !ejection.optical {
            cx.emit(SourcesEvent::Notice {
                text: format!("{} can be removed safely.", ejection.label),
                failed: false,
            });
        }
        cx.notify();
    }

    /// The disk stays: its sources go back on the lists and the windows get their tabs back.
    /// Images and archives that were closed for it stay closed.
    fn put_back(&mut self, ejection: Ejection, error: &Error, cx: &mut Context<Self>) {
        tracing::warn!(%error, "could not eject a disk");
        self.ejected.retain(|e| e.path != ejection.path);
        // Past the lock the disk was dropped already: it is read again.
        let dropped = !self
            .disks
            .iter()
            .any(|disk| disk.group == SourceGroup::Disks && disk.path == ejection.path);
        self.unshelve(ejection.shelf);
        let mut gone = ejection.closed;
        if dropped {
            gone.extend(ejection.volumes);
        }
        if !gone.is_empty() {
            cx.emit(SourcesEvent::Removed(gone));
        }
        cx.emit(SourcesEvent::Eject(EjectStep::Ended {
            disk: ejection.path.clone(),
            ejected: false,
        }));
        cx.emit(SourcesEvent::Changed);
        cx.emit(SourcesEvent::WritingChanged);
        cx.emit(SourcesEvent::Notice {
            text: eject_error_text(&ejection.label, error),
            failed: true,
        });
        cx.notify();
        if dropped {
            self.rescan_disk(ejection.path, false, cx);
        }
    }

    /// The volumes of the disk at `path` and of the images opened from files on `drives`.
    fn volumes_leaving(&self, path: &Path, drives: &[String]) -> Vec<SourceId> {
        self.disks
            .iter()
            .filter(|disk| {
                (disk.group == SourceGroup::Disks && disk.path == path)
                    || (disk.group == SourceGroup::DiskImages && on_drives(&disk.path, drives))
            })
            .flat_map(|disk| disk.volumes.iter().copied().chain(disk.whole))
            .collect()
    }

    /// Why the disk at `path` must not be ejected now, when something is being written to it or
    /// copied from it.
    fn eject_refusal(
        &self,
        path: &Path,
        label: &str,
        drives: &[String],
        cx: &gpui::App,
    ) -> Option<String> {
        let volumes = self.volumes_leaving(path, drives);
        if self.disc_is_burning(path) || volumes.iter().any(|id| self.write_busy.contains(id)) {
            return Some(format!(
                "{label} is still being written. Eject it when that is done."
            ));
        }
        let mut devices = drives.to_vec();
        devices.push(device_key(path));
        let transfers = self.transfers.as_ref().and_then(WeakEntity::upgrade)?;
        transfers.read(cx).uses(&devices).then(|| {
            format!(
                "A transfer on {label} is not finished. Let it finish or cancel it, then eject."
            )
        })
    }

    /// Closes the images and archives opened from files on `drives`: they hold those files open.
    /// Returns the ids of the sources that went.
    fn close_files_on(&mut self, drives: &[String], cx: &mut Context<Self>) -> Vec<SourceId> {
        let mut gone = Vec::new();
        while let Some(at) = self
            .disks
            .iter()
            .position(|disk| disk.group == SourceGroup::DiskImages && on_drives(&disk.path, drives))
        {
            gone.extend(self.remove_disk_at(at, cx));
        }
        let archives: Vec<SourceId> = self
            .items
            .iter()
            .filter(|source| {
                matches!(&source.kind, SourceKind::Archive { path } if on_drives(path, drives))
            })
            .map(|source| source.id)
            .collect();
        self.archives.retain(|(id, _)| !archives.contains(id));
        self.items.retain(|source| !archives.contains(&source.id));
        gone.extend(archives);
        gone
    }

    /// Takes the sources `ids` off the lists, keeping what is needed to put them back with the
    /// same ids.
    fn shelve(&mut self, ids: &[SourceId]) -> Shelf {
        let mut shelf = Shelf::default();
        for (index, source) in std::mem::take(&mut self.items).into_iter().enumerate() {
            if ids.contains(&source.id) {
                shelf.items.push((index, source));
            } else {
                self.items.push(source);
            }
        }
        for (id, root) in std::mem::take(&mut self.host_roots) {
            if ids.contains(&id) {
                let drive = self.drive_roots.contains(&root);
                self.paths.retain(|have| have != &root);
                self.drive_roots.retain(|have| have != &root);
                shelf.roots.push((id, root, drive));
            } else {
                self.host_roots.push((id, root));
            }
        }
        shelf
    }

    /// Puts back what [`Self::shelve`] took.
    fn unshelve(&mut self, shelf: Shelf) {
        for (index, source) in shelf.items {
            self.items.insert(index.min(self.items.len()), source);
        }
        for (id, root, drive) in shelf.roots {
            self.paths.push(root.clone());
            if drive {
                self.drive_roots.push(root.clone());
            }
            self.host_roots.push((id, root));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[test]
    fn the_poll_ignores_an_ejected_disk_until_its_media_changes_or_time_passes() {
        let start = Instant::now();
        let ejected = |pending| {
            [Ejected {
                path: PathBuf::from("d1"),
                media_present: true,
                at: start,
                pending,
                roots: vec![PathBuf::from("e:\\")],
            }]
        };
        let soon = start + Duration::from_secs(1);
        let done = ejected(false);
        assert!(is_quiet(&done, Path::new("d1"), true, soon));
        assert!(!is_quiet(&done, Path::new("d1"), false, soon));
        assert!(!is_quiet(&done, Path::new("d2"), true, soon));
        assert!(!is_quiet(&done, Path::new("d1"), true, start + EJECT_QUIET));
        assert!(leaving_drives(&done, start + EJECT_QUIET).is_empty());
        // An eject that is slow keeps the poll off the disk for as long as it takes.
        let pending = ejected(true);
        let late = start + EJECT_QUIET * 3;
        assert!(is_quiet(&pending, Path::new("d1"), true, late));
        assert_eq!(leaving_drives(&pending, late).len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_path_is_on_a_drive_however_it_is_spelled() {
        let drives = [
            device_key(Path::new(r"E:\")),
            device_key(Path::new(r"\\?\Volume{AbC}\")),
        ];
        for on in [r"E:\", r"e:\games\x.img", r"\\?\E:\x", r"\\?\volume{abc}\y"] {
            assert!(on_drives(Path::new(on), &drives), "{on}");
        }
        for off in [r"C:\", r"\\server\e\x", r"\\?\Volume{other}\", "relative"] {
            assert!(!on_drives(Path::new(off), &drives), "{off}");
        }
        assert!(!on_drives(Path::new("relative"), &[]));
    }

    #[gpui::test]
    fn shelved_sources_come_back_as_they_were(cx: &mut TestAppContext) {
        let scratch = |name: &str| {
            let dir =
                std::env::temp_dir().join(format!("atlas-eject-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch folder");
            dir
        };
        let (one, two) = (scratch("one"), scratch("two"));
        let sources = cx.new(Sources::new);
        sources.update(cx, |sources, cx| {
            let first = sources.add_host_for_test(one.clone(), cx).expect("first");
            let second = sources.add_host_for_test(two.clone(), cx).expect("second");
            let listed = |sources: &Sources| -> Vec<SourceId> {
                sources.items.iter().map(|source| source.id).collect()
            };
            let before = listed(sources);
            let shelf = sources.shelve(&[first]);
            assert!(sources.source(first).is_none());
            assert!(sources.host_root(first).is_none());
            assert!(!sources.paths.contains(&one));
            assert!(sources.source(second).is_some());
            sources.unshelve(shelf);
            assert_eq!(listed(sources), before);
            assert_eq!(sources.host_root(first), Some(one.as_path()));
            assert!(sources.paths.contains(&one));
        });
        std::fs::remove_dir_all(&one).ok();
        std::fs::remove_dir_all(&two).ok();
    }
}
