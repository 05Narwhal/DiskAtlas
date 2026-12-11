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

//! SquashFS tests that need the app engine (the probe), so they cannot live in

//! Rebuilding SquashFS and cramfs images with a change list: the edits, the limits
//! refused when a change is recorded, and Apply's cuts (a failure or a crash at any
//! point leaves the original whole and no `.rebuild` behind).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlas_fs_core::io::file::FileSource;

use crate::fs::rebuild::{
    Change, ChangeList, RebuildFormat, Source, apply_atomically, rebuild_cramfs, rebuild_path,
    rebuild_squashfs, remove_stale,
};
use crate::fs::{FileSystem, Stream};

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("atlas-rebuild-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_file(fs: &dyn FileSystem, path: &str) -> Vec<u8> {
    let mut node = fs.root();
    for part in path.split('/') {
        node = fs
            .lookup(node, part)
            .unwrap()
            .unwrap_or_else(|| panic!("no {path}"));
    }
    let src = fs.open(node, Stream::Data).unwrap();
    let mut buf = vec![0u8; usize::try_from(src.len()).unwrap()];
    src.read_at(0, &mut buf).unwrap();
    buf
}

fn exists(fs: &dyn FileSystem, path: &str) -> bool {
    let mut node = fs.root();
    for part in path.split('/') {
        match fs.lookup(node, part).unwrap() {
            Some(n) => node = n,
            None => return false,
        }
    }
    true
}

/// Fails every write after `left` bytes, as a full disk or a killed process would.
struct FailAfter<'a> {
    inner: &'a mut File,
    left: u64,
}

impl Write for FailAfter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            return Err(std::io::Error::other("cut"));
        }
        let n = buf.len().min(usize::try_from(self.left).unwrap());
        let n = self.inner.write(&buf[..n])?;
        self.left -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
impl Seek for FailAfter<'_> {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(p)
    }
}
impl Read for FailAfter<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

fn changes() -> ChangeList {
    let mut list = ChangeList::new();
    let fmt = RebuildFormat::Squashfs;
    list.record(
        fmt,
        Change::NewFolder {
            parent: String::new(),
            name: "made".into(),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::AddFile {
            parent: "made".into(),
            name: "new.txt".into(),
            mode: 0o644,
            source: Source::Bytes(b"new file".to_vec().into()),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::Overwrite {
            path: "a".into(),
            source: Source::Bytes(vec![7u8; 6000].into()),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::Rename {
            path: "l".into(),
            new_name: "link".into(),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::Move {
            path: "z".into(),
            to_parent: "made".into(),
        },
    )
    .unwrap();
    list.record(fmt, Change::Remove { path: "d".into() })
        .unwrap();
    list
}

#[test]
fn a_squashfs_image_is_rebuilt_with_the_changes() {
    let dir = scratch("sq");
    let image = dir.join("a.sqfs");
    std::fs::write(
        &image,
        atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Zstd),
    )
    .unwrap();
    let before = std::fs::read(&image).unwrap();
    rebuild_squashfs(&image, &changes()).unwrap();
    assert!(!rebuild_path(&image).exists());
    assert_ne!(std::fs::read(&image).unwrap(), before);
    let fs = atlas_squashfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    assert_eq!(fs.compressor(), atlas_squashfs::Compressor::Zstd);
    assert_eq!(read_file(&fs, "made/new.txt"), b"new file");
    assert_eq!(read_file(&fs, "a"), vec![7u8; 6000]);
    assert!(exists(&fs, "link") && !exists(&fs, "l"));
    assert!(exists(&fs, "made/z") && !exists(&fs, "z"));
    assert!(!exists(&fs, "d"));
    // What was not touched is unchanged.
    assert_eq!(read_file(&fs, "h1").len(), 100);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_cramfs_image_is_rebuilt_with_the_changes() {
    let dir = scratch("cram");
    let image = dir.join("a.cramfs");
    let options = atlas_cramfs::build::Options::default();
    std::fs::write(&image, atlas_cramfs::testkit::image(&options)).unwrap();
    let probe = atlas_cramfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    // Take the names the sample has: its first file and its first folder.
    let mut files = Vec::new();
    let mut folders = Vec::new();
    {
        let mut s = probe.read_dir(probe.root()).unwrap();
        let mut b = atlas_fs_core::fs::DirBatch::new();
        loop {
            b.clear();
            let p = s.next_batch(&mut b, 64).unwrap();
            for e in b.iter() {
                match e.kind {
                    atlas_fs_core::fs::NodeKind::File => files.push(e.name.to_owned()),
                    atlas_fs_core::fs::NodeKind::Directory => folders.push(e.name.to_owned()),
                    _ => {}
                }
            }
            if p == atlas_fs_core::fs::DirProgress::Done {
                break;
            }
        }
    }
    drop(probe);
    let (file, folder) = (files[0].clone(), folders[0].clone());
    let before_len = std::fs::read(&image).unwrap().len();
    let fmt = RebuildFormat::Cramfs;
    let mut list = ChangeList::new();
    list.record(
        fmt,
        Change::NewFolder {
            parent: String::new(),
            name: "made".into(),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::AddFile {
            parent: "made".into(),
            name: "new.txt".into(),
            mode: 0o644,
            source: Source::Bytes(b"new file".to_vec().into()),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::Overwrite {
            path: file.clone(),
            source: Source::Bytes(vec![9u8; 5000].into()),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::Remove {
            path: folder.clone(),
        },
    )
    .unwrap();
    rebuild_cramfs(&image, &list).unwrap();
    assert!(!rebuild_path(&image).exists());
    let fs = atlas_cramfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    assert!(fs.verify_crc().unwrap());
    assert_eq!(read_file(&fs, "made/new.txt"), b"new file");
    assert_eq!(read_file(&fs, &file), vec![9u8; 5000]);
    assert!(!exists(&fs, &folder));
    assert!(before_len > 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn limits_are_refused_when_a_change_is_recorded() {
    let mut list = ChangeList::new();
    let long = "n".repeat(253);
    let add = |name: &str| Change::NewFolder {
        parent: String::new(),
        name: name.into(),
    };
    assert!(list.record(RebuildFormat::Cramfs, add(&long)).is_err());
    assert!(list.record(RebuildFormat::Squashfs, add(&long)).is_ok());
    assert!(list.record(RebuildFormat::Squashfs, add("a/b")).is_err());
    assert!(list.record(RebuildFormat::Squashfs, add("..")).is_err());
    let big = Change::AddFile {
        parent: String::new(),
        name: "big".into(),
        mode: 0o644,
        source: Source::Bytes(vec![0u8; 16 * 1024 * 1024].into()),
    };
    assert!(list.record(RebuildFormat::Cramfs, big.clone()).is_err());
    assert!(list.record(RebuildFormat::Squashfs, big).is_ok());
    assert_eq!(list.len(), 2);
    list.clear();
    assert!(list.is_empty());
}

#[test]
fn a_failure_anywhere_in_apply_leaves_the_original_whole() {
    let dir = scratch("cut");
    let image = dir.join("a.sqfs");
    let bytes = atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip);
    std::fs::write(&image, &bytes).unwrap();
    // How long the rebuilt image is, to place the cuts across all of it.
    rebuild_squashfs(&image, &ChangeList::new()).unwrap();
    let total = std::fs::metadata(&image).unwrap().len();
    std::fs::write(&image, &bytes).unwrap();
    let fs = atlas_squashfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    let tree = fs.tree().unwrap();
    let options = atlas_squashfs::build::Options {
        compressor: fs.compressor(),
        block_size: fs.block_size(),
        compressor_options: fs.compressor_options().to_vec(),
        ..atlas_squashfs::build::Options::default()
    };
    drop(fs);
    let mut cuts = 0;
    let mut at = 0;
    while at < total + 64 {
        let r = apply_atomically(&image, |f| {
            let mut w = FailAfter { inner: f, left: at };
            atlas_squashfs::build::encode(&tree, &options, &mut w)
        });
        if at < total {
            assert!(r.is_err(), "cut at {at} of {total} did not fail");
            cuts += 1;
        }
        // Whatever happened, the image on disk is the original or a whole new one, never half.
        if r.is_err() {
            assert_eq!(std::fs::read(&image).unwrap(), bytes, "cut at {at}");
        } else {
            atlas_squashfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
            std::fs::write(&image, &bytes).unwrap();
        }
        assert!(!rebuild_path(&image).exists(), "cut at {at}");
        at += 37;
    }
    assert!(cuts > 50, "{cuts} cuts");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_crash_leaves_only_a_rebuild_that_the_next_open_removes() {
    let dir = scratch("crash");
    let image = dir.join("a.sqfs");
    let bytes = atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip);
    std::fs::write(&image, &bytes).unwrap();
    // The process died with half a new image in `.rebuild`.
    std::fs::write(rebuild_path(&image), &bytes[..bytes.len() / 2]).unwrap();
    assert_eq!(std::fs::read(&image).unwrap(), bytes);
    assert!(remove_stale(&image).unwrap());
    assert!(!remove_stale(&image).unwrap());
    assert!(!rebuild_path(&image).exists());
    // Apply also clears one it finds.
    std::fs::write(rebuild_path(&image), b"half").unwrap();
    rebuild_squashfs(&image, &ChangeList::new()).unwrap();
    assert!(!rebuild_path(&image).exists());
    atlas_squashfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_source_that_went_missing_fails_before_anything_changes() {
    let dir = scratch("gone");
    let image = dir.join("a.sqfs");
    let bytes = atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip);
    std::fs::write(&image, &bytes).unwrap();
    let mut list = ChangeList::new();
    list.record(
        RebuildFormat::Squashfs,
        Change::AddFile {
            parent: String::new(),
            name: "x".into(),
            mode: 0o644,
            source: Source::Bytes(b"x".to_vec().into()),
        },
    )
    .unwrap();
    // The same list, but the file is gone by Apply.
    let host = dir.join("src.bin");
    std::fs::write(&host, b"abc").unwrap();
    list.record(
        RebuildFormat::Squashfs,
        Change::AddFile {
            parent: String::new(),
            name: "y".into(),
            mode: 0o644,
            source: Source::Host(host.clone()),
        },
    )
    .unwrap();
    std::fs::remove_file(&host).unwrap();
    assert!(rebuild_squashfs(&image, &list).is_err());
    assert_eq!(std::fs::read(&image).unwrap(), bytes);
    assert!(!rebuild_path(&image).exists());
    // A change against something that is not there is refused the same way.
    let mut bad = ChangeList::new();
    bad.record(
        RebuildFormat::Squashfs,
        Change::Remove {
            path: "nope".into(),
        },
    )
    .unwrap();
    assert!(rebuild_squashfs(&image, &bad).is_err());
    assert_eq!(std::fs::read(&image).unwrap(), bytes);
    let _: &Path = &image;
    std::fs::remove_dir_all(&dir).unwrap();
}
