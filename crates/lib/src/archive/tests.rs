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

//! Archive engine tests: round trips, hostile names and sizes, passwords and
//! the extraction cache.

use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::fuzz_seeds::{gzip, open_bytes, tar_of, tar_sample, targz_sample, zip_sample};
use super::stream::from_io;
use super::{ArchiveFormat, ArchiveFs, ArchiveOptions, ExtractionCache, Limits, detect};
use crate::error::{CorruptKind, Error};
use crate::fs::{DirBatch, DirProgress, FileSystem, NodeId, NodeKind, Stream};
use crate::io::block::MemSource;

fn temp_dir() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!(
        "da-archive-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn options(limits: Limits) -> ArchiveOptions {
    ArchiveOptions {
        limits,
        cache: Some(Arc::new(
            ExtractionCache::temporary(temp_dir(), 1 << 30).unwrap(),
        )),
        ..ArchiveOptions::default()
    }
}

/// Every path in the tree, folders suffixed with `/`, sorted.
fn paths(fs: &ArchiveFs) -> Vec<String> {
    fn walk(fs: &ArchiveFs, dir: NodeId, prefix: &str, out: &mut Vec<String>) {
        let mut stream = fs.read_dir(dir).unwrap();
        let mut batch = DirBatch::new();
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, 7).unwrap();
            for e in batch.iter() {
                let path = format!("{prefix}{}", e.name);
                if e.kind == NodeKind::Directory {
                    out.push(format!("{path}/"));
                    walk(fs, e.node, &format!("{path}/"), out);
                } else {
                    out.push(path);
                }
            }
            if progress == DirProgress::Done {
                break;
            }
        }
    }
    let mut out = Vec::new();
    walk(fs, fs.root(), "", &mut out);
    out.sort();
    out
}

fn read_path(fs: &ArchiveFs, path: &str) -> crate::error::Result<Vec<u8>> {
    let mut node = fs.root();
    for part in path.split('/') {
        node = fs.lookup(node, part)?.expect("path exists");
    }
    let src = fs.open(node, Stream::Data)?;
    let mut buf = vec![0u8; usize::try_from(src.len()).unwrap()];
    src.read_at(0, &mut buf)?;
    Ok(buf)
}

fn is_limit(e: &Error) -> bool {
    matches!(e, Error::Corrupt(c) if matches!(c.kind, CorruptKind::LimitExceeded { .. }))
}

#[test]
fn zip_round_trip_including_a_cached_entry() {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    w.start_file("stored.txt", stored).unwrap();
    w.write_all(b"stored bytes").unwrap();
    w.add_directory("dir/", stored).unwrap();
    w.start_file("dir/deflated.txt", deflated).unwrap();
    w.write_all(&b"deflated text ".repeat(200)).unwrap();
    // Larger than the in-memory threshold: goes through the cache.
    let big: Vec<u8> = (0..5 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    w.start_file("big.bin", deflated).unwrap();
    w.write_all(&big).unwrap();
    let bytes = w.finish().unwrap().into_inner();

    let fs = ArchiveFs::open(
        Arc::new(MemSource::new(bytes)),
        "t.zip",
        options(Limits::default()),
    )
    .unwrap();
    assert_eq!(fs.format(), ArchiveFormat::Zip);
    // MS-DOS times are the creator's clock: shown as they are, not shifted to the viewer's zone.
    assert!(fs.info().local_times);
    assert_eq!(
        paths(&fs),
        ["big.bin", "dir/", "dir/deflated.txt", "stored.txt"]
    );
    assert_eq!(read_path(&fs, "stored.txt").unwrap(), b"stored bytes");
    assert_eq!(
        read_path(&fs, "dir/deflated.txt").unwrap(),
        b"deflated text ".repeat(200)
    );
    assert_eq!(read_path(&fs, "big.bin").unwrap(), big);
    let dir = fs.lookup(fs.root(), "dir").unwrap().unwrap();
    assert!(matches!(
        fs.open(dir, Stream::Data),
        Err(Error::IsADirectory { .. })
    ));
}

#[test]
fn tar_and_targz_round_trip() {
    for (bytes, name, format) in [
        (tar_sample(), "t.tar", ArchiveFormat::Tar),
        (targz_sample(), "t.tar.gz", ArchiveFormat::TarGz),
        // The name does not matter: the header checksum decides.
        (targz_sample(), "t.bin", ArchiveFormat::TarGz),
    ] {
        let fs = open_bytes(bytes, name).unwrap();
        assert_eq!(fs.format(), format);
        assert_eq!(paths(&fs), ["b.bin", "d/", "d/a.txt", "link"]);
        assert_eq!(read_path(&fs, "d/a.txt").unwrap(), b"hello tar");
        assert_eq!(read_path(&fs, "b.bin").unwrap(), vec![7u8; 700]);
        // The symlink is listed with its target text and is not followed.
        let link = fs.lookup(fs.root(), "link").unwrap().unwrap();
        let meta = fs.metadata(link).unwrap();
        assert_eq!(meta.kind, NodeKind::Symlink);
        assert_eq!(meta.link_target.as_deref(), Some("d/a.txt"));
        // Opening it gives the stored target path, as on every other format.
        let data = fs.open(link, Stream::Data).unwrap();
        let mut buf = vec![0u8; usize::try_from(data.len()).unwrap()];
        data.read_at(0, &mut buf).unwrap();
        assert_eq!(buf, b"d/a.txt");
    }
}

#[test]
fn a_tar_hard_link_is_a_file_with_the_content_of_its_target() {
    let mut b = tar::Builder::new(Vec::new());
    let mut file = tar::Header::new_gnu();
    file.set_size(9);
    file.set_mode(0o644);
    b.append_data(&mut file, "d/a.txt", &b"hello tar"[..])
        .unwrap();
    // A hard link to it, named with a leading "./", and a link to that link.
    for (name, target) in [("one", "./d/a.txt"), ("two", "one"), ("gone", "not/here")] {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Link);
        h.set_size(0);
        h.set_mode(0o644);
        b.append_link(&mut h, name, target).unwrap();
    }
    let fs = open_bytes(b.into_inner().unwrap(), "h.tar").unwrap();
    for name in ["one", "two"] {
        let node = fs.lookup(fs.root(), name).unwrap().unwrap();
        let meta = fs.metadata(node).unwrap();
        assert_eq!(meta.kind, NodeKind::File, "{name}");
        assert_eq!(meta.size, Some(9), "{name}");
        assert_eq!(read_path(&fs, name).unwrap(), b"hello tar", "{name}");
    }
    // A target outside the archive has nothing to show, and is not a symlink.
    let gone = fs.lookup(fs.root(), "gone").unwrap().unwrap();
    assert_eq!(fs.metadata(gone).unwrap().kind, NodeKind::Other);
}

#[test]
fn single_gz_takes_its_name_from_the_header_or_the_file_name() {
    let named = open_bytes(gzip(b"payload", Some("inner.txt")), "whatever.gz").unwrap();
    assert_eq!(named.format(), ArchiveFormat::Gz);
    assert_eq!(paths(&named), ["inner.txt"]);
    assert_eq!(read_path(&named, "inner.txt").unwrap(), b"payload");

    let unnamed = open_bytes(gzip(b"payload", None), "notes.txt.gz").unwrap();
    assert_eq!(paths(&unnamed), ["notes.txt"]);
    assert_eq!(read_path(&unnamed, "notes.txt").unwrap(), b"payload");

    // A hostile stored name loses its path.
    let evil = open_bytes(gzip(b"x", Some("../../evil")), "e.gz").unwrap();
    assert_eq!(paths(&evil), ["evil"]);
}

#[test]
fn detect_tells_single_from_tar_by_the_header() {
    let head = gzip(b"just text, not a tar header", None);
    assert_eq!(detect(&head, "a.tar.gz"), Some(ArchiveFormat::Gz));
    assert_eq!(detect(&targz_sample(), "a.gz"), Some(ArchiveFormat::TarGz));
    assert_eq!(detect(b"nothing known here", "a.bin"), None);
    assert_eq!(detect(&[], ""), None);
}

#[test]
fn hostile_names_stay_inside_the_root() {
    let bytes = tar_of(&[
        ("../../evil", b"1"),
        ("C:\\x", b"2"),
        ("/abs/file", b"3"),
        ("CON", b"4"),
        ("a/./b/../c", b"5"),
        ("./", b""),
        ("..", b""),
        ("dir\\back\\slash.txt", b"6"),
    ]);
    let fs = open_bytes(bytes, "h.tar").unwrap();
    let all = paths(&fs);
    for expected in [
        "evil",
        "x",
        "abs/",
        "abs/file",
        "a/",
        "a/b/",
        "a/b/c",
        "dir/back/slash.txt",
    ] {
        assert!(all.iter().any(|p| p == expected), "{expected} in {all:?}");
    }
    assert!(!all.iter().any(|p| p == "CON"), "device name kept: {all:?}");
    for p in &all {
        assert!(!p.contains(".."), "{p}");
        assert!(!p.contains(':'), "{p}");
        assert!(!p.starts_with('/'), "{p}");
    }
}

#[test]
fn duplicate_names_are_made_unique() {
    let fs = open_bytes(
        tar_of(&[("same.txt", b"1"), ("same.txt", b"2"), ("SAME.txt", b"3")]),
        "d.tar",
    )
    .unwrap();
    assert_eq!(paths(&fs), ["SAME (3).txt", "same (2).txt", "same.txt"]);
    assert_eq!(read_path(&fs, "same.txt").unwrap(), b"1");
    assert_eq!(read_path(&fs, "same (2).txt").unwrap(), b"2");
}

#[test]
fn entry_count_and_depth_caps() {
    let names: Vec<String> = (0..20).map(|i| format!("f{i}")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let bytes = tar_of(&entries);
    let limits = Limits {
        max_entries: 10,
        ..Limits::default()
    };
    let err = ArchiveFs::open(Arc::new(MemSource::new(bytes)), "c.tar", options(limits))
        .err()
        .expect("past the cap");
    assert!(is_limit(&err), "{err}");
    let limits = Limits {
        max_depth: 2,
        ..Limits::default()
    };
    let deep = tar_of(&[("a/b/c/d", b"x")]);
    assert!(ArchiveFs::open(Arc::new(MemSource::new(deep)), "c.tar", options(limits)).is_err());
}

#[test]
fn declared_total_is_capped() {
    let mut bytes = tar_of(&[("big", b"x")]);
    // Size field at offset 124 (12 octal digits): claim about 2 MiB.
    bytes[124..136].copy_from_slice(b"00007777777\0");
    let sum: u32 = bytes[..512]
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u32::from(b)
            }
        })
        .sum();
    bytes[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let limits = Limits {
        min_total_declared: 1024,
        bomb_ratio: 10,
        ..Limits::default()
    };
    let err = ArchiveFs::open(Arc::new(MemSource::new(bytes)), "d.tar", options(limits))
        .err()
        .expect("declared total past the cap");
    assert!(is_limit(&err), "{err}");
}

#[test]
fn a_bomb_stops_at_the_cap() {
    // 8 MiB of zeros in a few KiB; the cap is lowered to 1 MiB at 100:1.
    let bytes = gzip(&vec![0u8; 8 * 1024 * 1024], Some("zeros"));
    let limits = Limits {
        bomb_output: 1024 * 1024,
        bomb_ratio: 100,
        ..Limits::default()
    };
    let fs = ArchiveFs::open(Arc::new(MemSource::new(bytes)), "z.gz", options(limits)).unwrap();
    let err = read_path(&fs, "zeros").unwrap_err();
    assert!(is_limit(&err), "{err}");
    // Under the default limits the same stream is fine (far below 1 GiB).
    let ok = open_bytes(gzip(&vec![0u8; 8 * 1024 * 1024], Some("zeros")), "z.gz").unwrap();
    assert_eq!(read_path(&ok, "zeros").unwrap().len(), 8 * 1024 * 1024);
}

#[test]
fn a_zip_entry_may_not_outgrow_its_declared_size() {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    w.start_file("z", o).unwrap();
    w.write_all(&[0u8; 10_000]).unwrap();
    let mut bytes = w.finish().unwrap().into_inner();
    // Lie: declare 100 bytes in the local and the central header.
    let needle = 10_000u32.to_le_bytes();
    let mut patched = 0;
    for i in 0..bytes.len() - 4 {
        if bytes[i..i + 4] == needle {
            bytes[i..i + 4].copy_from_slice(&100u32.to_le_bytes());
            patched += 1;
        }
    }
    assert!(patched >= 2);
    let fs = open_bytes(bytes, "lie.zip").unwrap();
    assert!(read_path(&fs, "z").is_err());
}

#[test]
fn damaged_input_returns_errors_not_panics() {
    for (name, bytes) in [
        ("a.zip", zip_sample()),
        ("a.tar", tar_sample()),
        ("a.tar.gz", targz_sample()),
        ("a.gz", gzip(b"some text to compress", Some("n"))),
    ] {
        let mut variants: Vec<Vec<u8>> = (0..bytes.len())
            .step_by(37)
            .map(|n| bytes[..n].to_vec())
            .collect();
        for at in (0..bytes.len()).step_by(29) {
            let mut v = bytes.clone();
            v[at] ^= 0xff;
            variants.push(v);
        }
        for v in variants {
            if let Ok(fs) = open_bytes(v, name) {
                for p in paths(&fs) {
                    if !p.ends_with('/') {
                        let _ = read_path(&fs, &p);
                    }
                }
            }
        }
    }
    assert!(open_bytes(b"PK\x03\x04 and then garbage".to_vec(), "x.zip").is_err());
    assert!(open_bytes(Vec::new(), "empty").is_err());
    // A gzip header with nothing after it lists one entry that cannot be read.
    let cut = open_bytes(vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3], "x.gz").unwrap();
    assert!(read_path(&cut, "x").is_err());
}

fn aes_zip() -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .with_aes_encryption(zip::AesMode::Aes256, "secret");
    w.start_file("locked.txt", o).unwrap();
    w.write_all(b"top secret contents").unwrap();
    w.finish().unwrap().into_inner()
}

#[test]
fn aes_zip_passwords() {
    let open = |password: Option<&'static str>| {
        let o = ArchiveOptions {
            password: password
                .map(|p| -> super::PasswordFn { Arc::new(move || Some(p.to_owned())) }),
            ..options(Limits::default())
        };
        ArchiveFs::open(Arc::new(MemSource::new(aes_zip())), "a.zip", o).unwrap()
    };
    // Listing needs no password.
    assert_eq!(paths(&open(None)), ["locked.txt"]);
    assert!(matches!(
        read_path(&open(None), "locked.txt"),
        Err(Error::PasswordRequired)
    ));
    assert!(matches!(
        read_path(&open(Some("wrong")), "locked.txt"),
        Err(Error::WrongPassword)
    ));
    assert_eq!(
        read_path(&open(Some("secret")), "locked.txt").unwrap(),
        b"top secret contents"
    );
}

#[test]
fn cache_evicts_least_recently_used_and_never_an_open_file() {
    let cache = ExtractionCache::temporary(temp_dir(), 100).unwrap();
    let put = |entry: u64, byte: u8| {
        cache.get_or_extract(1, entry, None, &mut |w| {
            w.write_all(&[byte; 40]).map_err(from_io)
        })
    };
    let a = put(1, 0xa).unwrap(); // held open
    let b = put(2, 0xb).unwrap();
    drop(b);
    let c = put(3, 0xc).unwrap(); // 120 > 100: evicts 2; 1 is open so it stays
    assert_eq!(cache.used_bytes(), 80);
    let mut buf = [0u8; 40];
    a.read_at(0, &mut buf).unwrap();
    assert_eq!(buf, [0xa; 40]);
    drop(c);
    // 2 was evicted: it is extracted again, evicting the free file 3 (1 is still open).
    let _again = put(2, 0xb).unwrap();
    assert_eq!(cache.used_bytes(), 80);

    // A file larger than the cap is an error, from the hint or from the stream.
    let big = cache.get_or_extract(1, 9, Some(101), &mut |_| Ok(()));
    assert!(matches!(big, Err(Error::Corrupt(_))));
    let big = cache.get_or_extract(1, 10, None, &mut |w| {
        w.write_all(&[0u8; 101]).map_err(from_io)
    });
    assert!(matches!(big, Err(Error::Corrupt(_))));

    // When every cached file is open, a new one does not fit.
    let cache = ExtractionCache::temporary(temp_dir(), 100).unwrap();
    let put = |entry: u64| {
        cache.get_or_extract(1, entry, None, &mut |w| {
            w.write_all(&[1u8; 60]).map_err(from_io)
        })
    };
    let _held = put(1).unwrap();
    assert!(put(2).is_err());
}

#[test]
fn cache_clears_its_own_files_on_creation() {
    let dir = temp_dir();
    let first = ExtractionCache::new(dir.clone(), 100).unwrap();
    let _kept = first
        .get_or_extract(1, 1, None, &mut |w| w.write_all(b"x").map_err(from_io))
        .unwrap();
    std::fs::write(dir.join("not-ours.txt"), b"keep").unwrap();
    let _second = ExtractionCache::new(dir.clone(), 100).unwrap();
    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["not-ours.txt"]);
    drop((first, _second));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_temporary_cache_removes_its_folder_and_the_sweep_spares_the_living() {
    let base = temp_dir();
    std::fs::create_dir_all(&base).unwrap();
    let named = |n: &str| base.join(format!("disk-atlas-archive-{n}"));
    // A live cache, a dead one (owner file unlocked), a fresh legacy folder, a stranger.
    let live = ExtractionCache::temporary(named("live"), 100).unwrap();
    let _file = live
        .get_or_extract(1, 1, None, &mut |w| w.write_all(b"x").map_err(from_io))
        .unwrap();
    let dead = named("dead");
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::write(dead.join(".atlas-owner"), b"").unwrap();
    std::fs::write(dead.join("atlas-archive-0000000000000001-1.bin"), b"junk").unwrap();
    let legacy = named("legacy");
    std::fs::create_dir_all(&legacy).unwrap();
    let stranger = base.join("not-a-cache");
    std::fs::create_dir_all(&stranger).unwrap();

    assert_eq!(super::sweep_stale_temp_caches(&base), 1);
    assert!(!dead.exists());
    assert!(live.dir().exists() && legacy.exists() && stranger.exists());

    let live_dir = live.dir().to_path_buf();
    drop(_file);
    drop(live);
    assert!(!live_dir.exists(), "the folder goes with its cache");
    std::fs::remove_dir_all(&base).unwrap();
}

fn open_7z(bytes: Vec<u8>, password: Option<&'static str>) -> crate::error::Result<Arc<ArchiveFs>> {
    let o = ArchiveOptions {
        password: password.map(|p| -> super::PasswordFn { Arc::new(move || Some(p.to_owned())) }),
        ..options(Limits::default())
    };
    ArchiveFs::open(Arc::new(MemSource::new(bytes)), "t.7z", o)
}

#[test]
fn sevenz_round_trip_including_a_cached_entry() {
    use super::fuzz_seeds::sevenz_of;
    // Larger than the in-memory threshold: goes through the cache.
    let big: Vec<u8> = (0..5 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let bytes = sevenz_of(
        &[
            ("dir/", b""),
            ("dir/a.txt", b"hello 7z"),
            ("big.bin", &big),
            ("empty", b""),
        ],
        false,
        None,
    );
    let fs = open_7z(bytes, None).unwrap();
    assert_eq!(fs.format(), ArchiveFormat::SevenZ);
    assert_eq!(paths(&fs), ["big.bin", "dir/", "dir/a.txt", "empty"]);
    assert_eq!(read_path(&fs, "dir/a.txt").unwrap(), b"hello 7z");
    assert_eq!(read_path(&fs, "big.bin").unwrap(), big);
    assert_eq!(read_path(&fs, "empty").unwrap(), b"");
    assert_eq!(fs.declared_size(), 8 + big.len() as u64);
}

#[test]
fn sevenz_solid_folder_opens_any_entry() {
    let fs = open_7z(super::fuzz_seeds::sevenz_solid_sample(), None).unwrap();
    assert_eq!(paths(&fs), ["one.txt", "three.txt", "two.txt"]);
    // The last entry decodes (and discards) the two before it.
    assert_eq!(read_path(&fs, "three.txt").unwrap(), b"third file");
    assert_eq!(
        read_path(&fs, "two.txt").unwrap(),
        b"second file ".repeat(50)
    );
    assert_eq!(read_path(&fs, "one.txt").unwrap(), b"first file");
    // The guard counts the discarded bytes: a tiny bomb limit trips on the last entry.
    let tight = Limits {
        bomb_output: 100,
        bomb_ratio: 1,
        ..Limits::default()
    };
    let o = ArchiveOptions {
        limits: tight,
        ..options(tight)
    };
    let fs = ArchiveFs::open(
        Arc::new(MemSource::new(super::fuzz_seeds::sevenz_solid_sample())),
        "t.7z",
        o,
    )
    .unwrap();
    assert!(is_limit(&read_path(&fs, "three.txt").unwrap_err()));
}

#[test]
fn sevenz_aes_passwords() {
    use super::fuzz_seeds::sevenz_of;
    let files: &[(&str, &[u8])] = &[("locked.txt", b"top secret contents")];
    // Encrypted header: listing itself needs the password.
    let both = sevenz_of(files, false, Some(("secret", true)));
    assert!(matches!(
        open_7z(both.clone(), None),
        Err(Error::PasswordRequired)
    ));
    assert!(matches!(
        open_7z(both.clone(), Some("wrong")),
        Err(Error::WrongPassword)
    ));
    let fs = open_7z(both, Some("secret")).unwrap();
    assert_eq!(
        read_path(&fs, "locked.txt").unwrap(),
        b"top secret contents"
    );
    // Plain header, encrypted data: listing works, opening asks.
    let data_only = sevenz_of(files, false, Some(("secret", false)));
    assert_eq!(
        paths(&open_7z(data_only.clone(), None).unwrap()),
        ["locked.txt"]
    );
    assert!(matches!(
        read_path(&open_7z(data_only.clone(), None).unwrap(), "locked.txt"),
        Err(Error::PasswordRequired)
    ));
    assert!(matches!(
        read_path(
            &open_7z(data_only.clone(), Some("wrong")).unwrap(),
            "locked.txt"
        ),
        Err(Error::WrongPassword)
    ));
    assert_eq!(
        read_path(&open_7z(data_only, Some("secret")).unwrap(), "locked.txt").unwrap(),
        b"top secret contents"
    );
}

#[test]
fn sevenz_hostile_headers_are_errors() {
    let good = super::fuzz_seeds::sevenz_sample();
    // Every prefix is an error or a listing, never a panic.
    for len in 0..good.len() {
        let _ = open_7z(good[..len].to_vec(), None);
    }
    // Next-header size past the end of the file.
    let mut bad = good.clone();
    bad[20..28].copy_from_slice(&(good.len() as u64).to_le_bytes());
    assert!(open_7z(bad, None).is_err());
    // Next-header offset that overflows when added to the signature header.
    let mut bad = good.clone();
    bad[12..20].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(open_7z(bad, None).is_err());
    // A header over the configured cap.
    let o = options(Limits {
        max_header_bytes: 4,
        ..Limits::default()
    });
    let Err(e) = ArchiveFs::open(Arc::new(MemSource::new(good.clone())), "t.7z", o) else {
        panic!("a 4-byte header cap must refuse the archive");
    };
    assert!(is_limit(&e), "{e}");
    // An unfinished archive (start header all zero) and a damaged data area.
    let mut bad = good.clone();
    bad[8..32].fill(0);
    assert!(open_7z(bad, None).is_err());
    for at in (32..good.len()).step_by(3) {
        let mut bad = good.clone();
        bad[at] ^= 0xff;
        if let Ok(fs) = open_7z(bad, None) {
            for p in ["dir/a.txt", "b.bin"] {
                let _ = read_path(&fs, p);
            }
        }
    }
}

// ---- writer ----

use super::{CreateOptions, WriteFormat, create};

/// A source tree: `root/{sub/nested.txt, empty, big.bin (5 MiB, non-repeating)}`.
fn write_tree() -> (PathBuf, Vec<u8>) {
    let base = temp_dir();
    let root = base.join("root");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub").join("nested.txt"), b"nested contents").unwrap();
    std::fs::write(root.join("empty"), b"").unwrap();
    let mut x = 0x2545_f491u32;
    let big: Vec<u8> = (0..5 * 1024 * 1024)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect();
    std::fs::write(root.join("big.bin"), &big).unwrap();
    (base, big)
}

fn open_made(
    path: &std::path::Path,
    pw: Option<&'static str>,
) -> crate::error::Result<Arc<ArchiveFs>> {
    let o = ArchiveOptions {
        password: pw.map(|p| -> super::PasswordFn { Arc::new(move || Some(p.to_owned())) }),
        ..options(Limits::default())
    };
    let bytes = std::fs::read(path).unwrap();
    ArchiveFs::open(
        Arc::new(MemSource::new(bytes)),
        &path.file_name().unwrap().to_string_lossy(),
        o,
    )
}

fn check_tree(fs: &ArchiveFs, big: &[u8]) {
    assert_eq!(
        paths(fs),
        [
            "root/",
            "root/big.bin",
            "root/empty",
            "root/sub/",
            "root/sub/nested.txt"
        ]
    );
    assert_eq!(read_path(fs, "root/big.bin").unwrap(), big);
    assert_eq!(read_path(fs, "root/empty").unwrap(), b"");
    assert_eq!(
        read_path(fs, "root/sub/nested.txt").unwrap(),
        b"nested contents"
    );
}

#[test]
fn writer_round_trips_every_format() {
    let (base, big) = write_tree();
    for (format, level) in [
        (WriteFormat::Zip, 6),
        (WriteFormat::Zip, 0),
        (WriteFormat::SevenZ, 1),
        (WriteFormat::SevenZ, 0),
        (WriteFormat::Tar, 6),
        (WriteFormat::TarGz, 6),
        (WriteFormat::TarXz, 6),
        (WriteFormat::TarXz, 0),
        (WriteFormat::TarZst, 3),
    ] {
        let dest = base.join(format!("out{level}.{}", format.extension()));
        let opts = CreateOptions {
            level,
            ..CreateOptions::default()
        };
        let r = create(format, &[base.join("root")], &dest, &opts).unwrap();
        assert_eq!(r.path, dest);
        assert_eq!((r.files, r.bytes), (3, big.len() as u64 + 15));
        check_tree(&open_made(&dest, None).unwrap(), &big);
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn writer_passwords_for_zip_and_7z() {
    let (base, big) = write_tree();
    for format in [WriteFormat::Zip, WriteFormat::SevenZ] {
        let dest = base.join(format!("locked.{}", format.extension()));
        let opts = CreateOptions {
            level: 1,
            password: Some("hunter2".into()),
            ..CreateOptions::default()
        };
        create(format, &[base.join("root")], &dest, &opts).unwrap();
        // 7z hides the header too, so even listing asks; zip asks when reading.
        let without = open_made(&dest, None).and_then(|fs| read_path(&fs, "root/big.bin"));
        assert!(
            matches!(without, Err(Error::PasswordRequired)),
            "{format:?}"
        );
        check_tree(&open_made(&dest, Some("hunter2")).unwrap(), &big);
    }
    let tar = CreateOptions {
        password: Some("x".into()),
        ..CreateOptions::default()
    };
    for format in [
        WriteFormat::Tar,
        WriteFormat::TarGz,
        WriteFormat::TarXz,
        WriteFormat::TarZst,
    ] {
        let dest = base.join(format!("t.{}", format.extension()));
        let e = create(format, &[base.join("root")], &dest, &tar);
        assert!(matches!(e, Err(Error::Unsupported(_))), "{format:?}");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// Reads a split set back: the volumes joined in order, written next to them as the archive
/// without its `.001` (what `cat name.ext.* > name.ext` makes). Checks the volume sizes.
fn join_volumes(first: &std::path::Path, size: u64, count: u32) -> PathBuf {
    let name = first.file_name().unwrap().to_string_lossy().into_owned();
    let stem = name
        .strip_suffix(".001")
        .expect("first volume ends in .001");
    let joined = first.with_file_name(format!("joined-{stem}"));
    let mut out = Vec::new();
    for n in 1..=count {
        let v = first.with_file_name(format!("{stem}.{n:03}"));
        let bytes = std::fs::read(&v).unwrap();
        if n < count {
            assert_eq!(bytes.len() as u64, size, "volume {n} is a full volume");
        } else {
            assert!(
                !bytes.is_empty() && bytes.len() as u64 <= size,
                "last volume"
            );
        }
        out.extend_from_slice(&bytes);
    }
    assert!(
        !first
            .with_file_name(format!("{stem}.{:03}", count + 1))
            .exists(),
        "no volume beyond the count"
    );
    std::fs::write(&joined, out).unwrap();
    joined
}

#[test]
fn writer_split_volumes_join_into_a_readable_archive() {
    let (base, big) = write_tree();
    let cases: [(WriteFormat, Option<&str>, u64); 9] = [
        (WriteFormat::Zip, None, 700 * 1024),
        (WriteFormat::Zip, Some("hunter2"), 700 * 1024),
        (WriteFormat::SevenZ, None, 700 * 1024),
        (WriteFormat::SevenZ, Some("hunter2"), 700 * 1024),
        (WriteFormat::Tar, None, 700 * 1024),
        (WriteFormat::TarGz, None, 700 * 1024),
        (WriteFormat::TarXz, None, 700 * 1024),
        // Many boundaries: the zip and 7z header patches and the tiny entries land
        // in volumes written long before the end.
        (WriteFormat::Zip, None, super::write::MIN_SPLIT),
        (WriteFormat::SevenZ, None, super::write::MIN_SPLIT),
    ];
    for (n, (format, pw, size)) in cases.into_iter().enumerate() {
        let dest = base.join(format!("s{n}.{}", format.extension()));
        let opts = CreateOptions {
            level: 1,
            password: pw.map(Into::into),
            split: Some(size),
            ..CreateOptions::default()
        };
        let r = create(format, &[base.join("root")], &dest, &opts).unwrap();
        assert!(r.volumes > 1, "{format:?}: {} volumes", r.volumes);
        assert_eq!(
            r.path,
            base.join(format!("s{n}.{}.001", format.extension())),
            "{format:?}"
        );
        assert!(
            !dest.exists(),
            "an unsplit file is not left beside the volumes"
        );
        let joined = join_volumes(&r.path, size, r.volumes);
        let pw: Option<&'static str> = pw.map(|_| "hunter2");
        check_tree(&open_made(&joined, pw).unwrap(), &big);
        // The reader opens the set itself, with no joined copy.
        assert!(super::split::is_split_first(&r.path));
        let source = super::split::open_set(&r.path).unwrap();
        assert_eq!(source.len(), std::fs::metadata(&joined).unwrap().len());
        let mut o = ArchiveOptions::default();
        if let Some(p) = pw {
            o.password = Some(Arc::new(move || Some(p.to_owned())));
        }
        let name = super::split::set_name(r.path.file_name().unwrap().to_str().unwrap());
        check_tree(&ArchiveFs::open(source, name, o).unwrap(), &big);
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn writer_split_small_archive_is_one_plain_file_and_rules_hold() {
    let (base, _) = write_tree();
    let src = [base.join("root").join("sub")];
    let opts = CreateOptions {
        split: Some(super::write::MIN_SPLIT),
        ..CreateOptions::default()
    };
    // It fits in one volume: a plain archive, not a lone `.001`.
    let r = create(WriteFormat::Zip, &src, &base.join("one.zip"), &opts).unwrap();
    assert_eq!((r.volumes, &r.path), (1, &base.join("one.zip")));
    // Smaller than the minimum is refused before anything is written.
    let tiny = CreateOptions {
        split: Some(super::write::MIN_SPLIT - 1),
        ..CreateOptions::default()
    };
    let e = create(WriteFormat::Zip, &src, &base.join("tiny.zip"), &tiny).unwrap_err();
    assert!(is_limit(&e));
    // A taken volume name moves the whole set to the next free name; nothing is replaced.
    let all = [base.join("root")];
    std::fs::write(base.join("t.7z.002"), b"precious").unwrap();
    let opts = CreateOptions {
        level: 0,
        split: Some(super::write::MIN_SPLIT * 4),
        ..CreateOptions::default()
    };
    let r = create(WriteFormat::SevenZ, &all, &base.join("t.7z"), &opts).unwrap();
    assert_eq!(r.path, base.join("t (2).7z.001"));
    assert_eq!(std::fs::read(base.join("t.7z.002")).unwrap(), b"precious");
    assert!(!base.join("t.7z.001").exists());
    // Cancelled mid-write: no volume and no temp is left.
    let before = std::fs::read_dir(&base).unwrap().count();
    let done = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen = Arc::clone(&done);
    let cancel = CreateOptions {
        level: 0,
        split: Some(super::write::MIN_SPLIT),
        progress: Some(Arc::new(move |bytes, _| {
            seen.store(1, std::sync::atomic::Ordering::Relaxed);
            bytes < 2 * 1024 * 1024
        })),
        ..CreateOptions::default()
    };
    let e = create(WriteFormat::TarXz, &all, &base.join("x.tar.xz"), &cancel);
    assert!(matches!(e, Err(Error::Cancelled)), "{e:?}");
    assert_eq!(done.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(std::fs::read_dir(&base).unwrap().count(), before);
    let _ = std::fs::remove_dir_all(&base);
}
#[test]
fn writer_never_overwrites() {
    let (base, _) = write_tree();
    let src = [base.join("root").join("sub")];
    let dest = base.join("a.zip");
    std::fs::write(&dest, b"precious").unwrap();
    let r = create(WriteFormat::Zip, &src, &dest, &CreateOptions::default()).unwrap();
    assert_eq!(r.path, base.join("a (2).zip"));
    assert_eq!(std::fs::read(&dest).unwrap(), b"precious");
    let tgz = base.join("p.tar.gz");
    std::fs::write(&tgz, b"x").unwrap();
    let r = create(WriteFormat::TarGz, &src, &tgz, &CreateOptions::default()).unwrap();
    assert_eq!(r.path, base.join("p (2).tar.gz"));
    let r = create(WriteFormat::TarGz, &src, &tgz, &CreateOptions::default()).unwrap();
    assert_eq!(r.path, base.join("p (3).tar.gz"));
    // No temp file is left behind.
    assert!(std::fs::read_dir(&base).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".partial")
    }));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn writer_cancel_and_entry_cap_leave_nothing() {
    let (base, _) = write_tree();
    let src = [base.join("root")];
    let before: Vec<_> = std::fs::read_dir(&base)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let cancel = CreateOptions {
        progress: Some(Arc::new(|_, _| false)),
        ..CreateOptions::default()
    };
    for format in [
        WriteFormat::Zip,
        WriteFormat::SevenZ,
        WriteFormat::Tar,
        WriteFormat::TarGz,
        WriteFormat::TarXz,
        WriteFormat::TarZst,
    ] {
        let dest = base.join(format!("c.{}", format.extension()));
        let e = create(format, &src, &dest, &cancel);
        assert!(matches!(e, Err(Error::Cancelled)), "{format:?}: {e:?}");
    }
    // root, sub, nested.txt, empty, big.bin = 5 entries.
    let capped = CreateOptions {
        max_entries: 2,
        ..CreateOptions::default()
    };
    let e = create(WriteFormat::Zip, &src, &base.join("d.zip"), &capped).unwrap_err();
    assert!(is_limit(&e));
    let mut after: Vec<_> = std::fs::read_dir(&base)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let mut before = before;
    before.sort();
    after.sort();
    assert_eq!(before, after);
    let _ = std::fs::remove_dir_all(&base);
}

// ---- RAR (libarchive). Fixtures are libarchive's own test files, see fixtures/rar/README.txt.

#[cfg(feature = "rar")]
mod rar {
    use super::*;

    const RAR4_COMPRESSED: &[u8] = include_bytes!("fixtures/rar/rar_compress_normal.rar");
    const RAR5_STORED: &[u8] = include_bytes!("fixtures/rar/rar5_stored.rar");
    const RAR5_COMPRESSED: &[u8] = include_bytes!("fixtures/rar/rar5_compressed.rar");
    const RAR5_SOLID: &[u8] = include_bytes!("fixtures/rar/rar5_multiple_files_solid.rar");
    const RAR5_ENCRYPTED: &[u8] = include_bytes!("fixtures/rar/rar5_encrypted.rar");
    const RAR5_ENCRYPTED_NAMES: &[u8] = include_bytes!("fixtures/rar/rar5_encrypted_filenames.rar");

    fn open_rar(bytes: &[u8]) -> crate::error::Result<Arc<ArchiveFs>> {
        ArchiveFs::open(
            Arc::new(MemSource::new(bytes.to_vec())),
            "t.rar",
            options(Limits::default()),
        )
    }

    /// The data libarchive's RAR5 tests generate: `k*k - 3k + 1 + magic` as little-endian i32.
    fn pattern(magic: i32, size: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..size / 4 {
            let k = i32::try_from(i).unwrap() + 1;
            let v = (k * k - 3 * k + 1 + magic).max(0);
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[test]
    fn rar4_lists_and_reads() {
        let fs = open_rar(RAR4_COMPRESSED).unwrap();
        assert_eq!(fs.format(), ArchiveFormat::Rar);
        assert_eq!(detect(RAR4_COMPRESSED, "x"), Some(ArchiveFormat::Rar));
        assert_eq!(
            paths(&fs),
            [
                "LibarchiveAddingTest.html",
                "testdir/",
                "testdir/LibarchiveAddingTest.html",
                "testdir/test.txt",
                "testemptydir/",
                "testlink"
            ]
        );
        assert_eq!(
            read_path(&fs, "testdir/test.txt").unwrap(),
            b"test text document\r\n"
        );
        let html = read_path(&fs, "LibarchiveAddingTest.html").unwrap();
        assert_eq!(html.len(), 20111);
        assert!(html.ends_with(b"</P>\n</BODY>\n</HTML>"));
        assert_eq!(
            read_path(&fs, "testdir/LibarchiveAddingTest.html").unwrap(),
            html
        );
        // The link is listed with its target; opening it gives the target path, never the file.
        let link = fs.lookup(fs.root(), "testlink").unwrap().unwrap();
        let meta = fs.metadata(link).unwrap();
        assert_eq!(meta.kind, NodeKind::Symlink);
        assert_eq!(
            meta.link_target.as_deref(),
            Some("LibarchiveAddingTest.html")
        );
        let data = fs.open(link, Stream::Data).unwrap();
        let mut buf = vec![0u8; usize::try_from(data.len()).unwrap()];
        data.read_at(0, &mut buf).unwrap();
        assert_eq!(buf, b"LibarchiveAddingTest.html");
    }

    #[test]
    fn rar5_stored_and_compressed() {
        let fs = open_rar(RAR5_STORED).unwrap();
        assert_eq!(paths(&fs), ["helloworld.txt"]);
        assert_eq!(
            read_path(&fs, "helloworld.txt").unwrap(),
            b"hello libarchive test suite!\n"
        );
        let fs = open_rar(RAR5_COMPRESSED).unwrap();
        assert_eq!(paths(&fs), ["test.bin"]);
        assert_eq!(read_path(&fs, "test.bin").unwrap(), pattern(0, 1200));
    }

    #[test]
    fn rar5_solid_archive_reads_later_entries_first() {
        let fs = open_rar(RAR5_SOLID).unwrap();
        assert_eq!(
            paths(&fs),
            ["test1.bin", "test2.bin", "test3.bin", "test4.bin"]
        );
        // Out of order: each open walks a fresh handle and decodes what precedes the target.
        assert_eq!(read_path(&fs, "test4.bin").unwrap(), pattern(4, 4096));
        assert_eq!(read_path(&fs, "test2.bin").unwrap(), pattern(2, 4096));
        assert_eq!(read_path(&fs, "test1.bin").unwrap(), pattern(1, 4096));
    }

    #[test]
    fn rar_encrypted_entries_and_headers_are_unsupported() {
        // a.txt and c.txt are plain, b.txt and d.txt are encrypted.
        let fs = open_rar(RAR5_ENCRYPTED).unwrap();
        assert_eq!(paths(&fs), ["a.txt", "b.txt", "c.txt", "d.txt"]);
        assert_eq!(read_path(&fs, "a.txt").unwrap(), b"This is from a.txt");
        assert_eq!(read_path(&fs, "c.txt").unwrap(), b"This is from c.txt");
        assert!(matches!(
            read_path(&fs, "b.txt"),
            Err(Error::Unsupported(_))
        ));
        // Encrypted headers: nothing can be listed.
        let result = open_rar(RAR5_ENCRYPTED_NAMES);
        assert!(
            matches!(&result, Err(Error::Unsupported(_))),
            "{:?}",
            result.err()
        );
    }

    #[test]
    fn rar_damaged_input_returns_errors_not_panics() {
        for (name, good) in [
            ("rar4", RAR4_COMPRESSED),
            ("rar5", RAR5_COMPRESSED),
            ("rar5 solid", RAR5_SOLID),
        ] {
            // Every prefix: an error, or a smaller archive; never a panic.
            let step = (good.len() / 97).max(1);
            for len in (0..good.len()).step_by(step) {
                if let Ok(fs) = open_rar(&good[..len]) {
                    for p in paths(&fs) {
                        if !p.ends_with('/') {
                            let _ = read_path(&fs, &p);
                        }
                    }
                }
            }
            // One damaged byte at a time, spread over the file.
            for at in (0..good.len()).step_by(step) {
                let mut bad = good.to_vec();
                bad[at] ^= 0xA5;
                if let Ok(fs) = open_rar(&bad) {
                    for p in paths(&fs) {
                        if !p.ends_with('/') {
                            let _ = read_path(&fs, &p);
                        }
                    }
                }
            }
            assert!(open_rar(&good[..5]).is_err(), "{name}: five bytes");
            assert!(
                open_rar(&good[..good.len() / 2]).is_err() || name == "rar4",
                "{name}"
            );
        }
        // A cut file: the data of its entry is not all there.
        let cut = &RAR5_STORED[..RAR5_STORED.len() - 12];
        let broken = open_rar(cut).and_then(|fs| read_path(&fs, "helloworld.txt").map(|_| ()));
        assert!(broken.is_err());
    }

    #[test]
    fn rar_declared_size_is_capped_at_listing() {
        let limits = Limits {
            min_total_declared: 10,
            bomb_ratio: 0,
            ..Limits::default()
        };
        let result = ArchiveFs::open(
            Arc::new(MemSource::new(RAR5_SOLID.to_vec())),
            "t.rar",
            options(limits),
        );
        assert!(
            matches!(&result, Err(e) if is_limit(e)),
            "{:?}",
            result.err()
        );
    }
}

fn misc_fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/src/archive/fixtures/misc/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// `a.txt` is "hello archive\n" in every fixture of the E7 set.
#[test]
fn cpio_ar_and_cab_open_as_folders() {
    for (name, format, root_files) in [
        ("newc.cpio", ArchiveFormat::Cpio, "a.txt"),
        ("gnu.a", ArchiveFormat::Ar, "a.txt"),
        ("mszip.cab", ArchiveFormat::Cab, "a.txt"),
        ("l1-o6.lzh", ArchiveFormat::Lha, "a.txt"),
    ] {
        let bytes = misc_fixture(name);
        assert_eq!(
            detect(&bytes[..bytes.len().min(65536)], name),
            Some(format),
            "{name}"
        );
        let fs = open_bytes(bytes, name).unwrap();
        assert_eq!(fs.format(), format);
        assert_eq!(
            read_path(&fs, root_files).unwrap(),
            b"hello archive\n",
            "{name}"
        );
        // big.txt is over 64 KiB: past one MSZIP block, so it needs the history.
        let big = read_path(&fs, "big.txt").unwrap();
        assert!(big.len() > 60_000, "{name}");
        assert_eq!(read_path(&fs, "empty.bin").unwrap(), b"", "{name}");
    }
    // The newc fixture has a folder, a link and a hard link.
    let fs = open_bytes(misc_fixture("newc.cpio"), "x.cpio").unwrap();
    assert!(paths(&fs).contains(&"sub/".to_owned()));
    assert_eq!(
        read_path(&fs, "sub/b.txt").unwrap(),
        b"second file in a folder\n"
    );
    assert_eq!(read_path(&fs, "hard.txt").unwrap(), b"hello archive\n");
}

#[test]
fn cut_cpio_ar_and_cab_return_errors_not_panics() {
    for name in ["newc.cpio", "gnu.a", "mszip.cab"] {
        let bytes = misc_fixture(name);
        let mut at = 0;
        while at < bytes.len() {
            if let Ok(fs) = open_bytes(bytes[..at].to_vec(), name) {
                for p in paths(&fs) {
                    let _ = read_path(&fs, &p);
                }
            }
            at += if at < 400 { 1 } else { 2999 };
        }
    }
}

/// With `memory_entry` 1 every folder and member goes through the extraction cache.
#[test]
fn cab_and_lha_through_the_extraction_cache() {
    let limits = Limits {
        memory_entry: 1,
        ..Limits::default()
    };
    for (name, big) in [("mszip.cab", 63_098usize), ("l1-o6.lzh", 63_098)] {
        let bytes = misc_fixture(name);
        let source: Arc<dyn crate::io::block::BlockSource> = Arc::new(MemSource::new(bytes));
        let fs = ArchiveFs::open(source, name, options(limits)).unwrap();
        assert_eq!(
            read_path(&fs, "a.txt").unwrap(),
            b"hello archive\n",
            "{name}"
        );
        assert_eq!(read_path(&fs, "big.txt").unwrap().len(), big, "{name}");
        assert_eq!(read_path(&fs, "rand.bin").unwrap().len(), 33_000, "{name}");
    }
}

/// StuffIt (classic LZAH and StuffIt 5 Arsenic) and a Quantum cabinet, as `unar` and `cabextract`
/// extract them: resource forks are `name.rsrc`.
#[test]
fn stuffit_and_quantum_open_as_folders() {
    let fs = open_bytes(misc_fixture("sit-lzah.sit"), "x.sit").unwrap();
    assert_eq!(fs.format(), ArchiveFormat::Sit);
    assert_eq!(
        read_path(&fs, "Dlx 2.0 File Fixer Read Me").unwrap().len(),
        1405
    );
    let fs = open_bytes(misc_fixture("sit-galax.sit"), "x.sit").unwrap();
    assert_eq!(read_path(&fs, "Galax.rsrc").unwrap().len(), 59_067);
    let fs = open_bytes(misc_fixture("qtm-mixed.cab"), "x.cab").unwrap();
    assert_eq!(
        read_path(&fs, "qtm.txt").unwrap(),
        b"If you can read this, the Quantum decompressor is working!\n"
    );
}

#[test]
fn detect_does_not_take_other_files_for_the_new_formats() {
    let mut random = vec![0u8; 4096];
    let mut s = 12345u32;
    for b in &mut random {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *b = (s >> 24) as u8;
    }
    let heads: [&[u8]; 6] = [
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
        b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj",
        b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0",
        b"just some plain text, nothing to see here\n",
        &[0xc7, 0x71, 0, 0, 0, 0, 0, 0],
        &random,
    ];
    for h in heads {
        assert_eq!(detect(h, "file.bin"), None);
    }
}

/// Rule 5: reading every file of a solid CAB folder of about 3.6 MB decodes the folder once.
/// `DISK_ATLAS_CAB_MANY=<path to a cab of many small files>`; run with `--ignored --nocapture`.
#[test]
#[ignore = "needs DISK_ATLAS_CAB_MANY"]
fn cab_many_small_files_decode_once() {
    let Ok(path) = std::env::var("DISK_ATLAS_CAB_MANY") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let source: Arc<dyn crate::io::block::BlockSource> = Arc::new(MemSource::new(bytes));
    let fs = ArchiveFs::open(source, "many.cab", options(Limits::default())).unwrap();
    let names = paths(&fs);
    let started = std::time::Instant::now();
    let mut total = 0usize;
    for n in &names {
        total += read_path(&fs, n).unwrap().len();
    }
    assert!(
        total > 0 && started.elapsed().as_secs() < 60,
        "{} files",
        names.len()
    );
}

/// Makes every writer format (and split sets) into `DISK_ATLAS_R1_OUT` for the outside
/// checkers (`7z t`, `tar -t`, `xz -t`; `tools/y5/r1-check.sh`).
/// `DISK_ATLAS_R1_OUT=X:\disk-atlas-testing\y5-r\out cargo test -p disk-atlas-lib --lib write_for_outside_check -- --ignored`
#[test]
#[ignore = "writes into DISK_ATLAS_R1_OUT for the outside checkers"]
fn write_for_outside_check() {
    let out = PathBuf::from(std::env::var_os("DISK_ATLAS_R1_OUT").expect("DISK_ATLAS_R1_OUT"));
    let (base, _) = write_tree();
    std::fs::create_dir_all(&out).unwrap();
    for format in [
        WriteFormat::Zip,
        WriteFormat::SevenZ,
        WriteFormat::Tar,
        WriteFormat::TarGz,
        WriteFormat::TarXz,
        WriteFormat::TarZst,
    ] {
        for (tag, password, split) in [
            ("plain", None, None),
            ("pw", Some("hunter2"), None),
            ("split", None, Some(700 * 1024)),
            ("pwsplit", Some("hunter2"), Some(700 * 1024)),
        ] {
            let tar = matches!(
                format,
                WriteFormat::Tar | WriteFormat::TarGz | WriteFormat::TarXz | WriteFormat::TarZst
            );
            if tar && password.is_some() {
                continue;
            }
            let opts = CreateOptions {
                password: password.map(Into::into),
                split,
                ..CreateOptions::default()
            };
            let name = format!("{tag}.{}", format.extension());
            create(format, &[base.join("root")], &out.join(name), &opts).unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}

fn wim_fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/src/archive/fixtures/wim/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// WIMs made by wimlib (one image, so the tree is at the top): XPRESS and LZX chunks, a folder,
/// an empty folder, a link, an incompressible file and a text file over one chunk.
#[test]
fn wim_opens_as_a_folder_and_reads_its_files() {
    for name in ["XPRESS.wim", "LZX.wim"] {
        let bytes = wim_fixture(name);
        assert_eq!(
            detect(&bytes[..bytes.len().min(65536)], name),
            Some(ArchiveFormat::Wim)
        );
        let fs = open_bytes(bytes, name).unwrap();
        assert_eq!(fs.format(), ArchiveFormat::Wim);
        assert_eq!(read_path(&fs, "hello.txt").unwrap(), b"hello\n", "{name}");
        let text = read_path(&fs, "sub/text.txt").unwrap();
        assert_eq!(text.len(), 20_000, "{name}");
        let line = b"the quick brown fox jumps over the lazy dog\n";
        assert!(
            text.chunks(line.len()).all(|c| line.starts_with(c)),
            "{name}"
        );
        assert_eq!(
            read_path(&fs, "sub/rand.bin").unwrap().len(),
            3000,
            "{name}"
        );
        assert!(paths(&fs).contains(&"empty/".to_owned()), "{name}");
    }
}

/// A WIM cut anywhere, or with a byte flipped in its first 4 KiB, is an error or a short
/// read and never a panic.
#[test]
fn damaged_wims_return_errors_not_panics() {
    for name in ["XPRESS.wim", "LZX.wim"] {
        let bytes = wim_fixture(name);
        let mut at = 0;
        while at < bytes.len() {
            if let Ok(fs) = open_bytes(bytes[..at].to_vec(), name) {
                for p in paths(&fs).iter().filter(|p| !p.ends_with('/')) {
                    let _ = read_path(&fs, p);
                }
            }
            at += if at < 300 { 1 } else { 401 };
        }
        for i in (0..bytes.len().min(4096)).step_by(3) {
            let mut b = bytes.clone();
            b[i] ^= 0x5a;
            if let Ok(fs) = open_bytes(b, name) {
                for p in paths(&fs).iter().filter(|p| !p.ends_with('/')) {
                    let _ = read_path(&fs, p);
                }
            }
        }
    }
}
