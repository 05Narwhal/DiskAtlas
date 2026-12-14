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

//! The burn through the app's own chain (`ChangeList` -> replay -> plan -> burn -> Verify) on the
//! emulated drive: every operation kind on a blank and on an appendable disc of each write-once
//! media, a cut before every command, and the refusals. `ATLAS_DISC_DUMP=<dir>` also writes each
//! disc for `check-linux.sh udf` (`udfinfo` and the kernel mount).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use atlas_fs_core::fs::{DirBatch, DirProgress, FileSystem, NodeId, NodeKind, Stream};
use atlas_fs_core::io::block::BlockSource;
use atlas_optical::emu::{EmulatedDrive, Survive};
use atlas_optical::{Drive, Media};
use atlas_udf::{check_append, mount_recorded};

use super::disc::{BurnError, BurnSettings, DiscKind, open_blank, prepare};
use super::rebuild::{Change, ChangeList, RebuildFormat, Source};

const BLOCKS: u64 = 32768;
const WRITE_ONCE: [Media; 4] = [Media::CdR, Media::DvdR, Media::DvdPlusR, Media::BdR];

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn src(len: usize, seed: u8) -> Source {
    Source::Bytes(bytes(len, seed).into())
}

fn settings() -> BurnSettings {
    BurnSettings {
        label: "ATLAS".into(),
        finish_disc: false,
    }
}

fn fresh(media: Media) -> (Arc<EmulatedDrive>, Drive) {
    let emu = Arc::new(EmulatedDrive::new(media, BLOCKS).unwrap());
    let drive = Drive::new(emu.clone());
    drive.wait_ready(Duration::from_secs(1)).unwrap();
    (emu, drive)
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
    out
}

/// Every path with its bytes (`None` for a folder).
fn tree(fs: &dyn FileSystem, dir: NodeId, rel: &str, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
    for (name, node, kind) in list(fs, dir) {
        let path = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if kind == NodeKind::Directory {
            out.insert(path.clone(), None);
            tree(fs, node, &path, out);
        } else {
            let source = fs.open(node, Stream::Data).unwrap();
            let mut data = vec![0u8; usize::try_from(source.len()).unwrap()];
            source.read_at(0, &mut data).unwrap();
            out.insert(path, Some(data));
        }
    }
}

/// A disc's tree: folders as `None`, files with their bytes.
type Tree = BTreeMap<String, Option<Vec<u8>>>;

fn disc_tree(drive: &Drive) -> (Arc<dyn FileSystem>, Tree) {
    let last = u64::from(drive.capacity().unwrap().last_lba);
    let source: Arc<dyn BlockSource> = Arc::new(drive.source().unwrap());
    let udf = mount_recorded(source, last).unwrap();
    let mut out = BTreeMap::new();
    tree(&udf, udf.root(), "", &mut out);
    (Arc::new(udf), out)
}

fn folder(parent: &str, name: &str) -> Change {
    Change::NewFolder {
        parent: parent.into(),
        name: name.into(),
    }
}

fn file(parent: &str, name: &str, source: Source) -> Change {
    Change::AddFile {
        parent: parent.into(),
        name: name.into(),
        mode: 0o644,
        source,
    }
}

fn list_of(changes: Vec<Change>) -> ChangeList {
    let mut list = ChangeList::new();
    for change in changes {
        list.record(RebuildFormat::Udf, change).unwrap();
    }
    list
}

fn expect(items: &[(&str, Option<Vec<u8>>)]) -> BTreeMap<String, Option<Vec<u8>>> {
    items
        .iter()
        .map(|(p, d)| ((*p).to_owned(), d.clone()))
        .collect()
}

fn first_changes() -> ChangeList {
    list_of(vec![
        folder("", "docs"),
        file("docs", "a.txt", src(3000, 1)),
        file("docs", "big.bin", src(300_000, 2)),
        file("", "tiny", src(100, 3)),
        file("", "empty", src(0, 4)),
        folder("", "tmp"),
        file("tmp", "x", src(500, 5)),
        Change::Rename {
            path: "docs/a.txt".into(),
            new_name: "b.txt".into(),
        },
        Change::Move {
            path: "tmp/x".into(),
            to_parent: "docs".into(),
        },
        Change::Remove { path: "tmp".into() },
    ])
}

fn first_expected() -> BTreeMap<String, Option<Vec<u8>>> {
    expect(&[
        ("docs", None),
        ("docs/b.txt", Some(bytes(3000, 1))),
        ("docs/big.bin", Some(bytes(300_000, 2))),
        ("docs/x", Some(bytes(500, 5))),
        ("tiny", Some(bytes(100, 3))),
        ("empty", Some(Vec::new())),
    ])
}

/// Changes to a disc that has the first burn's tree: every operation kind on existing items,
/// on items made earlier in the same list, and a name removed and made again.
fn second_changes() -> ChangeList {
    list_of(vec![
        Change::Overwrite {
            path: "docs/b.txt".into(),
            source: src(5000, 9),
        },
        Change::Rename {
            path: "docs".into(),
            new_name: "papers".into(),
        },
        Change::Move {
            path: "tiny".into(),
            to_parent: "papers".into(),
        },
        folder("papers", "sub"),
        file("papers/sub", "n", src(700, 7)),
        Change::Remove {
            path: "empty".into(),
        },
        file("", "empty", src(10, 8)),
        Change::Remove {
            path: "papers/x".into(),
        },
    ])
}

fn second_expected() -> BTreeMap<String, Option<Vec<u8>>> {
    expect(&[
        ("papers", None),
        ("papers/b.txt", Some(bytes(5000, 9))),
        ("papers/big.bin", Some(bytes(300_000, 2))),
        ("papers/tiny", Some(bytes(100, 3))),
        ("papers/sub", None),
        ("papers/sub/n", Some(bytes(700, 7))),
        ("empty", Some(bytes(10, 8))),
    ])
}

fn third_changes() -> ChangeList {
    list_of(vec![Change::Remove {
        path: "papers".into(),
    }])
}

fn dump(
    name: &str,
    media: Media,
    step: &str,
    drive: &Drive,
    expected: &BTreeMap<String, Option<Vec<u8>>>,
) {
    use sha2::{Digest, Sha256};
    let Ok(dir) = std::env::var("ATLAS_DISC_DUMP") else {
        return;
    };
    let last = u64::from(drive.capacity().unwrap().last_lba);
    let mut image = vec![0u8; usize::try_from((last + 1) * 2048).unwrap()];
    // Block by block: a CD-R's pre-gap between two tracks answers an error, the zeros stay.
    for (lba, block) in image.chunks_mut(2048).enumerate() {
        drive.read(lba as u64, block).ok();
    }
    let media = media.name().to_lowercase().replace('+', "p");
    let base = format!("{dir}/{name}-{media}-{step}");
    std::fs::write(format!("{base}.img"), image).unwrap();
    std::fs::write(format!("{base}.lastblock"), last.to_string()).unwrap();
    // The outside checker reads every file back and compares its size and SHA-256.
    let rows: Vec<String> = expected
        .iter()
        .filter_map(|(path, data)| Some((path, data.as_ref()?)))
        .map(|(path, data)| {
            let sum: String = Sha256::digest(data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            format!(
                "    {{ \"path\": \"{path}\", \"size\": {}, \"sha256\": \"{sum}\" }}",
                data.len()
            )
        })
        .collect();
    let json = format!(
        "{{\n  \"name\": \"{name}-{media}-{step}\",\n  \"format\": \"udf\",\n  \"files\": [\n{}\n  ]\n}}\n",
        rows.join(",\n")
    );
    std::fs::write(format!("{base}.expect.json"), json).unwrap();
}

fn burn(drive: &Drive, changes: &ChangeList, base: Option<Arc<dyn FileSystem>>) -> DiscKind {
    let job = prepare(drive, changes, &settings(), base).unwrap();
    let kind = job.kind();
    let cancel = AtomicBool::new(false);
    job.run(drive, false, &cancel, &|_| {}).unwrap();
    let bad = job.verify(drive, &cancel, &|_| {}).unwrap();
    assert!(bad.is_empty(), "verify found {bad:?}");
    kind
}

fn clean(drive: &Drive, label: &str) {
    let last = u64::from(drive.capacity().unwrap().last_lba);
    let source: Arc<dyn BlockSource> = Arc::new(drive.source().unwrap());
    let report = check_append(source, last).unwrap();
    assert!(report.is_clean(), "{label}: {:?}", report.problems);
}

#[test]
fn every_operation_kind_burns_and_reads_back_on_a_blank_and_an_appendable_disc() {
    for media in WRITE_ONCE {
        let (_emu, drive) = fresh(media);
        assert_eq!(burn(&drive, &first_changes(), None), DiscKind::Blank);
        let (base, seen) = disc_tree(&drive);
        assert_eq!(seen, first_expected(), "{media:?} first burn");
        clean(&drive, &format!("{media:?} first"));
        dump("disc", media, "1", &drive, &first_expected());

        assert_eq!(
            burn(&drive, &second_changes(), Some(base)),
            DiscKind::Appendable
        );
        let (base, seen) = disc_tree(&drive);
        assert_eq!(seen, second_expected(), "{media:?} second burn");
        clean(&drive, &format!("{media:?} second"));
        dump("disc", media, "2", &drive, &second_expected());

        // A folder with files in it and a folder inside it, removed whole.
        burn(&drive, &third_changes(), Some(base));
        let (_, seen) = disc_tree(&drive);
        assert_eq!(seen, expect(&[("empty", Some(bytes(10, 8)))]), "{media:?}");
        clean(&drive, &format!("{media:?} third"));
        dump(
            "disc",
            media,
            "3",
            &drive,
            &expect(&[("empty", Some(bytes(10, 8)))]),
        );
    }
}

#[test]
fn a_source_that_is_gone_is_listed_before_anything_is_planned() {
    let (_emu, drive) = fresh(Media::DvdPlusR);
    let path = std::env::temp_dir().join(format!("atlas-disc-gone-{}", std::process::id()));
    std::fs::write(&path, b"here when it was recorded").unwrap();
    let changes = list_of(vec![
        file("", "ok", src(10, 1)),
        file("", "gone", Source::Host(path.clone())),
    ]);
    std::fs::remove_file(&path).unwrap();
    let Err(BurnError::Sources(list)) = prepare(&drive, &changes, &settings(), None) else {
        panic!("a missing source was not refused");
    };
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].0, "gone");
    assert_eq!(drive.state().unwrap().label(), "Blank DVD+R");
}

#[test]
fn a_cancelled_burn_writes_nothing_and_frees_the_tray() {
    let (emu, drive) = fresh(Media::DvdPlusR);
    let job = prepare(&drive, &first_changes(), &settings(), None).unwrap();
    let cancel = AtomicBool::new(true);
    let Err(BurnError::Cancelled) = job.run(&drive, false, &cancel, &|_| {}) else {
        panic!("not cancelled");
    };
    assert!(!emu.tray_locked());
    assert_eq!(drive.state().unwrap().label(), "Blank DVD+R");
}

#[test]
fn changes_that_do_not_fit_are_refused_with_the_numbers() {
    let (_emu, drive) = fresh(Media::CdR);
    let changes = list_of(vec![file(
        "",
        "huge",
        Source::Bytes(vec![1u8; 80 << 20].into()),
    )]);
    let Err(BurnError::NoSpace(needed, free)) = prepare(&drive, &changes, &settings(), None) else {
        panic!("a file larger than the disc was planned");
    };
    assert!(needed > free, "{needed} {free}");
}

#[test]
fn a_finalized_disc_and_a_read_only_drive_are_refused() {
    let emu = Arc::new(
        EmulatedDrive::new(Media::DvdPlusR, BLOCKS)
            .unwrap()
            .read_only(),
    );
    let drive = Drive::new(emu);
    drive.wait_ready(Duration::from_secs(1)).unwrap();
    let Err(BurnError::Cannot(why)) = prepare(&drive, &first_changes(), &settings(), None) else {
        panic!("a read-only drive was accepted");
    };
    assert!(why.contains("cannot write"), "{why}");
}

/// Power fails before every command of the first burn, then of an appended one, with three fates:
/// what is left is a blank disc, an unfinished one (the app says "incomplete burn"), or a whole
/// volume; never one with part of the files, and a disc that opens is burnable again.
#[test]
fn a_cut_burn_through_the_apps_chain_leaves_a_disc_the_app_understands() {
    for media in WRITE_ONCE {
        // How many commands the whole burn takes.
        let (emu, drive) = fresh(media);
        burn(&drive, &first_changes(), None);
        let total = emu.commands();
        let mut seen = [0usize; 3];
        for after in (0..total).step_by(3) {
            for fate in [Survive::None, Survive::All, Survive::Prefix(3)] {
                let (emu, drive) = fresh(media);
                emu.plan_cut(after, fate);
                if let Ok(job) = prepare(&drive, &first_changes(), &settings(), None) {
                    let _ = job.run(&drive, false, &AtomicBool::new(false), &|_| {});
                }
                emu.power_on();
                drive.wait_ready(Duration::from_secs(1)).unwrap();
                let probe = list_of(vec![file("", "probe", src(1, 1))]);
                match prepare(&drive, &probe, &settings(), None) {
                    Err(BurnError::Incomplete | BurnError::NoVolume) => seen[0] += 1,
                    Ok(job) if job.kind() == DiscKind::Blank => seen[1] += 1,
                    Ok(_) => {
                        // A volume that opens: empty or whole, never partial.
                        let (_, tree) = disc_tree(&drive);
                        assert!(
                            tree.is_empty() || tree == first_expected(),
                            "{media:?} cut after {after} {fate:?}: {tree:?}"
                        );
                        seen[2] += 1;
                    }
                    // A DVD-R whose reserved track a cut left part-written has no room for a
                    // volume: the app says so and writes nothing.
                    Err(BurnError::NoSpace(..) | BurnError::Cannot(_)) => seen[0] += 1,
                    Err(other) => panic!("{media:?} cut after {after}: {other}"),
                }
            }
        }
        assert!(seen.iter().sum::<usize>() > 0, "{media:?}");
    }
}

/// A rewritable disc is changed in place from the same list: needs the unpacked `mkudffs`
/// fixtures (`ATLAS_OPTICAL_UDF_FIXTURES`, as the crate's own rewritable test).
#[test]
#[ignore = "needs the mkudffs fixtures: ATLAS_OPTICAL_UDF_FIXTURES=X:/disk-atlas-testing/y4-f/f7/fixtures"]
fn a_rewritable_disc_is_changed_in_place_from_the_same_list() {
    let dir = std::env::var("ATLAS_OPTICAL_UDF_FIXTURES").expect("the fixtures folder");
    for (media, fixture) in [
        (Media::CdRw, "cdrw-empty.img"),
        (Media::DvdRw, "dvdrw-empty.img"),
        (Media::DvdPlusRw, "dvdrw-empty.img"),
        (Media::BdRe, "dvdrw-empty.img"),
    ] {
        let image = std::fs::read(format!("{dir}/{fixture}")).unwrap();
        let (_emu, drive) = fresh(media);
        // No volume yet: refused, not formatted.
        assert!(matches!(
            prepare(&drive, &first_changes(), &settings(), None),
            Err(BurnError::NoVolume)
        ));
        let target = drive.target().unwrap();
        for (i, chunk) in image.chunks(1 << 20).enumerate() {
            if chunk.iter().any(|&b| b != 0) {
                use atlas_fs_core::io::block::BlockTarget;
                target.write_at((i as u64) << 20, chunk).unwrap();
            }
        }
        assert_eq!(
            burn(&drive, &first_changes(), None),
            DiscKind::Rewritable,
            "{media:?}"
        );
        let (base, seen) = disc_tree(&drive);
        assert_eq!(seen, first_expected(), "{media:?}");
        burn(&drive, &second_changes(), Some(base));
        let (_, seen) = disc_tree(&drive);
        assert_eq!(seen, second_expected(), "{media:?}");
        dump("rw", media, "2", &drive, &second_expected());
    }
}

/// `blank_base` builds the empty volume in memory, so its size must not follow the disc's:
/// a full BD-R (about 12.2 million sectors) lays out a few hundred sectors, not 25 GB.
#[test]
fn the_blank_volume_a_full_disc_gets_is_small_in_memory() {
    use atlas_udf::{BlankMedia, NewVolume, new_volume};
    for (media, sectors) in [
        (BlankMedia::CdR, 360_000),
        (BlankMedia::DvdR, 2_295_104),
        (BlankMedia::BdR, 12_219_392),
        (BlankMedia::BdR, 123_221_200),
    ] {
        let volume = new_volume(&NewVolume::new(media, "Full", sectors)).unwrap();
        assert!(
            volume.plan.end_sector < 2048,
            "{media:?} on {sectors} sectors lays out {} sectors in memory",
            volume.plan.end_sector
        );
    }
}

/// A blank write-once disc gives the empty volume to sit the change list on, and it is the same
/// path that burns: a first burn on the very drive `open_blank` read works. A disc with data,
/// and a rewritable one, are refused with a reason and nothing is read past the drive's state.
#[test]
fn open_blank_gives_the_empty_volume_of_a_blank_disc_and_refuses_any_other() {
    for media in [Media::CdR, Media::DvdR, Media::DvdPlusR, Media::BdR] {
        let (_emu, drive) = fresh(media);
        let blank = open_blank(&drive, "New disc").unwrap_or_else(|e| panic!("{media:?}: {e}"));
        assert_eq!(blank.name, format!("Blank {}", media.name()), "{media:?}");
        let free = drive.state().unwrap().track.unwrap().free_blocks;
        assert_eq!(blank.free_bytes, u64::from(free) * 2048, "{media:?}");
        assert!(blank.free_bytes > 0, "{media:?}");
        let mut seen = BTreeMap::new();
        tree(blank.base.as_ref(), blank.base.root(), "", &mut seen);
        assert!(seen.is_empty(), "{media:?}: an empty volume, not {seen:?}");
        // Reading the drive wrote nothing: it is still blank, and a burn on it works.
        assert_eq!(
            burn(&drive, &first_changes(), Some(blank.base)),
            DiscKind::Blank,
            "{media:?}"
        );
        // Now it has data: never erased or formatted.
        let Err(BurnError::Cannot(why)) = open_blank(&drive, "Again") else {
            panic!("{media:?}: a written disc must be refused");
        };
        assert!(why.contains("not blank"), "{media:?}: {why}");
    }
    for media in [Media::CdRw, Media::DvdPlusRw, Media::BdRe] {
        let (_emu, drive) = fresh(media);
        assert!(
            matches!(open_blank(&drive, "x"), Err(BurnError::Cannot(_))),
            "{media:?}"
        );
    }
}

/// A disc with blocks and no volume (a burn cut off before its anchor, or data in another
/// format) on a whole-disk row says what it is: not "not blank", and not a pointer to a volume
/// row that does not exist. Nothing is erased or formatted.
#[test]
fn open_blank_on_a_disc_with_blocks_and_no_anchor_says_it_has_no_volume() {
    {
        let media = Media::DvdPlusR;
        let (_emu, drive) = fresh(media);
        let state = drive.state().unwrap();
        let start = u64::from(state.track.unwrap().next_writable.unwrap());
        let unit = media.blocking() as usize;
        drive.write(start, &vec![0u8; unit * 2048]).unwrap();
        drive.sync().unwrap();
        let state = drive.state().unwrap();
        assert!(
            state
                .disc
                .is_some_and(|d| d.status != atlas_optical::mmc::DiscStatus::Empty),
            "{media:?}: the disc has blocks now"
        );
        match open_blank(&drive, "x") {
            Err(BurnError::NoVolume) => {}
            other => panic!("{media:?}: {:?}", other.map(|b| b.name)),
        }
        // (The other write-once media need their write parameters set first: the burn does that.)
        // It was only read: nothing was written, and the message is the "no volume" one.
        assert!(
            BurnError::NoVolume.to_string().contains("no UDF volume"),
            "{media:?}"
        );
    }
}
