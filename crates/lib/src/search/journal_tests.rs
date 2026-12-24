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

//! The change log: what it loads back, what a cut or a crafted record does.

use std::fs::{File, OpenOptions};
use std::io::Cursor;

use super::*;
use crate::fs::{EntryFlags, NodeKind, VolumeIdentity};
use crate::search::index::{NO_RSIZE, NO_SIZE};
use crate::search::kind::classify_entry;
use crate::search::persist::{load, load_journaled, save_journaled};
use crate::search::query::fixtures::Rng;

const ID: VolumeIdentity = VolumeIdentity {
    id: [0x33; 16],
    change: [0; 16],
};

/// A tree to make indexes of, and to compare them with.
#[derive(Debug, Clone)]
struct Item {
    name: String,
    folder: bool,
    size: u64,
    modified: i64,
    children: Vec<Item>,
}

fn file(name: &str, size: u64) -> Item {
    Item {
        name: name.to_owned(),
        folder: false,
        size,
        modified: 1,
        children: Vec::new(),
    }
}

fn dir(name: &str, children: Vec<Item>) -> Item {
    Item {
        name: name.to_owned(),
        folder: true,
        size: NO_SIZE,
        modified: 1,
        children,
    }
}

fn flags_of(item: &Item) -> u16 {
    let kind = if item.folder {
        NodeKind::Directory
    } else {
        NodeKind::File
    };
    let class = classify_entry(&item.name, item.folder, None);
    IndexFlags::new(kind, EntryFlags::EMPTY, false, class).bits()
}

/// The index of `root`, with scan-local ids starting at a number of its own, as every refresh
/// numbers them afresh.
fn index_of(root: &Item, from: u64) -> Index {
    fn walk<'a>(item: &'a Item, parent: u32, out: &mut Vec<(&'a Item, u32)>) {
        let at = out.len() as u32;
        out.push((item, parent));
        for child in &item.children {
            walk(child, at, out);
        }
    }
    let mut entries = Vec::new();
    walk(root, 0, &mut entries);
    let mut names = String::new();
    let mut offsets = vec![0u32];
    for (item, _) in &entries {
        names.push_str(&item.name);
        names.push('\0');
        offsets.push(names.len() as u32);
    }
    let n = entries.len();
    Index::from_parts(IndexParts {
        names: names.into_boxed_str(),
        offsets: offsets.into(),
        parent: entries.iter().map(|e| e.1).collect(),
        node: (0..n as u64)
            .map(|i| {
                if i == 0 {
                    1
                } else {
                    FIRST_SCAN_ID.0 + from + i
                }
            })
            .collect(),
        size: entries.iter().map(|e| e.0.size).collect(),
        modified: entries.iter().map(|e| e.0.modified).collect(),
        rsize: vec![NO_RSIZE; n].into(),
        flags: entries.iter().map(|e| flags_of(e.0)).collect(),
        identity: Some(ID),
        summary: ScanSummary {
            entries: n as u64 - 1,
            skipped: 0,
        },
    })
}

/// One line per entry, path and facts, sorted: what two indexes of one tree share whatever
/// the order of their siblings.
fn lines(index: &Index) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for i in 0..index.len() {
        let path = if i == 0 {
            index.name(0).to_owned()
        } else {
            let parent = index.parent(i).unwrap();
            format!("{}/{}", paths[parent as usize], index.name(i))
        };
        paths.push(path);
    }
    let mut out: Vec<String> = paths
        .into_iter()
        .enumerate()
        .map(|(i, path)| {
            let e = index.entry(i as u32).unwrap();
            let flags = index.flags(i as u32).unwrap().bits();
            format!("{path} {:?} {:?} {flags:#x}", e.size, e.modified)
        })
        .collect();
    out.sort();
    out
}

/// The names in index order.
fn in_order(index: &Index) -> Vec<String> {
    (0..index.len()).map(|i| index.name(i).to_owned()).collect()
}

/// Every node id once.
fn assert_unique_nodes(index: &Index) {
    let mut nodes = index.nodes().to_vec();
    nodes.sort_unstable();
    nodes.dedup();
    assert_eq!(nodes.len(), index.len() as usize);
}

/// Deletes the file when dropped, pass or fail.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
            "disk-atlas-journal-{}-{tag}.idx",
            std::process::id()
        )))
    }

    fn open(&self) -> File {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.0)
            .unwrap()
    }

    fn save(&self, index: &Index) -> Journal {
        let mut out = File::create(&self.0).unwrap();
        save_journaled(index, &mut out).unwrap()
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.0).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn load_bytes(bytes: &[u8]) -> Result<Option<(Index, Journal)>> {
    load_journaled(&mut Cursor::new(bytes), bytes.len() as u64, ID)
}

fn tree() -> Item {
    dir(
        "vol",
        vec![
            dir(
                "docs",
                vec![
                    file("a.txt", 1),
                    dir("sub", vec![file("b.rs", 2), file("c.rs", 3)]),
                    file("z.txt", 4),
                ],
            ),
            file("pic.png", 5),
            dir("empty", vec![]),
        ],
    )
}

/// The folder at `path`, by child numbers.
fn folder_at<'a>(root: &'a mut Item, path: &[usize]) -> &'a mut Item {
    path.iter().fold(root, |item, &k| &mut item.children[k])
}

fn folders(item: &Item, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    if item.folder {
        out.push(path.clone());
        for (k, child) in item.children.iter().enumerate() {
            path.push(k);
            folders(child, path, out);
            path.pop();
        }
    }
}

/// One random change to the tree. `reorder` allows moving a sibling.
fn mutate(root: &mut Item, rng: &mut Rng, serial: &mut u32, reorder: bool) {
    let mut all = Vec::new();
    folders(root, &mut Vec::new(), &mut all);
    let path = all[rng.below(all.len() as u64) as usize].clone();
    let folder = folder_at(root, &path);
    let len = folder.children.len();
    let pick = (len > 0).then(|| rng.below(len.max(1) as u64) as usize);
    *serial += 1;
    let name = format!("n{serial}.dat");
    let at = rng.below(len as u64 + 1) as usize;
    match (rng.below(8), pick) {
        (0, _) => folder.children.insert(at, file(&name, u64::from(*serial))),
        (1, _) => folder.children.insert(
            at,
            dir(
                &name,
                vec![file("in.txt", 9), dir("deeper", vec![file("x", 1)])],
            ),
        ),
        (2, Some(k)) => {
            folder.children.remove(k);
        }
        (3, Some(k)) => {
            let child = &mut folder.children[k];
            child.modified += 1;
            if !child.folder {
                child.size += 10;
            }
        }
        (4, Some(k)) => folder.children[k].name = name,
        // A file becomes a folder, or a folder a file, under the same name.
        (5, Some(k)) => {
            let child = &folder.children[k];
            folder.children[k] = if child.folder {
                file(&child.name, 7)
            } else {
                dir(&child.name, vec![file("was a file", 1)])
            };
        }
        (6, Some(k)) if reorder => {
            let child = folder.children.remove(k);
            let to = rng.below(len as u64) as usize;
            folder.children.insert(to, child);
        }
        _ => folder.modified += 1,
    }
}

#[test]
fn a_log_loads_back_the_tree_it_was_made_from() {
    for (seed, reorder) in [(1u64, false), (2, true), (3, false), (4, true)] {
        let temp = Temp::new(&format!("random-{seed}"));
        let mut rng = Rng(seed);
        let mut model = tree();
        let mut serial = 0;
        let mut current = index_of(&model, 0);
        let mut journal = temp.save(&current);
        for round in 0..60 {
            for _ in 0..=rng.below(4) {
                mutate(&mut model, &mut rng, &mut serial, reorder);
            }
            let next = index_of(&model, round * 1_000);
            journal.push(&current, &next).unwrap();
            current = next;
            // Some records wait, some are written at once.
            if rng.below(3) != 0 {
                journal.append_to(&mut temp.open()).unwrap();
            }
            // Every so often the app restarts: the file's state and journal go on.
            if rng.below(8) == 0 {
                journal.append_to(&mut temp.open()).unwrap();
                let (loaded, reloaded) = load_bytes(&temp.bytes()).unwrap().unwrap();
                assert_eq!(lines(&loaded), lines(&current), "seed {seed} round {round}");
                current = loaded;
                journal = reloaded;
            }
        }
        journal.append_to(&mut temp.open()).unwrap();
        let (loaded, _) = load_bytes(&temp.bytes()).unwrap().unwrap();
        assert_eq!(lines(&loaded), lines(&current), "seed {seed}");
        assert_eq!(loaded.summary().entries, u64::from(current.len()) - 1);
        assert_eq!(loaded.verify(), Ok(()));
        assert_unique_nodes(&loaded);
    }
}

#[test]
fn kept_entries_and_inserts_keep_their_order() {
    let temp = Temp::new("order");
    let mut model = tree();
    let old = index_of(&model, 0);
    let mut journal = temp.save(&old);
    // Inserts first, in the middle, last, two together and a folder; a delete.
    let docs = &mut model.children[0];
    docs.children.insert(0, file("first", 1));
    docs.children.insert(2, file("middle 1", 1));
    docs.children
        .insert(3, dir("middle 2", vec![file("m", 1), file("n", 1)]));
    docs.children.push(file("last", 1));
    model.children.remove(1);
    let new = index_of(&model, 500);
    journal.push(&old, &new).unwrap();
    journal.append_to(&mut temp.open()).unwrap();
    let (loaded, _) = load_bytes(&temp.bytes()).unwrap().unwrap();
    assert_eq!(in_order(&loaded), in_order(&new));
    assert_eq!(lines(&loaded), lines(&new));
}

#[test]
fn nothing_changed_writes_nothing() {
    let temp = Temp::new("same");
    let old = index_of(&tree(), 0);
    let mut journal = temp.save(&old);
    // Every node id differs, as after a refresh, and nothing else.
    let new = index_of(&tree(), 10_000);
    journal.push(&old, &new).unwrap();
    assert_eq!(journal.pending_len(), 0);
    // One changed size is one operation.
    let mut model = tree();
    model.children[1].size += 1;
    let newer = index_of(&model, 20_000);
    journal.push(&new, &newer).unwrap();
    assert_eq!(journal.pending_len(), (RECORD_HEADER + 27) as u64);
}

#[test]
fn a_write_cut_anywhere_loads_the_last_whole_record() {
    let temp = Temp::new("cut");
    let mut model = tree();
    let mut current = index_of(&model, 0);
    let mut journal = temp.save(&current);
    let base_len = temp.bytes().len();
    let mut states = vec![lines(&current)];
    let mut ends = vec![base_len];
    let mut rng = Rng(7);
    let mut serial = 0;
    for round in 0..4 {
        while journal.pending_len() == 0 {
            mutate(&mut model, &mut rng, &mut serial, false);
            let next = index_of(&model, round);
            journal.push(&current, &next).unwrap();
            current = next;
        }
        journal.append_to(&mut temp.open()).unwrap();
        states.push(lines(&current));
        ends.push(temp.bytes().len());
    }
    let whole = temp.bytes();
    for cut in base_len..=whole.len() {
        let complete = ends.iter().rposition(|&end| end <= cut).unwrap();
        let (loaded, _) = load_bytes(&whole[..cut]).unwrap().unwrap();
        assert_eq!(lines(&loaded), states[complete], "cut at {cut}");
    }
    // Zeros, as a power cut can leave, and a damaged byte end the log the same way.
    let mut zeros = whole.clone();
    zeros.resize(whole.len() + 4096, 0);
    let (loaded, _) = load_bytes(&zeros).unwrap().unwrap();
    assert_eq!(lines(&loaded), states[4]);
    let mut damaged = whole.clone();
    damaged[ends[2] - 1] ^= 0x40;
    let (loaded, _) = load_bytes(&damaged).unwrap().unwrap();
    assert_eq!(lines(&loaded), states[1]);
    // After a cut, the next append drops the torn bytes and goes on.
    let cut = &whole[..ends[3] + 5];
    std::fs::write(&temp.0, cut).unwrap();
    let (loaded, mut journal) = load_bytes(cut).unwrap().unwrap();
    let mut model_then = tree();
    model_then.children.push(file("after the cut", 3));
    let next = index_of(&model_then, 99);
    journal.push(&loaded, &next).unwrap();
    journal.append_to(&mut temp.open()).unwrap();
    let (again, _) = load_bytes(&temp.bytes()).unwrap().unwrap();
    assert_eq!(lines(&again), lines(&next));
}

#[test]
fn a_journal_refuses_what_it_does_not_describe() {
    let temp = Temp::new("refuse");
    let old = index_of(&tree(), 0);
    let mut journal = temp.save(&old);
    let mut model = tree();
    model.children.push(file("new", 1));
    let new = index_of(&model, 100);

    // Another index of the same tree is not the one it was made for.
    let twin = index_of(&tree(), 0);
    assert!(matches!(
        journal.push(&twin, &new),
        Err(Error::Unsupported(_))
    ));
    // Another volume.
    let other = index_of(&model, 100).with_identity(VolumeIdentity {
        id: [9; 16],
        change: [0; 16],
    });
    assert!(journal.push(&old, &other).is_err());
    // Real node ids (a volume's): they would be lost.
    let base = index_of(&model, 100);
    let mut nodes = base.nodes().to_vec();
    nodes[2] = 42;
    let real = Index::from_parts(IndexParts {
        names: std::str::from_utf8(base.names_bytes()).unwrap().into(),
        offsets: base.offsets().into(),
        parent: base.parents().into(),
        node: nodes.into(),
        size: base.sizes().into(),
        modified: base.modified_times().into(),
        rsize: base.rsizes().into(),
        flags: base.flag_words().into(),
        identity: Some(ID),
        summary: base.summary(),
    });
    assert!(journal.push(&old, &real).is_err());
    assert_eq!(journal.pending_len(), 0);
    // The journal is as it was.
    journal.push(&old, &new).unwrap();
    journal.append_to(&mut temp.open()).unwrap();

    // Another writer replaced the file: nothing is written into it.
    let mut newer_model = model.clone();
    newer_model.children.push(file("newer", 1));
    let newer = index_of(&newer_model, 200);
    journal.push(&new, &newer).unwrap();
    drop(temp.save(&newer));
    let before = temp.bytes();
    assert!(matches!(
        journal.append_to(&mut temp.open()),
        Err(Error::Unsupported(_))
    ));
    assert_eq!(temp.bytes(), before);
}

#[test]
fn a_long_log_wants_a_new_base() {
    let temp = Temp::new("merge");
    let mut model = tree();
    let mut current = index_of(&model, 0);
    let mut journal = temp.save(&current);
    assert!(!journal.wants_merge());
    let long = "x".repeat(60_000);
    for round in 0..80 {
        model.children.push(file(&format!("{round}{long}"), 1));
        let next = index_of(&model, round);
        journal.push(&current, &next).unwrap();
        current = next;
    }
    assert!(journal.wants_merge());
}

// ---- Records that check out and make no sense ----

/// `base` with one record of `body`, its check right, that claims `entries` afterwards.
fn crafted(base: &[u8], entries: u32, body: &[u8]) -> Vec<u8> {
    let generation = u64::from_le_bytes(base[80..88].try_into().unwrap());
    let mut header = Vec::new();
    header.extend_from_slice(&MARKER);
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(&(body.len() as u32).to_le_bytes());
    header.extend_from_slice(&entries.to_le_bytes());
    header.extend_from_slice(&0u64.to_le_bytes());
    let sum = check(generation, &header, body);
    let mut file = base.to_vec();
    file.extend_from_slice(&header);
    file.extend_from_slice(&sum.to_le_bytes());
    file.extend_from_slice(body);
    file
}

fn op(tag: u8, handles: &[u32]) -> Vec<u8> {
    let mut out = vec![tag];
    for h in handles {
        out.extend_from_slice(&h.to_le_bytes());
    }
    out
}

fn facts(flags: u16) -> Facts {
    Facts {
        size: 1,
        modified: 2,
        rsize: NO_RSIZE,
        flags,
    }
}

fn set(handle: u32, flags: u16) -> Vec<u8> {
    let mut out = op(SET, &[handle]);
    facts(flags).write(&mut out);
    out
}

fn insert(parent: u32, after: u32, flags: u16, name: &[u8]) -> Vec<u8> {
    let mut out = op(INSERT, &[parent, after]);
    facts(flags).write(&mut out);
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(name);
    out
}

#[test]
fn crafted_records_are_corrupt_not_panics() {
    let temp = Temp::new("crafted");
    // 0 vol, 1 docs, 2 a.txt, 3 sub, 4 b.rs, 5 c.rs, 6 z.txt, 7 pic.png, 8 empty
    let index = index_of(&tree(), 0);
    drop(temp.save(&index));
    let base = temp.bytes();
    let n = index.len();
    let of_file = index.flags(2).unwrap().bits();
    let of_folder = index.flags(1).unwrap().bits();

    // What the writer would write is fine.
    for (good, entries) in [
        (op(DELETE, &[7]), n - 1),
        (op(DELETE, &[1]), n - 6),
        (set(2, of_file), n),
        (insert(8, NONE, of_file, b"new"), n + 1),
        (insert(1, 2, of_file, b"new"), n + 1),
        // Two operations in one record.
        ([op(DELETE, &[8]), insert(1, 2, of_file, b"n")].concat(), n),
    ] {
        let file = crafted(&base, entries, &good);
        let (loaded, _) = load_bytes(&file).unwrap().unwrap();
        assert_eq!(loaded.verify(), Ok(()));
        assert_eq!(loaded.len(), entries, "{good:?}");
    }

    let bad: Vec<(&str, u32, Vec<u8>)> = vec![
        ("delete the root", n, op(DELETE, &[0])),
        ("delete nothing", n, op(DELETE, &[n])),
        ("delete far off", n, op(DELETE, &[u32::MAX])),
        (
            "delete twice",
            n - 1,
            [op(DELETE, &[7]), op(DELETE, &[7])].concat(),
        ),
        ("set nothing", n, set(n + 3, of_file)),
        ("set another kind", n, set(2, of_folder)),
        ("reserved flag", n, set(2, of_file | 1 << 15)),
        ("kind class 15", n, set(2, of_file | 0x0F00)),
        ("package file", n, set(2, of_file | IndexFlags::PACKAGE)),
        (
            "system folder, plain child",
            n,
            set(3, of_folder | IndexFlags::SYSTEM_ITEM),
        ),
        (
            "into a deleted folder",
            n - 1,
            [op(DELETE, &[8]), insert(8, NONE, of_file, b"x")].concat(),
        ),
        ("under a file", n + 1, insert(2, NONE, of_file, b"x")),
        ("under nothing", n + 1, insert(n, NONE, of_file, b"x")),
        ("after the root", n + 1, insert(0, 0, of_file, b"x")),
        ("after a stranger", n + 1, insert(8, 2, of_file, b"x")),
        ("after nothing", n + 1, insert(1, n + 1, of_file, b"x")),
        ("zero in a name", n + 1, insert(8, NONE, of_file, b"a\0b")),
        ("not UTF-8", n + 1, insert(8, NONE, of_file, b"\xff")),
        ("wrong count", n + 4, op(DELETE, &[7])),
        ("unknown operation", n, vec![99]),
        ("cut operation", n, vec![DELETE, 1, 0]),
        (
            "name past the body",
            n + 1,
            insert(8, NONE, of_file, b"name")[..34].to_vec(),
        ),
    ];
    for (what, entries, body) in bad {
        let file = crafted(&base, entries, &body);
        let result = load_bytes(&file);
        assert!(matches!(result, Err(Error::Corrupt(_))), "{what}");
        assert!(
            load(&mut Cursor::new(&file), file.len() as u64, ID).is_err(),
            "{what}"
        );
    }
}

#[test]
fn a_log_over_a_base_out_of_pre_order_is_corrupt() {
    let temp = Temp::new("preorder");
    let index = index_of(&tree(), 0);
    drop(temp.save(&index));
    let mut base = temp.bytes();
    let n = index.len() as usize;
    let names_len = u64::from_le_bytes(base[16..24].try_into().unwrap()) as usize;
    let parents = 88 + names_len + (n + 1) * 4;
    // pic.png moves under sub, with z.txt between: each parent is still an earlier folder.
    base[parents + 7 * 4..][..4].copy_from_slice(&3u32.to_le_bytes());
    assert!(load_bytes(&base).unwrap().is_some());
    let file = crafted(&base, index.len() - 1, &op(DELETE, &[2]));
    assert!(matches!(load_bytes(&file), Err(Error::Corrupt(_))));
}

#[test]
fn folders_nested_very_deep_by_a_log_do_not_overflow() {
    let temp = Temp::new("deep");
    let index = index_of(&tree(), 0);
    drop(temp.save(&index));
    let folder = index.flags(1).unwrap().bits();
    let (n, depth) = (index.len(), 200_000u32);
    let mut body = insert(8, NONE, folder, b"d");
    for k in 1..depth {
        body.extend(insert(n + k - 1, NONE, folder, b"d"));
    }
    let file = crafted(&temp.bytes(), n + depth, &body);
    let (loaded, _) = load_bytes(&file).unwrap().unwrap();
    assert_eq!(loaded.len(), n + depth);
}

#[test]
fn random_record_bodies_never_panic() {
    let temp = Temp::new("noise");
    let index = index_of(&tree(), 0);
    drop(temp.save(&index));
    let base = temp.bytes();
    let n = index.len();
    let of_file = index.flags(2).unwrap().bits();
    let of_folder = index.flags(1).unwrap().bits();
    let mut rng = Rng(0xF00D);
    let (mut good, mut bad) = (0, 0);
    for _ in 0..3_000 {
        let mut body = Vec::new();
        for _ in 0..=rng.below(3) {
            let a = rng.below(u64::from(n) + 3) as u32;
            let b = rng.below(u64::from(n) + 3) as u32;
            let flags = if rng.below(2) == 0 {
                of_file
            } else {
                of_folder
            };
            let after = if rng.below(2) == 0 { NONE } else { b };
            body.extend(match rng.below(3) {
                0 => op(DELETE, &[a]),
                1 => set(a, flags),
                _ => insert(a, after, flags, b"q"),
            });
        }
        if rng.below(5) == 0 {
            let at = rng.below(body.len() as u64) as usize;
            body[at] ^= 1 + rng.below(255) as u8;
        }
        // The count is a guess: many of these are refused for it, which is fine.
        let entries = n + rng.below(3) as u32 - 1;
        match load_bytes(&crafted(&base, entries, &body)) {
            Ok(Some((loaded, _))) => {
                assert_eq!(loaded.verify(), Ok(()));
                good += 1;
            }
            Ok(None) => panic!("ours"),
            Err(Error::Corrupt(_)) => bad += 1,
            Err(e) => panic!("unexpected {e:?}"),
        }
    }
    assert!(good > 0 && bad > 0, "{good} {bad}");
}
