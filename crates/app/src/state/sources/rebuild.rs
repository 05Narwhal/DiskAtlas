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

//! Writing a SquashFS or cramfs image (`y4-writers.md` 8.3, Y4 B5): these formats are not
//! changed in place. Enable writing mounts a [`PendingFs`] over a read mount of the image; the
//! explorer writes to it as to any volume and every change is recorded and shown at once.
//! **Apply** rebuilds the image file beside the original with the recorded changes and
//! replaces it in one step; **Discard** forgets them. Turning writing off, ejecting and closing
//! refuse while changes are recorded (the view's `close` says so), so nothing is lost or
//! written without Apply.

use disk_atlas_lib::fs::pending::PendingFs;
use disk_atlas_lib::fs::rebuild::{RebuildFormat, remove_stale};
use disk_atlas_lib::image::{self, ImageFormat};

use super::writing::{WriteTarget, reopen_read_only, write_error_text};
use super::{
    Arc, Content, Context, FileSystem, PortableWriter, SourceId, SourceKind, Sources, SourcesEvent,
};
use crate::state::hfs_writer::ReadHold;

/// Why the image of `target` cannot be rebuilt, before the question: only a raw image file
/// that is the volume and nothing else (a rebuild writes a bare image over the file, which
/// would throw away a container's format or the other partitions). Reads only.
pub(super) fn refusal(target: &WriteTarget) -> Option<String> {
    let name = target.format;
    match image::detect(&target.path) {
        Ok(ImageFormat::Raw) => {}
        Ok(_) => {
            return Some(format!(
                "Only a plain {name} image file can be written: this one is inside another \
                 image format"
            ));
        }
        Err(error) => return Some(write_error_text(&error)),
    }
    let file_len = match std::fs::metadata(&target.path) {
        Ok(meta) => meta.len(),
        Err(error) => return Some(error.to_string()),
    };
    if target.start != 0 || target.len != file_len {
        return Some(format!(
            "Only a {name} image file that holds the volume alone can be written: this one \
             has other parts"
        ));
    }
    None
}

/// The question and the detail of the alert before writing to a SquashFS or cramfs image is
/// enabled: nothing is written until Apply, which rewrites the whole file.
pub(super) fn confirm_text(label: &str, format: RebuildFormat) -> (String, String) {
    if format == RebuildFormat::Udf {
        return (
            format!("Enable writing to \u{201c}{label}\u{201d}?"),
            format!(
                "A disc is not changed as you go. Disk Atlas keeps your changes in a list and \
                 shows them at once.\n\n{}",
                format.confirmation()
            ),
        );
    }
    (
        format!("Enable writing to \u{201c}{label}\u{201d}?"),
        format!(
            "{} images are not changed in place. Disk Atlas keeps your changes in a list and \
             shows them at once; nothing is written until you press Apply.\n\n{}",
            format.name(),
            format.confirmation()
        ),
    )
}

/// The format a mounted rebuild format is probed as.
fn content_of(format: RebuildFormat) -> Content {
    match format {
        RebuildFormat::Squashfs => Content::Squashfs,
        RebuildFormat::Cramfs => Content::Cramfs,
        RebuildFormat::Udf => Content::Udf,
    }
}

/// After a rebuild: the volume is the whole new file, whose length changed. Mounts the
/// pending view over it and gives the new length. Blocking.
fn reopen_after_rebuild(
    target: &WriteTarget,
    format: RebuildFormat,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
) -> Result<(Arc<PendingFs>, u64), String> {
    let len = std::fs::metadata(&target.path)
        .map_err(|e| e.to_string())?
        .len();
    let target = WriteTarget {
        len,
        ..target.clone()
    };
    Ok((open_view(&target, format, cache)?, len))
}

/// Mounts the image read-only from fresh bytes with the pending view over it. Blocking.
fn open_view(
    target: &WriteTarget,
    format: RebuildFormat,
    cache: &Arc<disk_atlas_lib::io::cache::ChunkCache>,
) -> Result<Arc<PendingFs>, String> {
    // The view records changes by path; the sidecar merge would hide `._` files it cannot
    // record, so the view is over the image as it is.
    let base = reopen_read_only(target, content_of(format), None, cache, false)?;
    Ok(Arc::new(PendingFs::new(base, format)))
}

impl Sources {
    /// Whether `id` is a SquashFS or cramfs image under write (its reader and its pending
    /// views give the same folders different node ids).
    pub(super) fn rebuilt_image(&self, id: SourceId) -> bool {
        self.writing
            .get(&id)
            .is_some_and(|writing| writing.rebuild.is_some())
    }

    /// Why the disk with `volumes` cannot be ejected or closed yet: one of them is an image
    /// with changes waiting for Apply.
    pub(super) fn pending_eject_refusal(&self, volumes: &[SourceId]) -> Option<String> {
        volumes.iter().find_map(|id| {
            let n = self.writing.get(id)?.rebuild.as_ref()?.pending();
            (n > 0).then(|| {
                format!(
                    "\u{201c}{}\u{201d} has {n} change{} not applied yet: apply or discard {} \
                     first.",
                    self.write_label(*id).unwrap_or_default(),
                    if n == 1 { "" } else { "s" },
                    if n == 1 { "it" } else { "them" },
                )
            })
        })
    }

    /// Experimental features went off: the changes recorded on `id` are discarded (the image
    /// is untouched), with a notice naming how many, so writing can be turned off.
    pub(super) fn drop_pending_when_experimental_goes(
        &mut self,
        id: SourceId,
        cx: &mut Context<Self>,
    ) {
        if self.write_busy.contains(&id) {
            return;
        }
        let Some(view) = self.writing.get(&id).and_then(|w| w.rebuild.clone()) else {
            return;
        };
        let n = view.pending();
        if n == 0 {
            return;
        }
        view.discard();
        cx.emit(SourcesEvent::Notice {
            text: format!(
                "{n} change{} to \u{201c}{}\u{201d} {} discarded because Experimental features \
                 was turned off. The image is unchanged.",
                if n == 1 { "" } else { "s" },
                self.write_label(id).unwrap_or_default(),
                if n == 1 { "was" } else { "were" },
            ),
            failed: true,
        });
    }

    /// Turns writing on for the SquashFS or cramfs image `id` (after the question): a
    /// `.rebuild` a crash left is removed and the pending view is mounted.
    pub(super) fn enable_rebuild(
        &mut self,
        id: SourceId,
        target: WriteTarget,
        format: RebuildFormat,
        cx: &mut Context<Self>,
    ) {
        let cache = Arc::clone(&self.cache);
        self.write_busy.insert(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let opened = cx
                .background_executor()
                .spawn(async move {
                    match remove_stale(&target.path) {
                        Ok(true) => tracing::info!("removed a .rebuild left by a crash"),
                        Ok(false) => {}
                        Err(error) => tracing::warn!(%error, "a stale .rebuild stays"),
                    }
                    open_view(&target, format, &cache)
                })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                match opened {
                    Ok(view) => {
                        let fs: Arc<dyn FileSystem> = view.clone();
                        this.finish_enable(id, fs, content_of(format), Vec::new(), cx);
                        if let Some(writing) = this.writing.get_mut(&id) {
                            writing.rebuild = Some(view);
                        }
                    }
                    Err(text) => {
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Could not enable writing to \u{201c}{label}\u{201d}: {text}"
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
}

/// What the pending-changes bar shows for an image under write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingState {
    /// Changes waiting for Apply (or Burn).
    pub count: usize,
    /// An Apply is building the new image.
    pub applying: bool,
    /// The source is a disc: the action is Burn, and a running burn has these numbers.
    pub disc: Option<Option<super::BurnView>>,
    /// A disc's choices before Burn (Finish disc, Verify, Eject).
    pub options: Option<super::DiscOptions>,
}

impl Sources {
    /// The bar's state for `id`: `None` when it is not a rebuilt image under write, or has no
    /// changes and no Apply running.
    pub fn pending_state(&self, id: SourceId) -> Option<PendingState> {
        let count = self.pending_changes(id)?;
        let applying = self.write_busy.contains(&id);
        let disc = self.is_disc(id).then(|| self.burn_view(id));
        (count > 0 || applying).then_some(PendingState {
            count,
            applying,
            disc,
            options: self.disc_options(id),
        })
    }

    /// The number of changes waiting for Apply on `id`, `None` when it is not a rebuilt image
    /// under write (the pending-changes bar shows itself for `Some`).
    pub fn pending_changes(&self, id: SourceId) -> Option<usize> {
        self.writing
            .get(&id)?
            .rebuild
            .as_ref()
            .map(|view| view.pending())
    }

    /// The changes waiting for Apply on every image under write, and how many images hold them
    /// (the quit question).
    pub fn pending_total(&self) -> (usize, usize) {
        self.writing
            .values()
            .filter_map(|writing| writing.rebuild.as_ref())
            .map(|view| view.pending())
            .filter(|n| *n > 0)
            .fold((0, 0), |(changes, images), n| (changes + n, images + 1))
    }

    /// The text of the question before Apply.
    pub fn apply_question(&self, id: SourceId) -> Option<(String, String)> {
        if self.is_disc(id) {
            return self.burn_question(id);
        }
        let view = self.writing.get(&id)?.rebuild.as_ref()?;
        let label = self.write_label(id)?;
        let n = view.pending();
        Some((
            format!(
                "Apply {n} change{} to \u{201c}{label}\u{201d}?",
                if n == 1 { "" } else { "s" }
            ),
            view.format().confirmation().to_owned(),
        ))
    }

    /// Forgets the changes recorded on `id` (the bar's Discard): the image shows as it is.
    pub fn discard_changes(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.write_busy.contains(&id) {
            return;
        }
        let Some(view) = self.writing.get(&id).and_then(|w| w.rebuild.clone()) else {
            return;
        };
        view.discard();
        self.forget_changed_sources(id);
        let fs: Arc<dyn FileSystem> = view;
        self.swap_fs_in_windows(id, &fs, cx);
        cx.emit(SourcesEvent::WritingChanged);
        cx.notify();
    }

    /// Rebuilds the image of `id` with the recorded changes (after the user said yes), then
    /// shows the new image with writing still on and nothing pending. The build runs on the
    /// background executor while the view stays readable; changes are refused meanwhile. On a
    /// failure the original is whole and the list is kept.
    pub fn apply_changes(&mut self, id: SourceId, cx: &mut Context<Self>) {
        if self.write_busy.contains(&id) {
            return;
        }
        // A disc is not rebuilt: Burn streams the list to the drive.
        if self.is_disc(id) {
            self.burn_changes(id, cx);
            return;
        }
        let (Some(view), Some(target)) = (
            self.writing.get(&id).and_then(|w| w.rebuild.clone()),
            self.write_target(id),
        ) else {
            return;
        };
        if view.pending() == 0 {
            return;
        }
        let format = view.format();
        let cache = Arc::clone(&self.cache);
        view.set_applying(true);
        let changes = view.changes();
        self.write_busy.insert(id);
        cx.emit(SourcesEvent::WritingChanged);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let label = target.label.clone();
            let count = changes.len();
            let old = Arc::clone(&view);
            let done = cx
                .background_executor()
                .spawn(async move {
                    let started = std::time::Instant::now();
                    format
                        .rebuild(&target.path, &changes)
                        .map_err(|e| (false, write_error_text(&e)))?;
                    tracing::info!(
                        changes = count,
                        ms = started.elapsed().as_millis() as u64,
                        "image rebuilt"
                    );
                    // The file is the new image now: the old list must not be applied again.
                    old.discard();
                    reopen_after_rebuild(&target, format, &cache).map_err(|text| (true, text))
                })
                .await;
            this.update(cx, |this, cx| {
                this.write_busy.remove(&id);
                let text = match done {
                    Ok((new, len)) => {
                        view.set_applying(false);
                        this.replace_view(id, new, len, cx);
                        cx.emit(SourcesEvent::VolumeWritten(id));
                        cx.emit(SourcesEvent::Notice {
                            text: format!(
                                "Applied {count} change{} to \u{201c}{label}\u{201d}.",
                                if count == 1 { "" } else { "s" }
                            ),
                            failed: false,
                        });
                        None
                    }
                    // The old view stays frozen: it reads the old bytes, and a change recorded
                    // there would be applied by stale paths to the new file.
                    Err((true, text)) => Some(format!(
                        "The changes were applied to \u{201c}{label}\u{201d}, but it could not \
                         be read again: {text}. Close the image and open it again."
                    )),
                    Err((false, text)) => {
                        view.set_applying(false);
                        Some(format!(
                            "Could not apply the changes to \u{201c}{label}\u{201d}: {text}. \
                             The image is unchanged and the changes are kept."
                        ))
                    }
                };
                if let Some(text) = text {
                    cx.emit(SourcesEvent::Notice { text, failed: true });
                }
                // Experimental went off while the image was rebuilt (that skipped this busy
                // source): writing goes off now, the list with it.
                if !super::writing::experimental_on(cx) {
                    this.drop_pending_when_experimental_goes(id, cx);
                    this.disable_writing(id, cx);
                }
                cx.emit(SourcesEvent::WritingChanged);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Puts the pending view `view` (over the rebuilt image, `len` bytes) in place of the old
    /// one.
    pub(super) fn replace_view(
        &mut self,
        id: SourceId,
        view: Arc<PendingFs>,
        len: u64,
        cx: &mut Context<Self>,
    ) {
        let fs: Arc<dyn FileSystem> = view.clone();
        let Some(writer) = PortableWriter::hfs(Arc::clone(&fs)) else {
            return;
        };
        let Some(writing) = self.writing.get_mut(&id) else {
            return;
        };
        writing.writer = writer;
        writing.rebuild = Some(view);
        let mut disk = None;
        if let Some(source) = self.items.iter_mut().find(|source| source.id == id) {
            ReadHold::carry(&source.fs, &fs);
            source.fs = Arc::clone(&fs);
            // The volume is the whole image file (`refusal`), which has a new length.
            if let SourceKind::Volume {
                disk: on, len: l, ..
            } = &mut source.kind
            {
                *l = len;
                disk = Some(*on);
            }
        }
        if let Some(disk) = disk.and_then(|d| self.disks.iter_mut().find(|x| x.id == d)) {
            disk.size = len;
        }
        self.swap_fs_in_windows(id, &fs, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::hfs_writer::HfsWriter;
    use disk_atlas_lib::fs::{DirBatch, DirProgress, NodeId, NodeKind, Stream};
    use disk_atlas_lib::io::file::FileSource;
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("atlas-app-rebuild-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mount(image: &Path, format: RebuildFormat) -> Arc<dyn FileSystem> {
        let bytes = Arc::new(FileSource::open(image).unwrap());
        match format {
            RebuildFormat::Squashfs => {
                Arc::new(disk_atlas_lib::fs::squashfs::mount(bytes).unwrap())
            }
            RebuildFormat::Cramfs => Arc::new(disk_atlas_lib::fs::cramfs::mount(bytes).unwrap()),
            RebuildFormat::Udf => unreachable!("a disc has no image file"),
        }
    }

    fn list(fs: &dyn FileSystem, dir: NodeId) -> Vec<(String, NodeId, NodeKind)> {
        let mut stream = fs.read_dir(dir).unwrap();
        let mut batch = DirBatch::new();
        let mut out = Vec::new();
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, 64).unwrap();
            out.extend(batch.iter().map(|e| (e.name.to_owned(), e.node, e.kind)));
            if progress == DirProgress::Done {
                break;
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The lines `b5/manifest.py` (tree) and `b5/manifest-x.py` (attributes) print.
    fn manifest(fs: &dyn FileSystem, dir: NodeId, rel: &str, out: &mut String, xs: &mut String) {
        let crc = disk_atlas_lib::fs::cramfs::crc32;
        for (name, node, kind) in list(fs, dir) {
            let path = format!("{rel}/{name}");
            let meta = fs.metadata(node).unwrap();
            let mode = meta.owner.map_or(0, |o| o.mode) & 0o7777;
            let mut attrs = fs.xattrs(node).unwrap_or_default();
            attrs.sort_by(|a, b| a.name.cmp(&b.name));
            for a in attrs {
                let v = fs.read_xattr(node, &a.name, 1 << 24).unwrap().unwrap();
                writeln!(xs, "x {path} {} {} {:08x}", a.name, v.len(), crc(0, &v)).unwrap();
            }
            match kind {
                NodeKind::Directory => {
                    writeln!(out, "d {path} {mode:o}").unwrap();
                    manifest(fs, node, &path, out, xs);
                }
                NodeKind::Symlink => {
                    writeln!(out, "l {path} {}", meta.link_target.unwrap()).unwrap();
                }
                NodeKind::File => {
                    let src = fs.open(node, Stream::Data).unwrap();
                    let mut data = vec![0u8; usize::try_from(src.len()).unwrap()];
                    src.read_at(0, &mut data).unwrap();
                    writeln!(
                        out,
                        "f {path} {mode:o} {} {:08x}",
                        data.len(),
                        crc(0, &data)
                    )
                    .unwrap();
                }
                NodeKind::Other => writeln!(out, "o {path}").unwrap(),
            }
        }
    }

    fn manifest_of(fs: &dyn FileSystem) -> (String, String) {
        let (mut out, mut xs) = (String::new(), String::new());
        manifest(fs, fs.root(), "", &mut out, &mut xs);
        (out, xs)
    }

    /// Host files to copy in: one spanning blocks with a tail, a folder with a file and an
    /// empty folder.
    fn host_files(dir: &Path) -> Vec<PathBuf> {
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(dir.join("host.bin"), big).unwrap();
        let folder = dir.join("hostdir");
        std::fs::create_dir_all(folder.join("empty")).unwrap();
        std::fs::write(
            folder.join("inner.txt"),
            b"inner file from the host\n".repeat(200),
        )
        .unwrap();
        vec![dir.join("host.bin"), folder]
    }

    /// The explorer's own write path (`HfsWriter`: copy in, new folder, rename and move, copy
    /// within, delete) on the pending view of `image`, then Apply. Returns the view's manifest
    /// before Apply and the rebuilt image's after it.
    fn drive(
        image: &Path,
        format: RebuildFormat,
        host: &[PathBuf],
    ) -> ((String, String), (String, String)) {
        let view = Arc::new(PendingFs::new(mount(image, format), format));
        let fs: Arc<dyn FileSystem> = view.clone();
        let w = HfsWriter::new(Arc::clone(&fs)).unwrap();
        let root = fs.root();
        let before = list(fs.as_ref(), root);
        let report = w.copy_in(root, host, &|_| true).unwrap();
        assert_eq!(report.names.len(), host.len());
        let made = w.create_folder(root, "New folder").unwrap();
        let files: Vec<_> = before.iter().filter(|e| e.2 == NodeKind::File).collect();
        let folders: Vec<_> = before
            .iter()
            .filter(|e| e.2 == NodeKind::Directory)
            .collect();
        if let Some((name, node, _)) = files.first() {
            w.rename(*node, made, &format!("moved-{name}")).unwrap();
        }
        if let Some((name, node, _)) = folders.first() {
            w.copy_within(made, &[(*node, name.clone())], &|_| true)
                .unwrap();
        }
        if let Some((_, node, _)) = files.get(1) {
            w.delete(&[*node]).unwrap();
        }
        if let Some((_, node, _)) = folders.get(1) {
            w.delete(&[*node]).unwrap();
        }
        assert!(view.pending() > 0);
        let seen = manifest_of(fs.as_ref());
        // Closing with changes pending is refused: the list stays.
        assert!(w.close().is_err());
        format.rebuild(image, &view.changes()).unwrap();
        view.discard();
        w.close().unwrap();
        (seen, manifest_of(mount(image, format).as_ref()))
    }

    #[test]
    fn changes_made_through_the_explorers_writer_are_in_the_rebuilt_image() {
        let dir = scratch("drive");
        let host = host_files(&dir);
        let sq = dir.join("a.sqfs");
        std::fs::write(
            &sq,
            atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
        )
        .unwrap();
        let cr = dir.join("a.cramfs");
        std::fs::write(&cr, atlas_cramfs::testkit::image(&Default::default())).unwrap();
        for (image, format) in [(sq, RebuildFormat::Squashfs), (cr, RebuildFormat::Cramfs)] {
            let (seen, rebuilt) = drive(&image, format, &host);
            assert_eq!(seen, rebuilt, "{format:?}");
            assert!(
                rebuilt.0.contains("f /host.bin 644 300000") || rebuilt.0.contains("f /host.bin ")
            );
            assert!(rebuilt.0.contains("d /hostdir/empty "));
            assert!(rebuilt.0.contains("d /New folder "));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A disc's change list has no bin (`enable_disc` sets it): a bin folder would be burned
    /// with the rest, for good on a write-once disc. Delete then records a removal.
    #[test]
    fn a_binless_writer_does_not_offer_the_bin() {
        let dir = scratch("binless");
        let sq = dir.join("a.sqfs");
        std::fs::write(
            &sq,
            atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
        )
        .unwrap();
        let fs: Arc<dyn FileSystem> = Arc::new(PendingFs::new(
            mount(&sq, RebuildFormat::Squashfs),
            RebuildFormat::Squashfs,
        ));
        let w = HfsWriter::new(fs).unwrap();
        assert!(w.can_trash());
        w.set_binless();
        assert!(!w.can_trash());
        assert!(w.can_delete());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every B0 image changed through the explorer's writer and rebuilt, with our manifest of
    /// the result, under `b5/app-chg` for `b5/changes-check.sh b5/app-chg` (WSL, as root).
    #[test]
    #[ignore = "needs the B0 images; writes under X:/disk-atlas-testing/y4-b/b5/app-chg"]
    fn b0_images_changed_through_the_explorers_writer() {
        let base = Path::new("X:/disk-atlas-testing/y4-b");
        let out = base.join("b5/app-chg");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let host_dir = scratch("b0-host");
        let host = host_files(&host_dir);
        let mut n = 0;
        for (sub, ext, format) in [
            ("squashfs", "sqfs", RebuildFormat::Squashfs),
            ("cramfs", "cramfs", RebuildFormat::Cramfs),
        ] {
            let mut images: Vec<_> = std::fs::read_dir(base.join("images").join(sub))
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == ext))
                .collect();
            images.sort();
            for src in images {
                let name = src.file_name().unwrap().to_string_lossy().into_owned();
                let image = out.join(&name);
                std::fs::copy(&src, &image).unwrap();
                let (seen, rebuilt) = drive(&image, format, &host);
                assert_eq!(seen, rebuilt, "{name}");
                std::fs::write(out.join(format!("{name}.txt")), &rebuilt.0).unwrap();
                std::fs::write(out.join(format!("{name}.x.txt")), &rebuilt.1).unwrap();
                n += 1;
            }
        }
        assert!(n >= 27, "{n} images");
        std::fs::remove_dir_all(&host_dir).unwrap();
    }

    /// Apply makes the file longer: the view after it is mounted over the whole new file,
    /// not over the old length the source still had, and the refusal passes again.
    #[test]
    fn the_view_after_apply_covers_the_whole_new_file() {
        let dir = scratch("after");
        let host = host_files(&dir);
        let image = dir.join("a.sqfs");
        std::fs::write(
            &image,
            atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
        )
        .unwrap();
        let old_len = std::fs::metadata(&image).unwrap().len();
        let target = WriteTarget {
            path: image.clone(),
            group: super::super::SourceGroup::DiskImages,
            start: 0,
            len: old_len,
            label: "a".into(),
            format: "SquashFS",
            system: None,
            encryption: None,
            set: None,
            journal: None,
        };
        assert_eq!(refusal(&target), None);
        let (_, rebuilt) = drive(&image, RebuildFormat::Squashfs, &host);
        let cache = Arc::new(disk_atlas_lib::io::cache::ChunkCache::new(1 << 24));
        let (view, len) = reopen_after_rebuild(&target, RebuildFormat::Squashfs, &cache).unwrap();
        assert!(len > old_len);
        assert_eq!(manifest_of(view.as_ref()), rebuilt);
        // The old length no longer describes the file: refused until the source is updated.
        assert!(refusal(&target).is_some());
        assert_eq!(refusal(&WriteTarget { len, ..target }), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn squashfs_and_cramfs_are_offered_writing_on_image_files_only() {
        use super::super::SourceGroup;
        use super::super::writing::{OfferFacts, WriteOffer, write_offer};
        for format in ["SquashFS", "cramfs"] {
            let facts = |group| OfferFacts {
                format: Some(format),
                browsable: true,
                snapshot: false,
                group,
                writing: false,
                busy: false,
                helper: true,
            };
            assert_eq!(
                write_offer(&facts(SourceGroup::DiskImages)),
                WriteOffer::Enable
            );
            let WriteOffer::Blocked(why) = write_offer(&facts(SourceGroup::Disks)) else {
                panic!("{format} on a disk was offered writing");
            };
            assert!(why.contains("image file"), "{why}");
        }
    }

    #[test]
    fn the_question_says_nothing_is_written_until_apply_and_that_the_file_is_rewritten() {
        let (question, detail) = confirm_text("tools", RebuildFormat::Squashfs);
        assert_eq!(question, "Enable writing to \u{201c}tools\u{201d}?");
        assert!(detail.contains("nothing is written until you press Apply"));
        assert!(detail.contains("rewrites the whole SquashFS image"));
        let (_, detail) = confirm_text("boot", RebuildFormat::Cramfs);
        assert!(detail.contains("same byte order"));
    }
}
