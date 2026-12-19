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

//! The pending view over a SquashFS or cramfs image: what it shows equals the rebuilt image.

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;

use atlas_fs_core::error::Error;
use atlas_fs_core::io::file::FileSource;

use super::pending::{PendingFs, with_source};
use super::rebuild::{RebuildFormat, Source, rebuild_cramfs, rebuild_squashfs};
use super::rebuild_tests::{list_dir, manifest, read_file, scratch};
use crate::fs::{FileSystem, FileSystemWrite, NewTimes, NodeId, NodeKind};

fn go(_: u64) -> ControlFlow<()> {
    ControlFlow::Continue(())
}

fn add(w: &dyn FileSystemWrite, parent: NodeId, name: &str, source: Source) -> NodeId {
    let len = source.len().unwrap().unwrap_or(0);
    with_source(source, || {
        w.create_file(
            parent,
            name,
            &mut std::io::empty(),
            len,
            &NewTimes::default(),
            &mut go,
        )
    })
    .unwrap()
}

fn find(fs: &dyn FileSystem, dir: NodeId, name: &str) -> NodeId {
    fs.lookup(dir, name)
        .unwrap()
        .unwrap_or_else(|| panic!("no {name}"))
}

fn view(fs: &dyn FileSystem) -> (String, String) {
    let (mut out, mut xs) = (String::new(), String::new());
    manifest(fs, fs.root(), "", &mut out, &mut xs);
    (out, xs)
}

fn overlay(image: &Path, format: RebuildFormat) -> PendingFs {
    let source = Arc::new(FileSource::open(image).unwrap());
    let base: Arc<dyn FileSystem> = match format {
        RebuildFormat::Squashfs => Arc::new(atlas_squashfs::mount(source).unwrap()),
        RebuildFormat::Cramfs => Arc::new(atlas_cramfs::mount(source).unwrap()),
        RebuildFormat::Udf => panic!("a disc has no image file"),
    };
    PendingFs::new(base, format)
}

fn mount(image: &Path, format: RebuildFormat) -> Box<dyn FileSystem> {
    let source = Arc::new(FileSource::open(image).unwrap());
    match format {
        RebuildFormat::Squashfs => Box::new(atlas_squashfs::mount(source).unwrap()),
        RebuildFormat::Cramfs => Box::new(atlas_cramfs::mount(source).unwrap()),
        RebuildFormat::Udf => panic!("a disc has no image file"),
    }
}

#[test]
fn every_kind_of_change_shows_at_once_and_the_rebuilt_squashfs_image_equals_the_view() {
    let dir = scratch("pending-sqfs");
    let image = dir.join("a.sqfs");
    std::fs::write(
        &image,
        atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
    )
    .unwrap();
    let host = dir.join("host.bin");
    std::fs::write(&host, atlas_squashfs::testkit::pattern(300_000)).unwrap();
    let fs = overlay(&image, RebuildFormat::Squashfs);
    let w = fs.writer().unwrap();
    let root = fs.root();

    let made = w.create_dir(root, "made", &NewTimes::default()).unwrap();
    add(w, made, "host.bin", Source::Host(host.clone()));
    // An overwrite keeps the id, shows the new size, and keeps the attributes.
    let a = find(&fs, root, "a");
    let n = 5;
    with_source(Source::Bytes(b"new a".to_vec().into()), || {
        w.overwrite(a, &mut std::io::empty(), n, &NewTimes::default(), &mut go)
    })
    .unwrap();
    assert_eq!(fs.metadata(a).unwrap().size, Some(5));
    assert_eq!(read_file(&fs, "a"), b"new a");
    assert!(!fs.xattrs(a).unwrap().is_empty());
    // A folder renamed, then a change inside it under its new name.
    let d = find(&fs, root, "d");
    w.rename(d, root, "dd").unwrap();
    add(w, d, "in.txt", Source::Bytes(b"inside".to_vec().into()));
    assert_eq!(read_file(&fs, "dd/in.txt"), b"inside");
    assert!(fs.lookup(root, "d").unwrap().is_none());
    // A move, a move with a new name, a removal and a copy within the image.
    w.rename(find(&fs, root, "z"), made, "z").unwrap();
    // One name of a hard link moves; the other stays and still reads the same bytes.
    w.rename(find(&fs, root, "h1"), made, "h1b").unwrap();
    assert_eq!(read_file(&fs, "h2"), atlas_squashfs::testkit::pattern(100));
    assert_eq!(
        read_file(&fs, "made/h1b"),
        atlas_squashfs::testkit::pattern(100)
    );
    w.remove(find(&fs, root, "l")).unwrap();
    w.clone_file(find(&fs, root, "h2"), made, "copy-h2")
        .unwrap();
    // A folder with something in it is not removed in one step.
    assert!(matches!(w.remove(made), Err(Error::NotEmpty)));
    // A folder does not go into itself.
    assert!(w.rename(made, made, "x").is_err());
    let names: Vec<String> = list_dir(&fs, root).into_iter().map(|e| e.0).collect();
    assert_eq!(names, ["a", "dd", "h2", "made"]);

    let shown = view(&fs);
    let changes = fs.take_changes();
    assert_eq!(changes.len(), 10);
    // Taking the changes shows the image as it is again.
    assert!(fs.lookup(root, "made").unwrap().is_none());
    drop(fs);
    rebuild_squashfs(&image, &changes).unwrap();
    let rebuilt = mount(&image, RebuildFormat::Squashfs);
    assert_eq!(view(&*rebuilt), shown);
}

#[test]
fn the_rebuilt_cramfs_image_equals_the_view() {
    let dir = scratch("pending-cramfs");
    let image = dir.join("a.cramfs");
    std::fs::write(
        &image,
        atlas_cramfs::testkit::image(&atlas_cramfs::build::Options::default()),
    )
    .unwrap();
    let fs = overlay(&image, RebuildFormat::Cramfs);
    let w = fs.writer().unwrap();
    let root = fs.root();
    let entries = list_dir(&fs, root);
    let file = entries.iter().find(|e| e.2 == NodeKind::File).unwrap().1;
    let folder = entries
        .iter()
        .find(|e| e.2 == NodeKind::Directory)
        .unwrap()
        .1;

    let made = w.create_dir(root, "made", &NewTimes::default()).unwrap();
    add(
        w,
        made,
        "new.txt",
        Source::Bytes(b"new file".to_vec().into()),
    );
    with_source(Source::Bytes(b"shorter".to_vec().into()), || {
        w.overwrite(
            file,
            &mut std::io::empty(),
            7,
            &NewTimes::default(),
            &mut go,
        )
    })
    .unwrap();
    w.rename(folder, made, "moved").unwrap();
    w.clone_file(file, root, "copy").unwrap();

    let shown = view(&fs);
    let changes = fs.take_changes();
    drop(fs);
    rebuild_cramfs(&image, &changes).unwrap();
    let rebuilt = mount(&image, RebuildFormat::Cramfs);
    assert_eq!(view(&*rebuilt), shown);
}

#[test]
fn a_copy_that_names_no_source_is_refused_and_limits_are_refused_when_recorded() {
    let dir = scratch("pending-refuse");
    let image = dir.join("a.cramfs");
    std::fs::write(
        &image,
        atlas_cramfs::testkit::image(&atlas_cramfs::build::Options::default()),
    )
    .unwrap();
    let fs = overlay(&image, RebuildFormat::Cramfs);
    let w = fs.writer().unwrap();
    let root = fs.root();
    let t = NewTimes::default();
    // No source: refused, bytes are never kept. An empty file needs none.
    let refused = w.create_file(root, "x", &mut &b"hello"[..], 5, &t, &mut go);
    assert!(matches!(refused, Err(Error::Unsupported(_))));
    w.create_file(root, "blank", &mut std::io::empty(), 0, &t, &mut go)
        .unwrap();
    // The hint is gone after the call that had it, even when that call failed.
    let _ = with_source(Source::Bytes(b"x".to_vec().into()), || {
        w.create_file(root, "", &mut std::io::empty(), 1, &t, &mut go)
    });
    assert!(
        w.create_file(root, "y", &mut std::io::empty(), 1, &t, &mut go)
            .is_err()
    );
    // cramfs: a file over 16 MiB and a name over its limit.
    let big = Source::Bytes(vec![0u8; (16 << 20) + 1].into());
    let too_big = with_source(big, || {
        w.create_file(
            root,
            "big",
            &mut std::io::empty(),
            (16 << 20) + 1,
            &t,
            &mut go,
        )
    });
    assert!(too_big.is_err());
    assert!(w.create_dir(root, &"n".repeat(300), &t).is_err());
    assert!(matches!(
        w.create_dir(root, "blank", &t),
        Err(Error::AlreadyExists { .. })
    ));
    assert_eq!(fs.pending(), 1);
    assert!(fs.lookup(root, "big").unwrap().is_none());
    fs.discard();
    assert_eq!(fs.pending(), 0);
    assert!(fs.lookup(root, "blank").unwrap().is_none());
}

fn small_squashfs(name: &str) -> std::path::PathBuf {
    let dir = scratch(name);
    let image = dir.join("a.sqfs");
    std::fs::write(
        &image,
        atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
    )
    .unwrap();
    image
}

#[test]
fn a_folder_whose_first_entries_are_gone_is_still_not_empty() {
    use super::rebuild::{Change, ChangeList};
    let image = small_squashfs("pending-notempty");
    // An image whose folder `d` holds three files.
    let mut list = ChangeList::new();
    for n in ["f1", "f2", "f3"] {
        let change = Change::AddFile {
            parent: "d".into(),
            name: n.into(),
            mode: 0o644,
            source: Source::Bytes(n.as_bytes().to_vec().into()),
        };
        list.record(RebuildFormat::Squashfs, change).unwrap();
    }
    rebuild_squashfs(&image, &list).unwrap();
    let fs = overlay(&image, RebuildFormat::Squashfs);
    let w = fs.writer().unwrap();
    let d = find(&fs, fs.root(), "d");
    let listed = list_dir(&fs, d);
    // The first two in the image's own order go; one stays.
    let mut stream = fs.read_dir(d).unwrap();
    let mut batch = crate::fs::DirBatch::new();
    stream.next_batch(&mut batch, 2).unwrap();
    for e in batch.iter() {
        w.remove(e.node).unwrap();
    }
    assert_eq!(list_dir(&fs, d).len(), listed.len() - 2);
    assert!(matches!(w.remove(d), Err(Error::NotEmpty)));
}

#[test]
fn a_copy_of_a_copy_names_the_file_where_it_is_now() {
    let image = small_squashfs("pending-copycopy");
    let fs = overlay(&image, RebuildFormat::Squashfs);
    let w = fs.writer().unwrap();
    let root = fs.root();
    let b = w.clone_file(find(&fs, root, "a"), root, "b").unwrap();
    w.rename(find(&fs, root, "a"), root, "a2").unwrap();
    w.clone_file(b, root, "c").unwrap();
    // A file made later under the old name must not be what `c` copies.
    add(w, root, "a", Source::Bytes(b"other".to_vec().into()));
    let shown = view(&fs);
    let changes = fs.take_changes();
    drop(fs);
    rebuild_squashfs(&image, &changes).unwrap();
    let rebuilt = mount(&image, RebuildFormat::Squashfs);
    assert_eq!(view(&*rebuilt), shown);
    assert_eq!(
        read_file(&*rebuilt, "c"),
        atlas_squashfs::testkit::pattern(9000)
    );
}

#[test]
fn an_id_held_across_discard_finds_nothing() {
    let image = small_squashfs("pending-ids");
    let fs = overlay(&image, RebuildFormat::Squashfs);
    let w = fs.writer().unwrap();
    let root = fs.root();
    let a = find(&fs, root, "a");
    let made = w.create_dir(root, "made", &NewTimes::default()).unwrap();
    fs.discard();
    assert!(matches!(fs.metadata(a), Err(Error::NotFound { .. })));
    assert!(matches!(fs.metadata(made), Err(Error::NotFound { .. })));
    assert!(w.remove(a).is_err());
    assert_eq!(fs.pending(), 0);
    // The image's items get new ids and read as before.
    let again = find(&fs, root, "a");
    assert_ne!(again, a);
    assert_eq!(read_file(&fs, "a"), atlas_squashfs::testkit::pattern(9000));
}

/// Closing with changes recorded is refused (Turn writing off and eject keep the list), and
/// nothing is recorded while Apply builds the image from the list.
#[test]
fn close_is_refused_with_changes_and_nothing_is_recorded_while_applying() {
    let image = small_squashfs("pending-close");
    let fs = overlay(&image, RebuildFormat::Squashfs);
    let w = fs.writer().unwrap();
    let root = fs.root();
    w.close().unwrap();
    w.create_dir(root, "made", &NewTimes::default()).unwrap();
    let Err(Error::ReadOnly { reason }) = w.close() else {
        panic!("closed with a change recorded");
    };
    assert!(reason.contains("1 change "), "{reason}");
    fs.set_applying(true);
    assert!(matches!(
        w.create_dir(root, "later", &NewTimes::default()),
        Err(Error::ReadOnly { .. })
    ));
    assert_eq!(fs.pending(), 1);
    fs.set_applying(false);
    RebuildFormat::from_name(fs.info().format.unwrap())
        .unwrap()
        .rebuild(&image, &fs.changes())
        .unwrap();
    let rebuilt = mount(&image, RebuildFormat::Squashfs);
    assert!(rebuilt.lookup(rebuilt.root(), "made").unwrap().is_some());
    fs.discard();
    w.close().unwrap();
}

/// The explorer keeps node ids across a swap to a new view (Apply mounts a new one): an id of
/// another view, or of the image's own reader, finds nothing.
#[test]
fn ids_of_another_view_or_of_the_reader_find_nothing() {
    let image = small_squashfs("pending-views");
    let one = overlay(&image, RebuildFormat::Squashfs);
    let two = overlay(&image, RebuildFormat::Squashfs);
    let a1 = find(&one, one.root(), "a");
    let a2 = find(&two, two.root(), "a");
    assert_ne!(a1, a2);
    assert!(matches!(two.metadata(a1), Err(Error::NotFound { .. })));
    assert!(matches!(one.metadata(a2), Err(Error::NotFound { .. })));
    let reader = mount(&image, RebuildFormat::Squashfs);
    let ra = find(reader.as_ref(), reader.root(), "a");
    assert!(matches!(one.metadata(ra), Err(Error::NotFound { .. })));
    // The root keeps the reader's id: a window at the image's root stays there across the swap.
    assert_eq!(one.root(), reader.root());
    assert_eq!(two.root(), reader.root());
    assert_eq!(find(&two, reader.root(), "a"), a2);
}

/// A volume with one file that has three names, to see what the overlay says of it.
struct Linked;

impl FileSystem for Linked {
    fn info(&self) -> crate::fs::VolumeInfo {
        crate::fs::VolumeInfo::new("linked")
    }
    fn root(&self) -> NodeId {
        NodeId(1)
    }
    fn metadata(&self, node: NodeId) -> atlas_fs_core::error::Result<crate::fs::Metadata> {
        let dir = node.0 == 1;
        Ok(crate::fs::Metadata {
            node,
            kind: if dir {
                NodeKind::Directory
            } else {
                NodeKind::File
            },
            size: (!dir).then_some(3),
            resource_size: None,
            created: None,
            modified: None,
            accessed: None,
            flags: crate::fs::EntryFlags::EMPTY,
            link_target: None,
            finder_codes: None,
            owner: None,
            attributes: None,
            finder_info: None,
        })
    }
    fn lookup(&self, _: NodeId, name: &str) -> atlas_fs_core::error::Result<Option<NodeId>> {
        Ok((name == "f").then_some(NodeId(2)))
    }
    fn read_dir(&self, _: NodeId) -> atlas_fs_core::error::Result<Box<dyn crate::fs::DirStream>> {
        struct Empty;
        impl crate::fs::DirStream for Empty {
            fn next_batch(
                &mut self,
                _: &mut crate::fs::DirBatch,
                _: usize,
            ) -> atlas_fs_core::error::Result<crate::fs::DirProgress> {
                Ok(crate::fs::DirProgress::Done)
            }
        }
        Ok(Box::new(Empty))
    }
    fn link_count(&self, node: NodeId) -> atlas_fs_core::error::Result<Option<u32>> {
        Ok((node.0 == 2).then_some(3))
    }
}

#[test]
fn the_link_count_is_the_images_for_a_name_the_overlay_has_not_touched_and_unknown_for_a_new_one() {
    let fs = PendingFs::new(Arc::new(Linked), RebuildFormat::Squashfs);
    let root = fs.root();
    let f = find(&fs, root, "f");
    assert_eq!(fs.link_count(f).unwrap(), Some(3));
    let w = fs.writer().unwrap();
    let made = add(w, root, "made", Source::Bytes(b"abc".to_vec().into()));
    assert_eq!(fs.link_count(made).unwrap(), None);
    let dir = w.create_dir(root, "d", &NewTimes::default()).unwrap();
    assert_eq!(fs.link_count(dir).unwrap(), None);
    assert!(fs.link_count(NodeId(9999)).is_err());
}
