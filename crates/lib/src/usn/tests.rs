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

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::atomic::AtomicBool;

use super::record::{ATTR_DIRECTORY, REASON_FILE_DELETE, RecordError, Records, folder_security_id};
use super::tree::{SCAN_ROOT, UsnTree};
use super::wire::{
    ChunkWriter, MAX_CHUNK_PAYLOAD, Reply, Request, StreamLimits, StreamOutcome, WireRecord,
    read_stream, write_reply,
};
use crate::fs::ScanEntry;

fn units(name: &str) -> Vec<u8> {
    name.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn v2(frn: u64, parent: u64, reason: u32, attrs: u32, name: &[u8]) -> Vec<u8> {
    let len = (60 + name.len()).next_multiple_of(8);
    let mut b = vec![0u8; len];
    b[0..4].copy_from_slice(&(len as u32).to_le_bytes());
    b[4..6].copy_from_slice(&2u16.to_le_bytes());
    b[8..16].copy_from_slice(&frn.to_le_bytes());
    b[16..24].copy_from_slice(&parent.to_le_bytes());
    b[24..32].copy_from_slice(&77i64.to_le_bytes());
    b[40..44].copy_from_slice(&reason.to_le_bytes());
    b[52..56].copy_from_slice(&attrs.to_le_bytes());
    b[56..58].copy_from_slice(&(name.len() as u16).to_le_bytes());
    b[58..60].copy_from_slice(&60u16.to_le_bytes());
    b[60..60 + name.len()].copy_from_slice(name);
    b
}

fn v3(frn: u128, parent: u128, attrs: u32, name: &[u8]) -> Vec<u8> {
    let len = (76 + name.len()).next_multiple_of(8);
    let mut b = vec![0u8; len];
    b[0..4].copy_from_slice(&(len as u32).to_le_bytes());
    b[4..6].copy_from_slice(&3u16.to_le_bytes());
    b[8..24].copy_from_slice(&frn.to_le_bytes());
    b[24..40].copy_from_slice(&parent.to_le_bytes());
    b[68..72].copy_from_slice(&attrs.to_le_bytes());
    b[72..74].copy_from_slice(&(name.len() as u16).to_le_bytes());
    b[74..76].copy_from_slice(&76u16.to_le_bytes());
    b[76..76 + name.len()].copy_from_slice(name);
    b
}

fn v4(len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    b[0..4].copy_from_slice(&(len as u32).to_le_bytes());
    b[4..6].copy_from_slice(&4u16.to_le_bytes());
    b
}

#[test]
fn records_valid_pair_and_unknown_version_skipped() {
    let mut buf = v2(10, 5, 0, ATTR_DIRECTORY, &units("dir"));
    buf.extend(v4(48));
    buf.extend(v3(11, 10, 0, &units("fi\u{e9}.txt")));
    let recs: Vec<_> = Records::new(&buf).collect::<Result<_, _>>().unwrap();
    assert_eq!(recs.len(), 2);
    assert_eq!((recs[0].frn, recs[0].parent, recs[0].usn), (10, 5, 77));
    assert!(recs[0].is_dir());
    assert_eq!(recs[0].name(), "dir");
    assert_eq!((recs[1].frn, recs[1].parent), (11, 10));
    assert!(!recs[1].is_dir());
    assert_eq!(recs[1].name(), "fi\u{e9}.txt");
    // An unpaired surrogate is replaced, not an error.
    let lone = v2(1, 5, 0, 0, &[0x00, 0xD8, b'a', 0]);
    let r = Records::new(&lone).next().unwrap().unwrap();
    assert_eq!(r.name(), "\u{fffd}a");
}

#[test]
fn a_folders_security_id_comes_only_from_its_own_record() {
    // A directory record, number 100, sequence 3, with a 72-byte
    // $STANDARD_INFORMATION carrying security id 0x1234.
    let mut r = vec![0u8; 1024];
    r[0..4].copy_from_slice(b"FILE");
    r[0x10..0x12].copy_from_slice(&3u16.to_le_bytes());
    r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
    r[0x16..0x18].copy_from_slice(&3u16.to_le_bytes());
    r[0x18..0x1c].copy_from_slice(&0xA0u32.to_le_bytes());
    r[0x38..0x3c].copy_from_slice(&0x10u32.to_le_bytes());
    r[0x3c..0x40].copy_from_slice(&0x60u32.to_le_bytes());
    r[0x48..0x4c].copy_from_slice(&0x48u32.to_le_bytes());
    r[0x4c..0x4e].copy_from_slice(&0x18u16.to_le_bytes());
    r[0x38 + 0x18 + 0x34..][..4].copy_from_slice(&0x1234u32.to_le_bytes());
    let frn = (3u64 << 48) | 100;
    assert_eq!(folder_security_id(&r, frn), Some(0x1234));

    // Another file has the record now; a file, not a folder; not in use.
    assert_eq!(folder_security_id(&r, (4 << 48) | 100), None);
    for flags in [1u16, 2, 0] {
        let mut other = r.clone();
        other[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
        assert_eq!(folder_security_id(&other, frn), None);
    }
    // No id, the short form, another attribute first, and lengths that lie.
    for (at, value) in [
        (0x38 + 0x18 + 0x34, 0u32),
        (0x48, 0x30),
        (0x38, 0x30),
        (0x3c, 0x1000),
        (0x18, 0x40),
        (0x14, 0xFFFF),
        (0x48, u32::MAX),
    ] {
        let mut bad = r.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(folder_security_id(&bad, frn), None, "{value:#x} at {at:#x}");
    }
    for cut in [0, 3, 0x17, 0x40, 0x84] {
        assert_eq!(folder_security_id(&r[..cut], frn), None, "cut at {cut}");
    }
}

#[test]
fn records_hostile() {
    // Zero length: an error, and the iterator ends.
    let zero = vec![0u8; 64];
    let mut it = Records::new(&zero);
    assert!(matches!(
        it.next(),
        Some(Err(RecordError::BadLength { .. }))
    ));
    assert!(it.next().is_none());
    // Length past the buffer.
    let mut long = v2(1, 5, 0, 0, &units("a"));
    long[0..4].copy_from_slice(&4096u32.to_le_bytes());
    assert!(matches!(
        Records::new(&long).next(),
        Some(Err(RecordError::Truncated { .. }))
    ));
    // Fewer than four bytes.
    assert!(matches!(
        Records::new(&[1, 2]).next(),
        Some(Err(RecordError::Truncated { .. }))
    ));
    // Name past the record.
    let mut past = v2(1, 5, 0, 0, &units("abcd"));
    past[58..60].copy_from_slice(&200u16.to_le_bytes());
    assert!(matches!(
        Records::new(&past).next(),
        Some(Err(RecordError::BadName { .. }))
    ));
    // Name offset inside the header, odd length, empty, offset + length overflowing.
    for (len, off) in [(2u16, 8u16), (3, 60), (0, 60), (0xFFFE, 0xFFFE)] {
        let mut b = v2(1, 5, 0, 0, &units("abcd"));
        b[56..58].copy_from_slice(&len.to_le_bytes());
        b[58..60].copy_from_slice(&off.to_le_bytes());
        assert!(matches!(
            Records::new(&b).next(),
            Some(Err(RecordError::BadName { .. }))
        ));
    }
    // A v2 record shorter than its header.
    let mut short = v2(1, 5, 0, 0, &units("ab"));
    short[0..4].copy_from_slice(&16u32.to_le_bytes());
    short.truncate(16);
    assert!(matches!(
        Records::new(&short).next(),
        Some(Err(RecordError::BadLength { .. }))
    ));
    // Buffer heads.
    assert!(super::record::parse_enum_head(&[0; 7]).is_err());
    assert!(super::record::parse_journal_head(&[]).is_err());
    let (n, rest) = super::record::parse_journal_head(&[1, 0, 0, 0, 0, 0, 0, 0, 9]).unwrap();
    assert_eq!((n, rest), (1, &[9u8][..]));
}

fn tree_of(entries: &[(u128, u128, &str, bool)]) -> UsnTree {
    let mut t = UsnTree::new();
    for &(f, p, n, d) in entries {
        t.upsert(f, p, n, d).unwrap();
    }
    t
}

fn collect(t: &UsnTree, root: u128) -> (Vec<(u64, u64, String, bool)>, crate::fs::ScanSummary) {
    let mut v = Vec::new();
    let s = t.scan(root, &mut |e: ScanEntry<'_>| {
        v.push((
            e.node.0,
            e.parent.0,
            e.name.to_owned(),
            e.kind == crate::fs::NodeKind::Directory,
        ));
        ControlFlow::Continue(())
    });
    (v, s)
}

#[test]
fn tree_scan_skips_orphans_and_cycles_parent_first() {
    let t = tree_of(&[
        (130, 120, "deep.txt", false),
        (120, 110, "sub", true),
        (110, 5, "top", true),
        (140, 999, "orphan.txt", false), // parent unknown
        (50, 51, "cycle-a", true),       // 50 <-> 51, never reaches the root
        (51, 50, "cycle-b", true),
        (5, 51, "root-in-cycle", true), // the root's own record points into the cycle
        (60, 130, "under-a-file", false), // a file cannot hold children
    ]);
    let (v, s) = collect(&t, 5);
    let names: Vec<_> = v.iter().map(|e| e.2.as_str()).collect();
    assert_eq!(names, ["top", "sub", "deep.txt"]);
    // Parent before child, scan-local ids, root children under SCAN_ROOT.
    assert_eq!(v[0].1, SCAN_ROOT.0);
    assert_eq!(v[1].1, v[0].0);
    assert_eq!(v[2].1, v[1].0);
    assert!(v.iter().all(|e| e.0 >= crate::fs::native::FIRST_SCAN_ID.0));
    assert_eq!(s.entries, 3);
    // orphan, two cycle entries, and the file's child; the root's own record is not counted.
    assert_eq!(s.skipped, 4);
}

#[test]
fn tree_apply_and_break() {
    let mut t = UsnTree::new();
    let mut buf = v2(110, 5, 0, ATTR_DIRECTORY, &units("a"));
    buf.extend(v2(111, 110, 0, 0, &units("old")));
    buf.extend(v2(112, 110, 0, 0, &units("gone")));
    for r in Records::new(&buf) {
        t.insert(&r.unwrap()).unwrap();
    }
    // Rename old half ignored, new half upserts; delete removes; move changes parent.
    let mut j = v2(111, 110, 0x1000, 0, &units("old"));
    j.extend(v2(111, 5, 0x2000, 0, &units("new")));
    j.extend(v2(
        112,
        110,
        REASON_FILE_DELETE | 0x8000_0000,
        0,
        &units("gone"),
    ));
    for r in Records::new(&j) {
        t.apply(&r.unwrap()).unwrap();
    }
    assert_eq!(t.len(), 2);
    assert_eq!(t.get(111), Some((5, "new", false)));
    assert!(t.get(112).is_none());
    // Break after the first entry.
    let mut seen = 0;
    t.scan(5, &mut |_| {
        seen += 1;
        ControlFlow::Break(())
    });
    assert_eq!(seen, 1);
    // Limit and bad names.
    let mut small = UsnTree::with_limit(1);
    small.upsert(1, 5, "a", false).unwrap();
    small.upsert(1, 5, "b", false).unwrap(); // replacing is not growing
    assert!(small.upsert(2, 5, "c", false).is_err());
    assert!(small.upsert(1, 5, "", false).is_err());
    assert!(small.upsert(1, 5, &"x".repeat(256), false).is_err());
}

#[test]
fn tree_scan_builds_the_same_index_as_the_paths() {
    let t = tree_of(&[
        (120, 110, "b.txt", false),
        (110, 5, "docs", true),
        (111, 5, "a.txt", false),
    ]);
    let cancel = AtomicBool::new(false);
    let index = super::build_index(&t, 5, "C:", &cancel).unwrap().unwrap();
    assert_eq!(index.len(), 4);
    let parents: HashMap<String, String> = (1..index.len())
        .map(|i| {
            (
                index.name(i).to_owned(),
                index.name(index.parent(i).unwrap()).to_owned(),
            )
        })
        .collect();
    assert_eq!(parents["docs"], "C:");
    assert_eq!(parents["a.txt"], "C:");
    assert_eq!(parents["b.txt"], "docs");
    // A journal has no sizes or dates: they are unknown, never 0.
    assert!(
        (1..index.len()).all(|i| index.entry(i).unwrap().size.is_none()
            && index.entry(i).unwrap().modified.is_none())
    );
}

fn rec(i: u64, name_len: usize) -> WireRecord {
    WireRecord {
        frn: u128::from(i) | (1u128 << 100),
        parent: 5,
        name: "n".repeat(name_len),
        dir: i.is_multiple_of(2),
        deleted: i.is_multiple_of(7),
        hidden: i.is_multiple_of(3),
    }
}

#[test]
fn wire_chunked_snapshot_round_trips() {
    let mut out = Vec::new();
    let mut w = ChunkWriter::new(&mut out, 9);
    let sent: Vec<_> = (0..6000).map(|i| rec(i, 255)).collect();
    for r in &sent {
        w.push(r.clone()).unwrap();
    }
    w.finish(0xABCD, -5).unwrap();
    // More than one frame, each within the chunk cap.
    let mut probe = out.as_slice();
    let mut frames = 0;
    while let Some(f) = crate::ipc::read_frame(&mut probe).unwrap() {
        assert!(f.payload.len() <= MAX_CHUNK_PAYLOAD);
        frames += 1;
    }
    assert!(frames > 2);
    let mut got = Vec::new();
    let end = read_stream(&mut out.as_slice(), 9, StreamLimits::default(), &mut |r| {
        got.push(r);
        true
    })
    .unwrap();
    assert_eq!(got, sent);
    assert_eq!(
        end,
        StreamOutcome::End {
            journal_id: 0xABCD,
            next_usn: -5,
            count: 6000
        }
    );
    // Requests round trip.
    let q = Request::Changes {
        volume: 'C',
        journal_id: 3,
        since_usn: -1,
    };
    let (k, f, p) = q.encode().unwrap();
    assert_eq!(Request::decode(k, f, &p).unwrap(), q);
    assert!(Request::Snapshot { volume: 'c' }.encode().is_err());
}

#[test]
fn wire_hostile_streams_rejected() {
    let stream = |replies: &[Reply]| {
        let mut out = Vec::new();
        for r in replies {
            write_reply(&mut out, 1, r).unwrap();
        }
        out
    };
    let run =
        |bytes: &[u8], limits: StreamLimits| read_stream(&mut &bytes[..], 1, limits, &mut |_| true);
    let chunk = Reply::Chunk(vec![rec(1, 3), rec(2, 3)]);
    let end = |count| Reply::End {
        journal_id: 1,
        next_usn: 2,
        count,
    };
    // Count mismatch, no End, foreign id.
    assert!(run(&stream(&[chunk.clone(), end(3)]), StreamLimits::default()).is_err());
    assert!(
        run(
            &stream(std::slice::from_ref(&chunk)),
            StreamLimits::default()
        )
        .is_err()
    );
    assert!(
        read_stream(
            &mut stream(&[end(0)]).as_slice(),
            2,
            StreamLimits::default(),
            &mut |_| true
        )
        .is_err()
    );
    assert!(run(&stream(&[end(0)]), StreamLimits::default()).is_ok());
    // Record total over the cap.
    let tight = StreamLimits {
        max_records: 1,
        max_bytes: u64::MAX,
    };
    assert!(run(&stream(&[chunk.clone(), end(2)]), tight).is_err());
    // An oversized name is refused by the encoder and by the decoder.
    assert!(Reply::Chunk(vec![rec(1, 256)]).encode().is_err());
    assert!(Reply::Chunk(vec![rec(1, 0)]).encode().is_err());
    let (k, f, mut p) = Reply::Chunk(vec![rec(1, 255)]).encode().unwrap();
    // Name length prefix sits after count(4) + ids(32) + flags(1); make it 256 bytes.
    let at = 4 + 32 + 1;
    p[at..at + 4].copy_from_slice(&256u32.to_le_bytes());
    p.push(b'n');
    assert!(Reply::decode(k, f, &p).is_err());
    // Garbage: bad drive, trailing bytes, unknown kind, truncated frame.
    assert!(Request::decode(0x0302, 0, b"1").is_err());
    assert!(Request::decode(0x0301, 0, b"x").is_err());
    assert!(Request::decode(0x0999, 0, b"").is_err());
    let good = stream(&[end(0)]);
    assert!(run(&good[..good.len() - 1], StreamLimits::default()).is_err());
}

/// Manual timing: `DA_USN_DRIVE=C cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture`
/// from an elevated shell.
#[test]
#[ignore = "needs an elevated shell and DA_USN_DRIVE"]
#[cfg(windows)]
#[allow(clippy::print_stdout)]
fn usn_enumerate_drive() {
    use std::time::Instant;
    let drive = std::env::var("DA_USN_DRIVE").expect("set DA_USN_DRIVE, e.g. C");
    let drive = drive.chars().next().expect("a drive letter");
    let vol = super::Volume::open(drive).expect("open volume (elevated?)");
    let info = vol.query().expect("query journal");
    println!("journal {info:?}");
    let cancel = AtomicBool::new(false);
    let mut tree = UsnTree::new();
    let t0 = Instant::now();
    vol.enumerate(&cancel, &mut tree).expect("enumerate");
    let enumerated = t0.elapsed();
    println!("enumerated {} entries in {enumerated:?}", tree.len());
    let t1 = Instant::now();
    let index = crate::search::build::build_scan(
        crate::search::build::ScanSource {
            root: SCAN_ROOT,
            name: &format!("{}:", drive.to_ascii_uppercase()),
            identity: None,
            scan: &mut |visit| Ok(tree.scan(vol.root_frn(), visit)),
        },
        &cancel,
        &mut |_| {},
        crate::search::build::INDEX_LIMITS,
    )
    .expect("build")
    .expect("not cancelled");
    println!(
        "index of {} entries built in {:?} (skipped {})",
        index.len(),
        t1.elapsed(),
        index.summary().skipped
    );
    // Changes since now: should be a short, quick read.
    let t2 = Instant::now();
    let mut n = 0u64;
    let next = vol
        .read_changes(info.journal_id, info.next_usn, &cancel, &mut |_| {
            n += 1;
            Ok(())
        })
        .expect("read changes");
    println!("{n} changes, next usn {next}, {:?}", t2.elapsed());
}

#[test]
fn tree_scan_leaves_out_ntfs_metafiles_and_keeps_hidden() {
    // $MFT (0, sequence 1), $Extend (11) and its child $UsnJrnl, a reserved
    // record (23), then a user folder and a hidden file in it.
    let seq = |n: u64, r: u64| (n << 48) | r;
    let mut buf = v2(seq(1, 0), 5, 0, 0, &units("$MFT"));
    buf.extend(v2(seq(11, 11), 5, 0, ATTR_DIRECTORY, &units("$Extend")));
    buf.extend(v2(seq(1, 40), seq(11, 11), 0, 0, &units("$UsnJrnl")));
    buf.extend(v2(seq(1, 23), 5, 0, 0, &units("reserved")));
    buf.extend(v2(seq(2, 24), 5, 0, ATTR_DIRECTORY, &units("Users")));
    buf.extend(v2(seq(1, 25), seq(2, 24), 0, 0x2, &units("desktop.ini")));
    let mut t = UsnTree::new();
    for r in Records::new(&buf) {
        t.insert(&r.unwrap()).unwrap();
    }
    let mut seen = Vec::new();
    let s = t.scan(5, &mut |e: ScanEntry<'_>| {
        seen.push((
            e.name.to_owned(),
            e.flags.contains(crate::fs::EntryFlags::HIDDEN),
        ));
        ControlFlow::Continue(())
    });
    assert_eq!(
        seen,
        [
            ("Users".to_owned(), false),
            ("desktop.ini".to_owned(), true)
        ]
    );
    // $UsnJrnl falls out as an orphan; the metafiles themselves are not counted.
    assert_eq!(s.skipped, 1);
}

#[test]
fn a_mirror_from_walk_and_wire_changes_scans_like_the_source() {
    let mut src = UsnTree::new();
    src.upsert(100, 5, "docs", true).unwrap();
    src.upsert(101, 100, "a.txt", false).unwrap();
    src.upsert(102, 5, "b.txt", false).unwrap();
    src.upsert(3, 5, "$Volume", false).unwrap();
    // The snapshot: reference numbers, the root's children under the root.
    let mut snap = Vec::new();
    src.walk(5, &mut |e| {
        snap.push(WireRecord {
            frn: e.frn,
            parent: e.parent,
            name: e.name.to_owned(),
            dir: e.dir,
            deleted: false,
            hidden: e.hidden,
        });
        ControlFlow::Continue(())
    });
    assert_eq!(snap.len(), 3, "metafiles are left out of the walk too");
    assert_eq!((snap[0].frn, snap[0].parent), (100, 5));
    let mut mirror = UsnTree::new();
    for r in &snap {
        mirror.apply_wire(r).unwrap();
    }
    // Then a journal batch: a.txt moves to the root hidden, b.txt goes.
    let moved = WireRecord {
        frn: 101,
        parent: 5,
        name: "a2.txt".into(),
        dir: false,
        deleted: false,
        hidden: true,
    };
    let gone = WireRecord {
        frn: 102,
        parent: 5,
        name: "b.txt".into(),
        dir: false,
        deleted: true,
        hidden: false,
    };
    for r in [&moved, &gone] {
        mirror.apply_wire(r).unwrap();
        if r.deleted {
            src.remove(r.frn);
        } else {
            src.upsert(r.frn, r.parent, &r.name, r.dir).unwrap();
        }
    }
    let list = |t: &UsnTree| {
        let mut v = Vec::new();
        t.walk(5, &mut |e| {
            v.push((e.frn, e.parent, e.name.to_owned()));
            ControlFlow::Continue(())
        });
        v.sort();
        v
    };
    assert_eq!(list(&mirror), list(&src));
    assert_eq!(mirror.get(101), Some((5, "a2.txt", false)));
    assert_eq!(mirror.get(102), None);
}
