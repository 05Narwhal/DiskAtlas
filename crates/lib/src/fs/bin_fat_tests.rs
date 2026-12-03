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
//! out of it and emptied, on FAT12, FAT16 and FAT32, read again with the reader afterwards.

use std::io::Cursor;
use std::ops::ControlFlow;
use std::sync::Arc;

use atlas_fat::boot::FatKind;
use atlas_fat::test_volume::standard;

use super::bin::{BinContext, BinHost, BinKind, move_to_trash_in};
use super::bin_items::{BinEntry, Clash, empty_bin, list_bin, restore_from_bin};
use crate::fs::{FileSystem, NewTimes, NodeId, Stream};
use crate::io::block::{MemSource, MemTarget};

const SID: &str = "S-1-5-21-1-2-3-1001";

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

fn delete(fs: &dyn FileSystem, context: &BinContext, name: &str) {
    let folder = at(fs, "My Docs").unwrap();
    let node = fs.lookup(folder, name).unwrap().unwrap();
    let path = ["My Docs".to_owned()];
    move_to_trash_in(fs, context, folder, Some(&path), &[(node, name.to_owned())]).unwrap();
}

#[test]
fn each_systems_bin_works_on_the_fat_writer() {
    let hosts = [
        (
            BinHost::Windows {
                sid: Some(SID.to_owned()),
            },
            BinKind::Windows,
        ),
        (
            BinHost::Linux {
                uid: 1000,
                gid: 1000,
            },
            BinKind::Linux,
        ),
        (BinHost::MacOs { uid: 501 }, BinKind::Mac),
    ];
    for kind in [FatKind::Fat12, FatKind::Fat16, FatKind::Fat32] {
        for (host, bin) in &hosts {
            let label = format!("{kind:?} {bin:?}");
            let context = BinContext {
                host: host.clone(),
                linux_owner: (1000, 1000),
                utc_offset_secs: 3600,
            };
            let target = Arc::new(MemTarget::new(standard(kind).image));
            let fs = atlas_fat::write::mount_writable(target.clone(), Default::default()).unwrap();
            let docs = fs
                .writer()
                .unwrap()
                .create_dir(fs.root(), "My Docs", &NewTimes::default())
                .unwrap();
            put(&fs, docs, "a long name to bin.txt", b"first");
            put(&fs, docs, "gone.txt", b"second");

            delete(&fs, &context, "a long name to bin.txt");
            delete(&fs, &context, "gone.txt");
            assert!(at(&fs, "My Docs/gone.txt").is_none(), "{label}");
            let listed = list_bin(&fs).unwrap();
            assert_eq!(listed.len(), 2, "{label}: {listed:?}");
            assert!(listed.iter().all(|e| e.kind == *bin), "{label}");
            let (back, away): (Vec<BinEntry>, Vec<BinEntry>) = listed
                .into_iter()
                .partition(|e| e.original_name.as_deref() == Some("a long name to bin.txt"));
            assert_eq!(
                (back.len(), away.len()),
                (1, 1),
                "{label}: {back:?} {away:?}"
            );

            restore_from_bin(
                &fs,
                &back,
                &mut |_, _| Clash::KeepBoth,
                &|_, _| Ok(()),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
            assert_eq!(
                read(&fs, "My Docs/a long name to bin.txt"),
                b"first",
                "{label}"
            );
            let remover = |_: NodeId, items: &[(NodeId, String)]| {
                let writer = fs.writer().unwrap();
                items.iter().try_for_each(|(node, _)| writer.remove(*node))
            };
            empty_bin(&fs, &away, &remover, &mut |_| ControlFlow::Continue(())).unwrap();
            assert!(list_bin(&fs).unwrap().is_empty(), "{label}");

            let report = fs.writer().unwrap().check().unwrap();
            assert!(report.is_clean(), "{label}: {report:?}");
            fs.writer().unwrap().close().unwrap();
            let again = atlas_fat::mount(Arc::new(MemSource::new(target.snapshot()))).unwrap();
            assert_eq!(
                read(&again, "My Docs/a long name to bin.txt"),
                b"first",
                "{label}"
            );
            assert!(at(&again, "My Docs/gone.txt").is_none(), "{label}");
        }
    }
}
