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

//! The shared-format bins on the real FAT writer: each system's convention, to the bin, back

//! The freedesktop bin (`.Trash-<uid>`) on the real XFS writer: to the bin, back out of it and
//! emptied, on the small v5 fixture, read again with the reader afterwards (Y4 X4: the X3
//! progress entry proved the rule on a fake volume only).

use std::io::Cursor;
use std::ops::ControlFlow;
use std::sync::Arc;

use super::bin::{BinContext, BinHost, BinKind, move_to_trash_in};
use super::bin_items::{BinEntry, Clash, empty_bin, list_bin, restore_from_bin};
use crate::fs::{FileSystem, NewTimes, NodeId, Stream};
use crate::io::block::{BlockSource, MemSource, MemTarget};

fn at(fs: &dyn FileSystem, path: &str) -> Option<NodeId> {
    path.split('/')
        .filter(|name| !name.is_empty())
        .try_fold(fs.root(), |dir, name| fs.lookup(dir, name).unwrap())
}

fn read(fs: &dyn FileSystem, path: &str) -> Vec<u8> {
    let source = fs.open(at(fs, path).unwrap(), Stream::Data).unwrap();
    let mut bytes = vec![0u8; usize::try_from(source.len()).unwrap()];
    source.read_at(0, &mut bytes).unwrap();
    bytes
}

fn put(fs: &dyn FileSystem, dir: NodeId, name: &str, data: &[u8]) {
    fs.writer()
        .unwrap()
        .create_file(
            dir,
            name,
            &mut Cursor::new(data),
            data.len() as u64,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
        .unwrap();
}

fn image() -> Vec<u8> {
    let sparse = atlas_xfs::test_image::load("v5_tiny");
    let mut bytes = vec![0u8; usize::try_from(sparse.len()).unwrap()];
    sparse.read_at(0, &mut bytes).unwrap();
    bytes
}

#[test]
fn the_freedesktop_bin_works_on_the_xfs_writer() {
    let context = BinContext {
        host: BinHost::Linux {
            uid: 1000,
            gid: 1000,
        },
        linux_owner: (1000, 1000),
        utc_offset_secs: 3600,
    };
    let target = Arc::new(MemTarget::new(image()));
    let fs = atlas_xfs::mount_writable(target.clone(), atlas_xfs::WriteOptions::default()).unwrap();
    let docs = fs
        .writer()
        .unwrap()
        .create_dir(fs.root(), "My Docs", &NewTimes::default())
        .unwrap();
    put(&fs, docs, "a long name to bin.txt", b"first");
    put(&fs, docs, "gone.txt", b"second");

    for name in ["a long name to bin.txt", "gone.txt"] {
        let node = fs.lookup(docs, name).unwrap().unwrap();
        let path = ["My Docs".to_owned()];
        move_to_trash_in(&fs, &context, docs, Some(&path), &[(node, name.to_owned())]).unwrap();
    }
    assert!(at(&fs, "My Docs/gone.txt").is_none());
    assert!(at(&fs, ".Trash-1000/files").is_some());
    let listed = list_bin(&fs).unwrap();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed.iter().all(|e| e.kind == BinKind::Linux));
    let (back, away): (Vec<BinEntry>, Vec<BinEntry>) = listed
        .into_iter()
        .partition(|e| e.original_name.as_deref() == Some("a long name to bin.txt"));
    assert_eq!((back.len(), away.len()), (1, 1), "{back:?} {away:?}");

    restore_from_bin(
        &fs,
        &back,
        &mut |_, _| Clash::KeepBoth,
        &|_, _| Ok(()),
        &mut |_| ControlFlow::Continue(()),
    )
    .unwrap();
    assert_eq!(read(&fs, "My Docs/a long name to bin.txt"), b"first");
    let remover = |_: NodeId, items: &[(NodeId, String)]| {
        let writer = fs.writer().unwrap();
        items.iter().try_for_each(|(node, _)| writer.remove(*node))
    };
    empty_bin(&fs, &away, &remover, &mut |_| ControlFlow::Continue(())).unwrap();
    assert!(list_bin(&fs).unwrap().is_empty());

    let report = fs.writer().unwrap().check().unwrap();
    assert!(report.is_clean(), "{report:?}");
    fs.writer().unwrap().close().unwrap();
    let again = atlas_xfs::mount(Arc::new(MemSource::new(target.snapshot()))).unwrap();
    assert_eq!(read(&again, "My Docs/a long name to bin.txt"), b"first");
    assert!(at(&again, "My Docs/gone.txt").is_none());
}
