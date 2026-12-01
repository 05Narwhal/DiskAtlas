// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Julian A. Loy.

//! Deleting into the bin of Windows-made NTFS volumes, copied in memory:
//! `DISK_ATLAS_NTFS_BASES=<the y3-bases folder>`. With `DISK_ATLAS_QUEUE_DIR` set the two
//! results are written there for Windows' own check (`s5-bin-delete`, `s5-bin-new`).

use std::path::Path;
use std::sync::Arc;

use atlas_ntfs::recycle::{self, Info};
use atlas_ntfs::security::{Descriptor, Sid};
use sha2::{Digest, Sha256};

use super::bin::{TrashTarget, move_to_trash, move_to_trash_from, trash_dir};
use super::bin_items::{Clash, list_bin, restore_from_bin};
use crate::error::Error;
use crate::fs::probe::Content;
use crate::fs::writable::mount_writable;
use crate::fs::{ApplySecurity, FileSystem, NewTimes, NodeId, Stream};
use crate::io::block::{BlockTarget, MemSource, MemTarget};

const USER: &str = "S-1-5-21-1-2-3-1001";

struct Volume {
    image: Vec<u8>,
    at: usize,
    target: Arc<MemTarget>,
    fs: Arc<dyn FileSystem>,
}

fn open(base: &str) -> Option<Volume> {
    let dir = std::env::var_os("DISK_ATLAS_NTFS_BASES")?;
    let image = std::fs::read(Path::new(&dir).join(format!("{base}.vhd"))).unwrap();
    let at = (0..image.len() / 512)
        .map(|sector| sector * 512)
        .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
        .expect("an NTFS boot sector");
    // A fixed VHD ends with a 512-byte footer that is never written.
    let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
    let as_target: Arc<dyn BlockTarget> = target.clone();
    let fs = mount_writable(as_target, Content::Ntfs, 0).unwrap();
    Some(Volume {
        image,
        at,
        target,
        fs,
    })
}

fn find(fs: &dyn FileSystem, parent: NodeId, name: &str) -> NodeId {
    fs.lookup(parent, name)
        .unwrap()
        .unwrap_or_else(|| panic!("{name} is there"))
}

fn folder(fs: &dyn FileSystem, parent: NodeId, name: &str) -> NodeId {
    let writer = fs.writer().unwrap();
    writer
        .create_dir(parent, name, &NewTimes::default())
        .unwrap()
}

fn file(fs: &dyn FileSystem, parent: NodeId, name: &str, data: &[u8]) -> NodeId {
    fs.writer()
        .unwrap()
        .create_file(
            parent,
            name,
            &mut std::io::Cursor::new(data),
            data.len() as u64,
            &NewTimes::default(),
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
        .unwrap()
}

fn bytes_of(fs: &dyn FileSystem, node: NodeId) -> Vec<u8> {
    let source = fs.open(node, Stream::Data).unwrap();
    let mut bytes = vec![0u8; source.len() as usize];
    source.read_at(0, &mut bytes).unwrap();
    bytes
}

fn hidden(fs: &dyn FileSystem, node: NodeId) -> bool {
    let md = fs.metadata(node).unwrap();
    md.flags.contains(crate::fs::EntryFlags::HIDDEN)
}

/// One line of `expect.json`'s `files`: a folder has no data; Windows checks the attributes.
type Expected = (String, Option<Vec<u8>>, &'static [&'static str]);

/// Closes the volume, runs our checker and queues the image with `expect.json`.
fn finish(volume: Volume, name: &str, files: &[Expected], absent: &[&str]) {
    volume.fs.writer().unwrap().close().unwrap();
    let after = volume.target.snapshot();
    let report = atlas_ntfs::check::check(Arc::new(MemSource::new(after.clone())));
    assert!(report.is_clean(), "{name}: {:?}", report.problems);
    let Some(dir) = std::env::var_os("DISK_ATLAS_QUEUE_DIR") else {
        return;
    };
    let mut out = volume.image.clone();
    out[volume.at..volume.at + after.len()].copy_from_slice(&after);
    std::fs::write(Path::new(&dir).join(format!("{name}.vhd")), out).unwrap();
    let files: Vec<String> = files
        .iter()
        .map(|(path, data, attributes)| {
            let data = data.as_ref().map_or(String::new(), |data| {
                let hash: String = Sha256::digest(data)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                format!(", \"size\": {}, \"sha256\": \"{hash}\"", data.len())
            });
            let attributes: Vec<String> = attributes
                .iter()
                .map(|name| format!("\"{name}\""))
                .collect();
            format!(
                "{{ \"path\": \"{path}\"{data}, \"attributes\": [{}] }}",
                attributes.join(", ")
            )
        })
        .collect();
    let absent: Vec<String> = absent.iter().map(|path| format!("\"{path}\"")).collect();
    let json = format!(
        "{{\n  \"name\": \"{name}\",\n  \"unit\": \"S5\",\n  \"note\": \"deletes into $RECYCLE.BIN\",\n  \"files\": [\n    {}\n  ],\n  \"absent\": [{}]\n}}\n",
        files.join(",\n    "),
        absent.join(", ")
    );
    std::fs::write(Path::new(&dir).join(format!("{name}.expect.json")), json).unwrap();
}

#[test]
#[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
fn a_delete_into_windows_own_bin_is_listed_and_restored() {
    let Some(volume) = open("recycle-item") else {
        return;
    };
    let fs = volume.fs.clone();
    let fs = fs.as_ref();
    let root = fs.root();
    let docs = folder(fs, root, "Docs");
    let note = file(fs, docs, "note.txt", b"a note");
    let tree = folder(fs, docs, "tree");
    file(fs, tree, "inner.bin", &[5u8; 5000]);
    let kept = file(fs, docs, "back.txt", b"back again");
    let TrashTarget::Existing { folder: bin, .. } = trash_dir(fs) else {
        panic!("Windows made a bin")
    };
    let from = vec!["Docs".to_owned()];

    // Refused before anything changes: no path to record, the bin itself, a system folder.
    let rows = vec![(note, "note.txt".to_owned())];
    assert!(matches!(
        move_to_trash(fs, docs, &rows),
        Err(Error::Unsupported(_))
    ));
    let inside = vec!["$Recycle.Bin".to_owned()];
    assert!(move_to_trash_from(fs, docs, Some(&inside), &rows).is_err());
    assert!(
        move_to_trash_from(fs, bin, Some(&from), &rows).is_err(),
        "from the bin"
    );
    assert_eq!(fs.lookup(docs, "note.txt").unwrap(), Some(note));

    let rows = vec![
        (note, "note.txt".to_owned()),
        (tree, "tree".to_owned()),
        (kept, "back.txt".to_owned()),
    ];
    let trashed = move_to_trash_from(fs, docs, Some(&from), &rows).unwrap();
    assert_eq!(trashed.names.len(), 3);
    for (name, row) in trashed.names.iter().zip(&rows) {
        assert!(name.starts_with("$R"), "{name}");
        assert_eq!(find(fs, bin, name), row.0, "renamed, not copied");
        let record = find(fs, bin, &name.replacen("$R", "$I", 1));
        let info = Info::parse(&bytes_of(fs, record)).unwrap();
        assert!(
            info.path.ends_with(&format!(":\\Docs\\{}", row.1)),
            "{info:?}"
        );
        assert!(info.deleted > 0);
    }
    assert!(fs.lookup(docs, "note.txt").unwrap().is_none());
    let listed = list_bin(fs).unwrap();
    let ours: Vec<_> = listed
        .iter()
        .filter(|entry| entry.original_folder.as_deref() == Some(&from[..]))
        .collect();
    assert_eq!(ours.len(), 3, "{listed:?}");
    let sizes: Vec<_> = trashed
        .names
        .iter()
        .map(|name| {
            let record = find(fs, bin, &name.replacen("$R", "$I", 1));
            Info::parse(&bytes_of(fs, record)).unwrap().size
        })
        .collect();
    assert_eq!(sizes, [6, 5000, 10], "a folder's record counts its files");

    let back: Vec<_> = listed
        .iter()
        .filter(|entry| entry.original_name.as_deref() == Some("back.txt"))
        .cloned()
        .collect();
    let writer = fs.writer().unwrap();
    let remover = |node: NodeId, _: &[(NodeId, String)]| writer.remove(node);
    restore_from_bin(fs, &back, &mut |_, _| Clash::Skip, &remover, &mut |_| {
        std::ops::ControlFlow::Continue(())
    })
    .unwrap();
    assert_eq!(bytes_of(fs, find(fs, docs, "back.txt")), b"back again");

    let sid_folder = fs
        .lookup(root, "$RECYCLE.BIN")
        .unwrap()
        .and_then(|container| {
            super::bin::list(fs, container)
                .into_iter()
                .find(|entry| entry.0 == bin)
        })
        .map(|entry| entry.1)
        .unwrap();
    let path = |name: &str| format!("$RECYCLE.BIN/{sid_folder}/{name}");
    let files = [
        (path(&trashed.names[0]), Some(b"a note".to_vec()), &[][..]),
        (
            format!("{}/inner.bin", path(&trashed.names[1])),
            Some(vec![5u8; 5000]),
            &[],
        ),
        (
            "Docs/back.txt".to_owned(),
            Some(b"back again".to_vec()),
            &[],
        ),
    ];
    finish(
        volume,
        "s5-bin-delete",
        &files,
        &["Docs/note.txt", "Docs/tree"],
    );
}

#[test]
#[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
fn a_missing_bin_is_made_as_windows_makes_one() {
    let Some(volume) = open("base-4k") else {
        return;
    };
    let fs = volume.fs.clone();
    let fs = fs.as_ref();
    let root = fs.root();
    assert!(fs.lookup(root, "$RECYCLE.BIN").unwrap().is_none());
    assert!(
        matches!(trash_dir(fs), TrashTarget::Unavailable(_)),
        "no folder belongs to a user yet"
    );
    let sid = Sid::parse_str(USER).unwrap();
    let own = recycle::user_descriptor(&sid).unwrap().unwrap();
    let home = folder(fs, root, "Home");
    let mut mine = Descriptor::parse(&own).unwrap();
    mine.owner = Some(sid.clone());
    fs.writer()
        .unwrap()
        .set_security(home, &mine.to_bytes().unwrap(), ApplySecurity::ThisItem)
        .unwrap();
    assert!(matches!(
        trash_dir(fs),
        TrashTarget::CreateWindows { container: None, user } if user == USER
    ));
    let old = file(fs, home, "old.txt", b"old");
    let from = vec!["Home".to_owned()];
    let trashed =
        move_to_trash_from(fs, home, Some(&from), &[(old, "old.txt".to_owned())]).unwrap();

    let container = find(fs, root, "$RECYCLE.BIN");
    let user = find(fs, container, USER);
    assert_eq!(trashed.folder, user);
    assert!(hidden(fs, container) && hidden(fs, user));
    assert_eq!(
        fs.security(container).unwrap().unwrap().to_vec(),
        recycle::container_descriptor(&sid).unwrap().unwrap()
    );
    assert_eq!(fs.security(user).unwrap().unwrap().to_vec(), own);
    let ini = find(fs, user, "desktop.ini");
    assert_eq!(bytes_of(fs, ini), recycle::DESKTOP_INI);
    assert!(hidden(fs, ini));
    assert!(matches!(
        trash_dir(fs),
        TrashTarget::Existing { folder, .. } if folder == user
    ));
    let listed = list_bin(fs).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].original_name.as_deref(), Some("old.txt"));

    let folder: &[&str] = &["Hidden", "System"];
    let files = [
        ("$RECYCLE.BIN".to_owned(), None, folder),
        (format!("$RECYCLE.BIN/{USER}"), None, folder),
        (
            format!("$RECYCLE.BIN/{USER}/{}", trashed.names[0]),
            Some(b"old".to_vec()),
            &["Archive"],
        ),
        (
            format!("$RECYCLE.BIN/{USER}/desktop.ini"),
            Some(recycle::DESKTOP_INI.to_vec()),
            &["Hidden", "System", "Archive"],
        ),
    ];
    finish(volume, "s5-bin-new", &files, &["Home/old.txt"]);
}
