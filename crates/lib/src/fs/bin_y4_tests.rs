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

//! The bin rules of the formats whose writers come with Y4 (`y4-writers.md` section 2.3), on a
//! volume in memory that answers to whatever format name a test gives it.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, MutexGuard};

use super::bin::{BinContext, BinHost, BinKind, TrashTarget, move_to_trash_in, trash_dir_in};
use super::bin_items::{BinEntry, Clash, empty_bin, list_bin, restore_from_bin};
use crate::error::{Error, Result};
use crate::fs::{
    DirBatch, DirEntry, DirProgress, DirStream, EntryFlags, FileAttributes, FileSystem,
    FileSystemWrite, Metadata, NewTimes, NodeId, NodeKind, Owner, Stream, VolumeInfo, WriteSupport,
};
use crate::io::block::{BlockSource, MemSource};

#[derive(Clone)]
struct Node {
    parent: u64,
    name: String,
    dir: bool,
    data: Vec<u8>,
    mode: u16,
    owner: (u32, u32),
    attributes: u32,
}

struct Volume {
    format: &'static str,
    nodes: Mutex<BTreeMap<u64, Node>>,
}

const ROOT: u64 = 1;

impl Volume {
    fn new(format: &'static str) -> Arc<Self> {
        let root = Node {
            parent: 0,
            name: String::new(),
            dir: true,
            data: Vec::new(),
            mode: 0o755,
            owner: (0, 0),
            attributes: 0,
        };
        Arc::new(Self {
            format,
            nodes: Mutex::new(BTreeMap::from([(ROOT, root)])),
        })
    }

    fn nodes(&self) -> MutexGuard<'_, BTreeMap<u64, Node>> {
        self.nodes.lock().unwrap()
    }

    fn add(&self, parent: NodeId, name: &str, dir: bool, data: Vec<u8>) -> Result<NodeId> {
        self.check_name(parent, name)?;
        let mut nodes = self.nodes();
        let id = nodes.keys().max().unwrap() + 1;
        nodes.insert(
            id,
            Node {
                parent: parent.0,
                name: name.into(),
                dir,
                data,
                mode: 0,
                owner: (0, 0),
                attributes: 0,
            },
        );
        Ok(NodeId(id))
    }

    fn node(&self, id: NodeId) -> Node {
        self.nodes().get(&id.0).unwrap().clone()
    }

    fn at(&self, path: &str) -> Option<NodeId> {
        let mut at = self.root();
        for name in path.split('/') {
            at = self.lookup(at, name).unwrap()?;
        }
        Some(at)
    }

    fn names(&self, path: &str) -> Vec<String> {
        let dir = if path.is_empty() {
            self.root()
        } else {
            self.at(path).unwrap_or_else(|| panic!("no {path}"))
        };
        let mut names: Vec<String> = self
            .nodes()
            .values()
            .filter(|node| node.parent == dir.0)
            .map(|node| node.name.clone())
            .collect();
        names.sort();
        names
    }

    fn read(&self, path: &str) -> Vec<u8> {
        self.node(self.at(path).unwrap_or_else(|| panic!("no {path}")))
            .data
    }

    fn dir(&self, parent: NodeId, name: &str) -> NodeId {
        self.add(parent, name, true, Vec::new()).unwrap()
    }

    fn file(&self, parent: NodeId, name: &str, data: &[u8]) -> NodeId {
        self.add(parent, name, false, data.to_vec()).unwrap()
    }
}

struct Listing(Vec<(u64, Node)>, usize);

impl DirStream for Listing {
    fn next_batch(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
        for (id, node) in self.0.iter().skip(self.1).take(max) {
            out.push(DirEntry {
                node: NodeId(*id),
                name: &node.name,
                kind: if node.dir {
                    NodeKind::Directory
                } else {
                    NodeKind::File
                },
                size: (!node.dir).then_some(node.data.len() as u64),
                resource_size: None,
                modified: None,
                flags: EntryFlags::EMPTY,
            });
            self.1 += 1;
        }
        Ok(if self.1 >= self.0.len() {
            DirProgress::Done
        } else {
            DirProgress::More
        })
    }
}

impl FileSystem for Volume {
    fn info(&self) -> VolumeInfo {
        let mut info = VolumeInfo::new("test");
        info.format = Some(self.format);
        info
    }

    fn root(&self) -> NodeId {
        NodeId(ROOT)
    }

    fn metadata(&self, id: NodeId) -> Result<Metadata> {
        let node = self.node(id);
        Ok(Metadata {
            node: id,
            kind: if node.dir {
                NodeKind::Directory
            } else {
                NodeKind::File
            },
            size: (!node.dir).then_some(node.data.len() as u64),
            resource_size: None,
            created: None,
            modified: None,
            accessed: None,
            flags: EntryFlags::EMPTY,
            link_target: None,
            finder_codes: None,
            owner: None,
            attributes: None,
            finder_info: None,
        })
    }

    fn lookup(&self, dir: NodeId, name: &str) -> Result<Option<NodeId>> {
        Ok(self
            .nodes()
            .iter()
            .find(|(_, node)| node.parent == dir.0 && node.name == name)
            .map(|(id, _)| NodeId(*id)))
    }

    fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
        let entries = self
            .nodes()
            .iter()
            .filter(|(_, node)| node.parent == dir.0)
            .map(|(id, node)| (*id, node.clone()))
            .collect();
        Ok(Box::new(Listing(entries, 0)))
    }

    fn open(&self, node: NodeId, _: Stream) -> Result<Arc<dyn BlockSource>> {
        Ok(Arc::new(MemSource::new(self.node(node).data)))
    }

    fn writer(&self) -> Option<&dyn FileSystemWrite> {
        Some(self)
    }
}

impl FileSystemWrite for Volume {
    fn write_support(&self, _: NodeId) -> WriteSupport {
        WriteSupport::all()
    }

    fn create_dir(&self, parent: NodeId, name: &str, _: &NewTimes) -> Result<NodeId> {
        self.add(parent, name, true, Vec::new())
    }

    fn create_dir_as(
        &self,
        parent: NodeId,
        name: &str,
        _: &NewTimes,
        owner: Owner,
    ) -> Result<NodeId> {
        let id = self.add(parent, name, true, Vec::new())?;
        let mut nodes = self.nodes();
        let node = nodes.get_mut(&id.0).unwrap();
        node.mode = owner.mode;
        node.owner = (owner.user, owner.group);
        Ok(id)
    }

    fn create_file(
        &self,
        parent: NodeId,
        name: &str,
        data: &mut dyn std::io::Read,
        _: u64,
        _: &NewTimes,
        _: &mut dyn FnMut(u64) -> ControlFlow<()>,
    ) -> Result<NodeId> {
        let mut bytes = Vec::new();
        data.read_to_end(&mut bytes).unwrap();
        self.add(parent, name, false, bytes)
    }

    fn overwrite(
        &self,
        node: NodeId,
        data: &mut dyn std::io::Read,
        _: u64,
        _: &NewTimes,
        _: &mut dyn FnMut(u64) -> ControlFlow<()>,
    ) -> Result<()> {
        let mut bytes = Vec::new();
        data.read_to_end(&mut bytes).unwrap();
        self.nodes().get_mut(&node.0).unwrap().data = bytes;
        Ok(())
    }

    fn rename(&self, id: NodeId, parent: NodeId, name: &str) -> Result<()> {
        self.check_name(parent, name)?;
        let mut nodes = self.nodes();
        let node = nodes.get_mut(&id.0).unwrap();
        node.parent = parent.0;
        node.name = name.into();
        Ok(())
    }

    fn remove(&self, id: NodeId) -> Result<()> {
        let mut nodes = self.nodes();
        if nodes.values().any(|node| node.parent == id.0) {
            return Err(Error::NotEmpty);
        }
        nodes.remove(&id.0);
        Ok(())
    }

    fn check_name(&self, parent: NodeId, name: &str) -> Result<()> {
        match self.lookup(parent, name)? {
            Some(_) => Err(Error::AlreadyExists { name: name.into() }),
            None if name.len() > 255 => Err(Error::unsupported("name too long")),
            None => Ok(()),
        }
    }

    fn set_attributes(&self, node: NodeId, attributes: FileAttributes) -> Result<()> {
        self.nodes().get_mut(&node.0).unwrap().attributes = attributes.0;
        Ok(())
    }

    fn set_mode(&self, node: NodeId, mode: u32) -> Result<()> {
        self.nodes().get_mut(&node.0).unwrap().mode = u16::try_from(mode).unwrap();
        Ok(())
    }

    fn set_owner(&self, node: NodeId, uid: u32, gid: u32) -> Result<()> {
        self.nodes().get_mut(&node.0).unwrap().owner = (uid, gid);
        Ok(())
    }

    fn close(&self) -> Result<()> {
        Ok(())
    }
}

const SID: &str = "S-1-5-21-1-2-3-1001";

fn context(host: BinHost) -> BinContext {
    BinContext {
        host,
        linux_owner: (1000, 100),
        utc_offset_secs: 3600,
    }
}

fn linux() -> BinContext {
    context(BinHost::Linux {
        uid: 1234,
        gid: 1235,
    })
}

fn windows(sid: Option<&str>) -> BinContext {
    context(BinHost::Windows {
        sid: sid.map(str::to_owned),
    })
}

fn delete(fs: &Volume, context: &BinContext, from: &str, names: &[&str]) -> Result<Vec<String>> {
    let (folder, path): (NodeId, Vec<String>) = if from.is_empty() {
        (fs.root(), Vec::new())
    } else {
        (
            fs.at(from).unwrap(),
            from.split('/').map(str::to_owned).collect(),
        )
    };
    let items: Vec<(NodeId, String)> = names
        .iter()
        .map(|name| {
            (
                fs.lookup(folder, name).unwrap().unwrap(),
                (*name).to_owned(),
            )
        })
        .collect();
    move_to_trash_in(fs, context, folder, Some(&path), &items).map(|done| done.names)
}

fn restore(fs: &Volume, entries: &[BinEntry]) {
    let done = restore_from_bin(
        fs,
        entries,
        &mut |_, _| Clash::KeepBoth,
        &|_, _| Ok(()),
        &mut |_| ControlFlow::Continue(()),
    )
    .unwrap();
    assert_eq!(done.len(), entries.len());
}

fn empty(fs: &Volume, entries: &[BinEntry]) {
    let remover = |_: NodeId, items: &[(NodeId, String)]| {
        items.iter().try_for_each(|(node, _)| fs.remove(*node))
    };
    let count = empty_bin(fs, entries, &remover, &mut |_| ControlFlow::Continue(())).unwrap();
    assert_eq!(count, entries.len());
}

#[test]
fn a_linux_format_has_a_freedesktop_trash_for_the_settings_owner() {
    for format in ["ext", "ext4", "XFS", "Btrfs", "F2FS"] {
        let fs = Volume::new(format);
        // The host's user does not matter on these: the setting's owner does.
        let TrashTarget::Freedesktop {
            folder: None,
            name,
            owner,
        } = trash_dir_in(fs.as_ref(), &windows(Some(SID)))
        else {
            panic!("{format}");
        };
        assert_eq!(
            (name.as_str(), owner.user, owner.group),
            (".Trash-1000", 1000, 100)
        );
    }
    let fs = Volume::new("ext4");
    let docs = fs.dir(fs.root(), "My Docs");
    fs.file(docs, "a.txt", b"first");
    assert_eq!(
        delete(&fs, &linux(), "My Docs", &["a.txt"]).unwrap(),
        ["a.txt"]
    );
    fs.file(docs, "a.txt", b"second");
    assert_eq!(
        delete(&fs, &linux(), "My Docs", &["a.txt"]).unwrap(),
        ["a 2.txt"]
    );
    assert_eq!(fs.names(".Trash-1000/files"), ["a 2.txt", "a.txt"]);
    assert_eq!(
        fs.names(".Trash-1000/info"),
        ["a 2.txt.trashinfo", "a.txt.trashinfo"]
    );
    let record = String::from_utf8(fs.read(".Trash-1000/info/a 2.txt.trashinfo")).unwrap();
    assert!(
        record.starts_with("[Trash Info]\nPath=My%20Docs/a.txt\nDeletionDate=20"),
        "{record}"
    );
    let folder = fs.node(fs.at(".Trash-1000").unwrap());
    assert_eq!((folder.mode, folder.owner), (0o700, (1000, 100)));
    let info = fs.node(fs.at(".Trash-1000/info/a.txt.trashinfo").unwrap());
    assert_eq!((info.mode, info.owner), (0o600, (1000, 100)));
    // What is already there is not deleted into itself.
    assert!(delete(&fs, &linux(), ".Trash-1000/files", &["a.txt"]).is_err());
    assert!(delete(&fs, &linux(), "", &[".Trash-1000"]).is_err());

    let listed = list_bin(fs.as_ref()).unwrap();
    assert_eq!(listed.len(), 2);
    for entry in &listed {
        assert_eq!(entry.kind, BinKind::Linux);
        assert_eq!(entry.original_name.as_deref(), Some("a.txt"));
        assert_eq!(
            entry.original_folder.as_deref(),
            Some(&["My Docs".to_owned()][..])
        );
        assert!(entry.deleted.is_some() && entry.size.is_some());
    }
    let (first, second): (Vec<BinEntry>, Vec<BinEntry>) =
        listed.into_iter().partition(|entry| entry.name == "a.txt");
    restore(&fs, &first);
    assert_eq!(fs.read("My Docs/a.txt"), b"first");
    empty(&fs, &second);
    assert!(fs.names(".Trash-1000/files").is_empty());
    assert!(fs.names(".Trash-1000/info").is_empty());
}

#[test]
fn a_trash_with_bad_records_lists_what_is_there_and_nothing_more() {
    let fs = Volume::new("Btrfs");
    let bin = fs.dir(fs.root(), ".Trash-0");
    let files = fs.dir(bin, "files");
    let info = fs.dir(bin, "info");
    // Not a user's trash: never listed.
    let other = fs.dir(fs.root(), ".Trash-me");
    let other_files = fs.dir(other, "files");
    fs.file(other_files, "x", b"");
    for (name, record) in [
        ("up", "[Trash Info]\nPath=../x\n"),
        ("absolute", "[Trash Info]\nPath=/etc/passwd\n"),
        ("loop", "[Trash Info]\nPath=.Trash-0/files/loop\n"),
        ("garbage", "\u{0}\u{1}"),
    ] {
        fs.file(files, name, b"d");
        fs.file(info, &format!("{name}.trashinfo"), record.as_bytes());
    }
    fs.file(files, "huge", b"d");
    let mut huge = b"[Trash Info]\nPath=ok\n".to_vec();
    huge.resize(17 * 1024, b'#');
    fs.file(info, "huge.trashinfo", &huge);
    fs.file(files, "no record", b"d");
    fs.file(info, "no item.trashinfo", b"[Trash Info]\nPath=gone\n");
    fs.file(info, "..trashinfo", b"[Trash Info]\nPath=dot\n");
    fs.file(info, "unrelated", b"");
    let listed = list_bin(fs.as_ref()).unwrap();
    let mut names: Vec<&str> = listed.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "absolute",
            "garbage",
            "huge",
            "loop",
            "no item",
            "no record",
            "up"
        ]
    );
    for entry in &listed {
        if entry.name == "no item" {
            assert!(entry.node.is_none() && entry.record.is_some());
        } else {
            assert_eq!(entry.original_folder, None, "{}", entry.name);
            assert_eq!(entry.original_name, None, "{}", entry.name);
        }
    }
    // They all go back to the top folder, or are cleared away.
    restore(
        &fs,
        &listed
            .iter()
            .filter(|e| e.node.is_some())
            .cloned()
            .collect::<Vec<_>>(),
    );
    assert!(fs.at("absolute").is_some() && fs.at("up").is_some());
}

#[test]
fn a_long_name_fits_its_record_beside_it() {
    let fs = Volume::new("ext2");
    let long = format!("{}.txt", "n".repeat(251));
    fs.file(fs.root(), &long, b"d");
    let names = delete(&fs, &linux(), "", &[&long]).unwrap();
    assert!(names[0].len() + ".trashinfo".len() <= 255 && names[0].ends_with(".txt"));
    let listed = list_bin(fs.as_ref()).unwrap();
    assert_eq!(listed[0].original_name.as_deref(), Some(long.as_str()));
}

#[test]
fn a_shared_format_takes_the_bin_of_the_system_deleting() {
    for format in ["FAT12", "FAT16", "FAT32", "exFAT", "UDF"] {
        let fs = Volume::new(format);
        assert!(matches!(
            trash_dir_in(fs.as_ref(), &linux()),
            TrashTarget::Freedesktop { name, owner, .. }
                if name == ".Trash-1234" && owner.group == 1235
        ));
        assert!(matches!(
            trash_dir_in(fs.as_ref(), &context(BinHost::MacOs { uid: 502 })),
            TrashTarget::Create {
                kind: BinKind::Mac,
                ..
            }
        ));
        assert!(matches!(
            trash_dir_in(fs.as_ref(), &windows(Some(SID))),
            TrashTarget::CreateWindows { container: None, user } if user == SID
        ));
        // A Windows that cannot say who it is makes no bin.
        for sid in [None, Some("Users")] {
            assert!(matches!(
                trash_dir_in(fs.as_ref(), &windows(sid)),
                TrashTarget::Unavailable(_)
            ));
        }
    }
}

#[test]
fn every_systems_bin_on_one_fat_stick_is_listed_and_restored() {
    let fs = Volume::new("FAT32");
    for name in ["w.txt", "l.txt", "m.txt"] {
        fs.file(fs.root(), name, name.as_bytes());
    }
    // Another Mac user's bin is there already; ours is made beside it.
    let trashes = fs.dir(fs.root(), ".Trashes");
    fs.dir(trashes, "501");
    delete(&fs, &windows(Some(SID)), "", &["w.txt"]).unwrap();
    delete(&fs, &linux(), "", &["l.txt"]).unwrap();
    delete(&fs, &context(BinHost::MacOs { uid: 502 }), "", &["m.txt"]).unwrap();
    // No permissions on FAT, but Windows' attributes and its desktop.ini.
    let user = format!("$RECYCLE.BIN/{SID}");
    assert_eq!(
        fs.node(fs.at(&user).unwrap()).attributes,
        atlas_ntfs::recycle::FOLDER_ATTRIBUTES
    );
    assert!(fs.at(&format!("{user}/desktop.ini")).is_some());
    assert_eq!(fs.names(".Trashes"), ["501", "502"]);
    assert!(fs.at(".Trashes/502/m.txt").is_some());
    // A later delete from a Windows that does not know its SID uses the folder that is there.
    fs.file(fs.root(), "again.txt", b"");
    delete(&fs, &windows(None), "", &["again.txt"]).unwrap();

    let listed = list_bin(fs.as_ref()).unwrap();
    let mut originals: Vec<(&str, BinKind)> =
        listed.iter().map(|e| (e.display_name(), e.kind)).collect();
    originals.sort_by_key(|(name, _)| *name);
    assert_eq!(
        originals,
        [
            ("again.txt", BinKind::Windows),
            ("l.txt", BinKind::Linux),
            ("m.txt", BinKind::Mac),
            ("w.txt", BinKind::Windows),
        ]
    );
    restore(&fs, &listed);
    for name in ["w.txt", "l.txt", "m.txt", "again.txt"] {
        assert!(fs.at(name).is_some(), "{name}");
    }
    assert!(list_bin(fs.as_ref()).unwrap().is_empty());
}

#[test]
fn formats_with_no_bin_say_so() {
    for format in ["littlefs", "AFFS", "OFS", "SquashFS", "cramfs", "ISO 9660"] {
        let fs = Volume::new(format);
        fs.file(fs.root(), "a", b"");
        assert!(matches!(
            trash_dir_in(fs.as_ref(), &linux()),
            TrashTarget::Unavailable(_)
        ));
        assert!(matches!(
            delete(&fs, &linux(), "", &["a"]),
            Err(Error::Unsupported(_))
        ));
        assert!(list_bin(fs.as_ref()).unwrap().is_empty());
    }
}
