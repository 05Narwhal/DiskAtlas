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

//! The freedesktop bin (`.Trash-<uid>`) on the real F2FS writer: to the bin, back out of it and
//! emptied, on the kernel-made 256 MiB fixture, read again with the reader afterwards (Y4 X6).

use std::io::Cursor;
use std::ops::ControlFlow;
use std::sync::Arc;

use super::bin::{BinContext, BinHost, BinKind, move_to_trash_in};
use super::bin_items::{BinEntry, Clash, empty_bin, list_bin, restore_from_bin};
use crate::fs::{FileSystem, NewTimes, NodeId, Stream};
use crate::io::block::{MemSource, MemTarget};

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
    atlas_f2fs::test_image::load("x5-plain").head(usize::MAX)
}

#[test]
fn the_freedesktop_bin_works_on_the_f2fs_writer() {
    let context = BinContext {
        host: BinHost::Linux {
            uid: 1000,
            gid: 1000,
        },
        linux_owner: (1000, 1000),
        utc_offset_secs: 3600,
    };
    let target = Arc::new(MemTarget::new(image()));
    let fs = atlas_f2fs::mount_writable(target.clone()).unwrap();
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
    let again = atlas_f2fs::mount(Arc::new(MemSource::new(target.snapshot()))).unwrap();
    assert_eq!(read(&again, "My Docs/a long name to bin.txt"), b"first");
    assert!(at(&again, "My Docs/gone.txt").is_none());
}

/// A file copied into a folder that compresses is written in the kernel's cluster format through the
/// app's writer and reads back equal; the volume is clean afterwards (Y4 X8).
#[test]
fn a_file_put_in_a_compressing_folder_is_written_compressed() {
    let target = Arc::new(MemTarget::new(
        atlas_f2fs::test_image::load("x5-lz4").head(usize::MAX),
    ));
    let fs = atlas_f2fs::mount_writable(target.clone()).unwrap();
    let folder = at(&fs, "c").unwrap();
    let text: Vec<u8> = b"a line that compresses well, again and again\n"
        .iter()
        .copied()
        .cycle()
        .take(200_000)
        .collect();
    put(&fs, folder, "copied.txt", &text);
    // The volume's own free count keeps the blocks a cluster saves reserved (as the kernel does), so the
    // proof is in the bytes: 4 400 copies of the line would be on the disk if it were written plain.
    let line: &[u8] = b"a line that compresses well, again and again\na line that";
    let on_disk = target
        .snapshot()
        .windows(line.len())
        .filter(|w| *w == line)
        .count();
    assert!(
        on_disk < 200,
        "{on_disk} copies of the line on the disk: it was not compressed"
    );
    assert_eq!(read(&fs, "c/copied.txt"), text);
    assert!(fs.writer().unwrap().check().unwrap().is_clean());
    fs.writer().unwrap().close().unwrap();
    let again = atlas_f2fs::mount(target).unwrap();
    assert_eq!(read(&again, "c/copied.txt"), text);
}

/// A name put in a casefold folder through the app's writer is found by its other spellings and an equal
/// name is refused (Y4 X9). The bin has no step of its own here: it moves files with the same writer calls.
#[test]
fn names_put_in_a_casefold_folder_fold_like_the_kernels() {
    let target = Arc::new(MemTarget::new(
        atlas_f2fs::test_image::casefold().head(usize::MAX),
    ));
    let fs = atlas_f2fs::mount_writable(target.clone()).unwrap();
    let folder = at(&fs, "cf").unwrap();
    put(&fs, folder, "Résumé.txt", b"cv");
    assert_eq!(read(&fs, "cf/RÉSUMÉ.TXT"), b"cv");
    assert_eq!(read(&fs, "cf/re\u{301}sume\u{301}.txt"), b"cv");
    let again = fs.writer().unwrap().create_file(
        folder,
        "RESUME\u{301}.TXT",
        &mut Cursor::new(&b"x"[..]),
        1,
        &NewTimes::default(),
        &mut |_| ControlFlow::Continue(()),
    );
    // "RESUME\u{301}" lacks the first accent: a different name, so it is created.
    assert!(again.is_ok());
    let twice = fs.writer().unwrap().create_file(
        folder,
        "résumé.TXT",
        &mut Cursor::new(&b"x"[..]),
        1,
        &NewTimes::default(),
        &mut |_| ControlFlow::Continue(()),
    );
    assert!(twice.is_err(), "an equal name was created");
    let report = fs.writer().unwrap().check().unwrap();
    assert!(report.is_clean(), "{report:?}");
    fs.writer().unwrap().close().unwrap();
    let reread = atlas_f2fs::mount(target).unwrap();
    assert_eq!(read(&reread, "cf/résumé.txt"), b"cv");
}
