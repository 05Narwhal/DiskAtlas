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

use atlas_fs_core::io::block::BlockSource;
use atlas_fs_core::io::file::FileSource;

use crate::fs::rebuild::{
    Change, ChangeList, RebuildFormat, Source, apply_atomically, rebuild_cramfs, rebuild_path,
    rebuild_squashfs, remove_stale,
};
use crate::fs::{FileSystem, Stream};

pub(super) fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("atlas-rebuild-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub(super) fn read_file(fs: &dyn FileSystem, path: &str) -> Vec<u8> {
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

/// The app keeps its read mount of the image (opened by `image::open`, as for any image) while
/// Apply replaces the file: the replace must succeed with that handle open, and the old mount
/// keeps reading the old bytes until it is let go (measured for Windows, B5 session 6).
#[test]
fn apply_replaces_the_image_while_the_read_mount_is_open() {
    let dir = scratch("open");
    let image = dir.join("a.sqfs");
    std::fs::write(
        &image,
        atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
    )
    .unwrap();
    let opened = crate::image::open(&image).unwrap();
    let old = atlas_squashfs::mount(opened.source.clone()).unwrap();
    let before = read_file(&old, "a");
    rebuild_squashfs(&image, &changes()).unwrap();
    assert!(!rebuild_path(&image).exists());
    // The old mount still reads what it read; the file on disk is the new image.
    assert_eq!(read_file(&old, "a"), before);
    let new = atlas_squashfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    assert_eq!(read_file(&new, "a"), vec![7u8; 6000]);
    drop((old, opened, new));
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

/// Cuts every `stride` bytes of a rebuild (changes applied, as Apply does) and checks that the
/// original is whole afterwards and no `.rebuild` remains.
fn cut_everywhere<F>(name: &str, image_bytes: &[u8], stride: u64, build: F)
where
    F: Fn(&Path, &mut FailAfter<'_>) -> atlas_fs_core::error::Result<()>,
{
    let dir = scratch(name);
    let image = dir.join("image");
    std::fs::write(&image, image_bytes).unwrap();
    // How long the rebuilt image is, to place the cuts across all of it.
    apply_atomically(&image, |f| {
        build(
            &image,
            &mut FailAfter {
                inner: f,
                left: u64::MAX,
            },
        )
    })
    .unwrap();
    let total = std::fs::metadata(&image).unwrap().len();
    std::fs::write(&image, image_bytes).unwrap();
    let mut cuts = 0;
    let mut at = 0;
    while at < total {
        let r = apply_atomically(&image, |f| {
            build(&image, &mut FailAfter { inner: f, left: at })
        });
        assert!(r.is_err(), "cut at {at} of {total} did not fail");
        cuts += 1;
        assert_eq!(
            std::fs::read(&image).unwrap(),
            image_bytes,
            "{name}: cut at {at}"
        );
        assert!(!rebuild_path(&image).exists(), "{name}: cut at {at}");
        at += stride;
    }
    assert!(cuts > 30, "{name}: {cuts} cuts");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_failure_anywhere_in_apply_leaves_the_original_whole() {
    use crate::fs::rebuild::{build_cramfs, build_squashfs};
    let bytes = atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip);
    cut_everywhere("cut-sq", &bytes, 37, |path, out| {
        build_squashfs(path, &changes(), out)
    });
    let bytes = atlas_cramfs::testkit::image(&atlas_cramfs::build::Options::default());
    let list = {
        let mut l = ChangeList::new();
        l.record(
            RebuildFormat::Cramfs,
            Change::NewFolder {
                parent: String::new(),
                name: "made".into(),
            },
        )
        .unwrap();
        l.record(
            RebuildFormat::Cramfs,
            Change::AddFile {
                parent: "made".into(),
                name: "n".into(),
                mode: 0o644,
                source: Source::Bytes(vec![5u8; 9000].into()),
            },
        )
        .unwrap();
        l
    };
    cut_everywhere("cut-cram", &bytes, 61, |path, out| {
        build_cramfs(path, &list, out)
    });
}

#[test]
fn overwriting_one_name_of_a_hard_link_keeps_the_other_and_a_copy_within_the_image_works() {
    let dir = scratch("hard");
    let image = dir.join("a.sqfs");
    std::fs::write(
        &image,
        atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
    )
    .unwrap();
    let fmt = RebuildFormat::Squashfs;
    let mut list = ChangeList::new();
    list.record(
        fmt,
        Change::Overwrite {
            path: "h2".into(),
            source: Source::Bytes(b"new h2".to_vec().into()),
        },
    )
    .unwrap();
    list.record(
        fmt,
        Change::AddFile {
            parent: String::new(),
            name: "copy-of-a".into(),
            mode: 0o600,
            source: Source::Image("a".into()),
        },
    )
    .unwrap();
    rebuild_squashfs(&image, &list).unwrap();
    let fs = atlas_squashfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    assert_eq!(read_file(&fs, "h2"), b"new h2");
    assert_eq!(read_file(&fs, "h1"), atlas_squashfs::testkit::pattern(100));
    assert_eq!(
        read_file(&fs, "copy-of-a"),
        atlas_squashfs::testkit::pattern(9000)
    );
    assert_eq!(read_file(&fs, "a"), atlas_squashfs::testkit::pattern(9000));
    let (h1, h2) = (
        fs.lookup(fs.root(), "h1").unwrap().unwrap(),
        fs.lookup(fs.root(), "h2").unwrap().unwrap(),
    );
    assert_ne!(h1, h2);
    // A copy of a file that is not in the image is refused, and the image stays as it was.
    let before = std::fs::read(&image).unwrap();
    let mut bad = ChangeList::new();
    bad.record(
        fmt,
        Change::AddFile {
            parent: String::new(),
            name: "x".into(),
            mode: 0o600,
            source: Source::Image("nope".into()),
        },
    )
    .unwrap();
    assert!(rebuild_squashfs(&image, &bad).is_err());
    assert_eq!(std::fs::read(&image).unwrap(), before);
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

// ---- Rebuilding the B0 images with one change of every kind, for the outside checkers ----

pub(super) fn list_dir(
    fs: &dyn FileSystem,
    dir: crate::fs::NodeId,
) -> Vec<(String, crate::fs::NodeId, crate::fs::NodeKind)> {
    let mut stream = fs.read_dir(dir).unwrap();
    let mut batch = crate::fs::DirBatch::new();
    let mut out = Vec::new();
    loop {
        batch.clear();
        let progress = stream.next_batch(&mut batch, 64).unwrap();
        out.extend(batch.iter().map(|e| (e.name.to_owned(), e.node, e.kind)));
        if progress == crate::fs::DirProgress::Done {
            break;
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The lines `b5/manifest.py` and `manifest-x.py` print for a tree on disk.
pub(super) fn manifest(
    fs: &dyn FileSystem,
    dir: crate::fs::NodeId,
    rel: &str,
    out: &mut String,
    xs: &mut String,
) {
    use crate::fs::NodeKind;
    use std::fmt::Write as _;
    for (name, node, kind) in list_dir(fs, dir) {
        let path = format!("{rel}/{name}");
        let meta = fs.metadata(node).unwrap();
        let mode = meta.owner.map_or(0, |o| o.mode) & 0o7777;
        let mut attrs = fs.xattrs(node).unwrap_or_default();
        attrs.sort_by(|a, b| a.name.cmp(&b.name));
        for a in attrs {
            let v = fs.read_xattr(node, &a.name, 1 << 24).unwrap().unwrap();
            writeln!(
                xs,
                "x {path} {} {} {:08x}",
                a.name,
                v.len(),
                atlas_cramfs::crc32(0, &v)
            )
            .unwrap();
        }
        match kind {
            NodeKind::Directory => {
                writeln!(out, "d {path} {mode:o}").unwrap();
                manifest(fs, node, &path, out, xs);
            }
            NodeKind::Symlink => writeln!(out, "l {path} {}", meta.link_target.unwrap()).unwrap(),
            NodeKind::File => {
                let src = fs.open(node, Stream::Data).unwrap();
                let mut data = vec![0u8; usize::try_from(src.len()).unwrap()];
                src.read_at(0, &mut data).unwrap();
                writeln!(
                    out,
                    "f {path} {mode:o} {} {:08x}",
                    data.len(),
                    atlas_cramfs::crc32(0, &data)
                )
                .unwrap();
            }
            NodeKind::Other => writeln!(out, "o {path}").unwrap(),
        }
    }
}

/// One change of every kind against whatever the image holds: a longer and a shorter overwrite,
/// a copy within the image, a file from the host that spans blocks and has a tail, a new
/// folder with a file in it, a move, a rename and a removal.
fn changes_for(fs: &dyn FileSystem, format: RebuildFormat, host: &Path) -> ChangeList {
    use crate::fs::NodeKind;
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for (name, node, kind) in list_dir(fs, fs.root()) {
        match kind {
            NodeKind::Directory => folders.push(name),
            NodeKind::File => files.push(name),
            _ => {}
        }
        if kind == NodeKind::Directory {
            for (n2, _, k2) in list_dir(fs, node) {
                if k2 == NodeKind::File {
                    files.push(format!("{}/{n2}", folders.last().unwrap()));
                }
            }
        }
    }
    // Files that do not sit in a folder the changes below touch.
    let free: Vec<&String> = files
        .iter()
        .filter(|f| {
            !folders
                .iter()
                .take(3)
                .any(|d| f.starts_with(&format!("{d}/")))
        })
        .collect();
    let mut list = ChangeList::new();
    let mut add = |c: Change| list.record(format, c).unwrap();
    if let Some(f) = free.first() {
        add(Change::AddFile {
            parent: String::new(),
            name: "copy.bin".into(),
            mode: 0o640,
            source: Source::Image((*f).clone()),
        });
        add(Change::Overwrite {
            path: (*f).clone(),
            source: Source::Bytes(vec![0x5a; 70_000].into()),
        });
    }
    if let Some(f) = free.get(1) {
        add(Change::Overwrite {
            path: (*f).clone(),
            source: Source::Bytes(b"short".to_vec().into()),
        });
    }
    add(Change::AddFile {
        parent: String::new(),
        name: "added.bin".into(),
        mode: 0o644,
        source: Source::Host(host.to_path_buf()),
    });
    add(Change::NewFolder {
        parent: String::new(),
        name: "newdir".into(),
    });
    add(Change::AddFile {
        parent: "newdir".into(),
        name: "small.txt".into(),
        mode: 0o644,
        source: Source::Bytes(b"inside".to_vec().into()),
    });
    if folders.len() >= 3 {
        add(Change::Move {
            path: folders[2].clone(),
            to_parent: folders[1].clone(),
        });
    }
    if folders.len() >= 2 {
        add(Change::Rename {
            path: folders[1].clone(),
            new_name: "renamed-dir".into(),
        });
    }
    if !folders.is_empty() {
        add(Change::Remove {
            path: folders[0].clone(),
        });
    }
    list
}

/// Rebuilds every B0 SquashFS and cramfs image with `changes_for` and writes the result and our
/// manifest of it under `b5/rebuild-chg`, for `b5/changes-check.sh`.
#[test]
#[ignore = "needs the B0 images; writes under b5/rebuild-chg"]
fn b0_images_rebuilt_with_changes() {
    let root = PathBuf::from(
        std::env::var_os("DISK_ATLAS_Y4B_DIR")
            .unwrap_or_else(|| "X:/disk-atlas-testing/y4-b".into()),
    );
    let out_dir = root.join("b5/rebuild-chg");
    std::fs::create_dir_all(&out_dir).unwrap();
    let host = out_dir.join("host-300000.bin");
    std::fs::write(&host, atlas_squashfs::testkit::pattern(300_000)).unwrap();
    let mut n = 0;
    for (sub, ext, format) in [
        ("images/squashfs", "sqfs", RebuildFormat::Squashfs),
        ("images/cramfs", "cramfs", RebuildFormat::Cramfs),
    ] {
        for e in std::fs::read_dir(root.join(sub)).unwrap() {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) != Some(ext) {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let target = out_dir.join(format!("{name}.{ext}"));
            std::fs::copy(&path, &target).unwrap();
            let src: Arc<dyn BlockSource> = Arc::new(FileSource::open(&path).unwrap());
            let list = match format {
                RebuildFormat::Squashfs => {
                    changes_for(&atlas_squashfs::mount(src).unwrap(), format, &host)
                }
                RebuildFormat::Cramfs => {
                    changes_for(&atlas_cramfs::mount(src).unwrap(), format, &host)
                }
                RebuildFormat::Udf => panic!("a disc has no image file"),
            };
            match format {
                RebuildFormat::Squashfs => rebuild_squashfs(&target, &list).unwrap(),
                RebuildFormat::Cramfs => rebuild_cramfs(&target, &list).unwrap(),
                RebuildFormat::Udf => panic!("a disc has no image file"),
            }
            let (mut m, mut x) = (String::new(), String::new());
            let src: Arc<dyn BlockSource> = Arc::new(FileSource::open(&target).unwrap());
            match format {
                RebuildFormat::Squashfs => {
                    let fs = atlas_squashfs::mount(src).unwrap();
                    manifest(&fs, fs.root(), "", &mut m, &mut x);
                }
                RebuildFormat::Cramfs => {
                    let fs = atlas_cramfs::mount(src).unwrap();
                    assert!(fs.verify_crc().unwrap(), "{name}");
                    manifest(&fs, fs.root(), "", &mut m, &mut x);
                }
                RebuildFormat::Udf => panic!("a disc has no image file"),
            }
            assert!(m.contains("/added.bin 644 300000 "), "{name}\n{m}");
            assert!(m.contains("/newdir/small.txt 644 6 "), "{name}");
            std::fs::write(out_dir.join(format!("{name}.{ext}.txt")), m).unwrap();
            std::fs::write(out_dir.join(format!("{name}.{ext}.x.txt")), x).unwrap();
            n += 1;
        }
    }
    assert!(n >= 25, "only {n} images");
}

/// Times one Apply on a large image (`DISK_ATLAS_BIG_IMAGE`, a `.sqfs` or `.cramfs` file; the
/// copy it works on is `<image>.work`): a new folder and a new 1 MiB file in it, so every
/// unchanged block takes the raw-copy path. Prints the time and sizes; the peak memory is read
/// from outside (`b5/measure-rss.ps1`).
#[test]
#[ignore = "needs a large image; see b5/measure-rss.ps1"]
#[allow(
    clippy::print_stdout,
    reason = "a measurement tool run by hand with --nocapture"
)]
fn rebuild_time_of_a_large_image() {
    let image =
        PathBuf::from(std::env::var_os("DISK_ATLAS_BIG_IMAGE").expect("DISK_ATLAS_BIG_IMAGE"));
    let format = if image.extension().and_then(|e| e.to_str()) == Some("cramfs") {
        RebuildFormat::Cramfs
    } else {
        RebuildFormat::Squashfs
    };
    let work = image.with_extension(format!(
        "{}.work",
        image.extension().and_then(|e| e.to_str()).unwrap_or("img")
    ));
    std::fs::copy(&image, &work).unwrap();
    let host = work.with_extension("host");
    std::fs::write(&host, vec![7u8; 1 << 20]).unwrap();
    let mut list = ChangeList::new();
    for change in [
        Change::NewFolder {
            parent: String::new(),
            name: "added".into(),
        },
        Change::AddFile {
            parent: "added".into(),
            name: "one-mib.bin".into(),
            mode: 0o644,
            source: Source::Host(host.clone()),
        },
    ] {
        list.record(format, change).unwrap();
    }
    let before = std::fs::metadata(&work).unwrap().len();
    let started = std::time::Instant::now();
    format.rebuild(&work, &list).unwrap();
    let ms = started.elapsed().as_millis();
    let after = std::fs::metadata(&work).unwrap().len();
    println!("REBUILD {format:?} bytes {before} -> {after} in {ms} ms");
    std::fs::remove_file(&host).ok();
}

#[test]
fn naming_what_was_just_made_is_one_change() {
    let f = RebuildFormat::Squashfs;
    let mut list = ChangeList::new();
    let rename = |path: &str, to: &str| Change::Rename {
        path: path.into(),
        new_name: to.into(),
    };
    list.record(
        f,
        Change::NewFolder {
            parent: "docs".into(),
            name: "New folder".into(),
        },
    )
    .unwrap();
    list.record(f, rename("docs/New folder", "taxes")).unwrap();
    assert_eq!(list.len(), 1);
    assert!(matches!(
        &list.changes()[0],
        Change::NewFolder { parent, name } if parent == "docs" && name == "taxes"
    ));
    // Another name of the same path, a root item, and a later change do not fold wrongly.
    list.record(f, rename("docs/New folder", "x")).unwrap();
    assert_eq!(list.len(), 2, "the old name no longer names the new folder");
    let mut root = ChangeList::new();
    root.record(
        f,
        Change::NewFolder {
            parent: String::new(),
            name: "a".into(),
        },
    )
    .unwrap();
    root.record(
        f,
        Change::Remove {
            path: "other".into(),
        },
    )
    .unwrap();
    root.record(f, rename("a", "b")).unwrap();
    assert_eq!(root.len(), 3, "a change came between the two");
    // A name the format refuses is refused before it can fold, and the folder keeps its name.
    let mut bad = ChangeList::new();
    bad.record(
        f,
        Change::NewFolder {
            parent: String::new(),
            name: "a".into(),
        },
    )
    .unwrap();
    assert!(bad.record(f, rename("a", &"n".repeat(300))).is_err());
    assert!(matches!(&bad.changes()[0], Change::NewFolder { name, .. } if name == "a"));
}

/// A file that changed after it was recorded is listed, and leaving it out takes with it every
/// later change that depends on it, but nothing else.
#[test]
fn a_changed_source_is_listed_and_can_be_left_out_with_what_depends_on_it() {
    let dir = scratch("changed");
    let kept = dir.join("kept.txt");
    let moved = dir.join("moved.txt");
    std::fs::write(&kept, b"kept").unwrap();
    std::fs::write(&moved, b"moved").unwrap();
    let mut list = ChangeList::new();
    let add = |name: &str, path: &PathBuf| Change::AddFile {
        parent: String::new(),
        name: name.into(),
        mode: 0o644,
        source: Source::Host(path.clone()),
    };
    list.record(RebuildFormat::Udf, add("kept.txt", &kept))
        .unwrap();
    list.record(RebuildFormat::Udf, add("moved.txt", &moved))
        .unwrap();
    list.record(
        RebuildFormat::Udf,
        Change::Rename {
            path: "moved.txt".into(),
            new_name: "renamed.txt".into(),
        },
    )
    .unwrap();
    list.record(
        RebuildFormat::Udf,
        Change::Remove {
            path: "renamed.txt".into(),
        },
    )
    .unwrap();
    list.record(
        RebuildFormat::Udf,
        Change::NewFolder {
            parent: String::new(),
            name: "dir".into(),
        },
    )
    .unwrap();
    assert!(list.changed_sources().is_empty());
    // (The rename of a file just added merges into the add.) A longer file is a changed file.
    std::fs::write(&moved, b"moved, and longer now").unwrap();
    let changed = list.changed_sources();
    assert_eq!(changed.len(), 1);
    assert_eq!(
        (changed[0].index, changed[0].path.as_str()),
        (1, "renamed.txt")
    );
    let indices: Vec<usize> = changed.iter().map(|c| c.index).collect();
    let rest = list.without(&indices);
    assert_eq!(
        rest.len(),
        2,
        "the kept file and the folder are all that is left"
    );
    assert!(matches!(&rest.changes()[0], Change::AddFile { name, .. } if name == "kept.txt"));
    assert!(matches!(&rest.changes()[1], Change::NewFolder { .. }));
    assert!(rest.changed_sources().is_empty());
    // A source that is gone is not "changed": opening it names it.
    std::fs::remove_file(&kept).unwrap();
    assert!(list.changed_sources().iter().all(|c| c.index != 0));
    let _ = std::fs::remove_dir_all(dir);
}

/// Leaving out a new file follows it through renames and moves and drops what removes or
/// overwrites it; leaving out an overwrite drops nothing else, because the file is still there.
#[test]
fn leaving_a_file_out_follows_its_renames_and_never_drops_what_acts_on_an_existing_file() {
    let dir = scratch("without");
    let host = dir.join("f.txt");
    std::fs::write(&host, b"f").unwrap();
    let record = |list: &mut ChangeList, change: Change| {
        list.record(RebuildFormat::Udf, change).unwrap();
    };
    let mut list = ChangeList::new();
    record(
        &mut list,
        Change::AddFile {
            parent: String::new(),
            name: "f".into(),
            mode: 0o644,
            source: Source::Host(host.clone()),
        },
    );
    record(
        &mut list,
        Change::NewFolder {
            parent: String::new(),
            name: "d".into(),
        },
    );
    record(
        &mut list,
        Change::Rename {
            path: "f".into(),
            new_name: "g".into(),
        },
    );
    record(
        &mut list,
        Change::Move {
            path: "g".into(),
            to_parent: "d".into(),
        },
    );
    record(
        &mut list,
        Change::Overwrite {
            path: "d/g".into(),
            source: Source::Bytes(Arc::from(vec![1u8])),
        },
    );
    record(&mut list, Change::Remove { path: "d/g".into() });
    let rest = list.without(&[0]);
    assert_eq!(rest.len(), 1);
    assert!(matches!(&rest.changes()[0], Change::NewFolder { .. }));

    // An overwrite of a file that exists is left out alone: the Remove after it stays.
    let mut list = ChangeList::new();
    record(
        &mut list,
        Change::Overwrite {
            path: "old.txt".into(),
            source: Source::Host(host),
        },
    );
    record(
        &mut list,
        Change::Remove {
            path: "old.txt".into(),
        },
    );
    let rest = list.without(&[0]);
    assert_eq!(rest.len(), 1);
    assert!(matches!(&rest.changes()[0], Change::Remove { .. }));
    let _ = std::fs::remove_dir_all(dir);
}

// ---- Verify-after-write of the rebuilt image (Y5 A6) ----------------------------------------------

/// Incompressible bytes, so a block is stored as it is and the image holds them verbatim.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// Flips one byte of `noise` inside the file at `path` (the first 64 bytes of it are found by search).
fn corrupt_noise(path: &Path, data: &[u8]) {
    let mut bytes = std::fs::read(path).unwrap();
    let at = bytes
        .windows(64)
        .position(|w| w == &data[..64])
        .expect("the stored noise is in the image");
    bytes[at + 20] ^= 0x55;
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_rebuilt_squashfs_that_reads_back_wrong_names_the_file_and_leaves_the_original() {
    use crate::fs::rebuild::{apply_atomically_verified, build_squashfs_tree, verify_squashfs};
    let dir = scratch("verify-sq");
    let image = dir.join("a.sqfs");
    std::fs::write(
        &image,
        atlas_squashfs::testkit::encoded_small(atlas_squashfs::Compressor::Gzip),
    )
    .unwrap();
    let before = std::fs::read(&image).unwrap();
    let data = noise(6000);
    let mut list = ChangeList::new();
    list.record(
        RebuildFormat::Squashfs,
        Change::Overwrite {
            path: "a".into(),
            source: Source::Bytes(data.clone().into()),
        },
    )
    .unwrap();
    // Untouched, the rebuild verifies.
    rebuild_squashfs(&image, &list).unwrap();
    std::fs::write(&image, &before).unwrap();
    let err = apply_atomically_verified(
        &image,
        |f| {
            let mut out = std::io::BufWriter::new(f);
            let tree = build_squashfs_tree(&image, &list, &mut out)?;
            out.flush().unwrap();
            Ok(tree)
        },
        |rebuilt, tree| {
            corrupt_noise(rebuilt, &data);
            verify_squashfs(rebuilt, &tree)
        },
    )
    .unwrap_err();
    match err {
        atlas_fs_core::error::Error::VerifyFailed { name, .. } => {
            assert!(name.ends_with("/a"), "{name}")
        }
        other => panic!("{other}"),
    }
    assert_eq!(std::fs::read(&image).unwrap(), before);
    assert!(!rebuild_path(&image).exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_rebuilt_cramfs_that_reads_back_wrong_names_the_file_and_leaves_the_original() {
    use crate::fs::rebuild::{apply_atomically_verified, build_cramfs_tree, verify_cramfs};
    let dir = scratch("verify-cram");
    let image = dir.join("a.cramfs");
    std::fs::write(
        &image,
        atlas_cramfs::testkit::image(&atlas_cramfs::build::Options::default()),
    )
    .unwrap();
    let before = std::fs::read(&image).unwrap();
    let probe = atlas_cramfs::mount(Arc::new(FileSource::open(&image).unwrap())).unwrap();
    let file = {
        let mut s = probe.read_dir(probe.root()).unwrap();
        let mut b = atlas_fs_core::fs::DirBatch::new();
        let mut found = None;
        loop {
            b.clear();
            let p = s.next_batch(&mut b, 64).unwrap();
            for e in b.iter() {
                if found.is_none() && e.kind == atlas_fs_core::fs::NodeKind::File {
                    found = Some(e.name.to_owned());
                }
            }
            if p == atlas_fs_core::fs::DirProgress::Done {
                break;
            }
        }
        found.expect("the sample has a file")
    };
    drop(probe);
    let data = noise(6000);
    let mut list = ChangeList::new();
    list.record(
        RebuildFormat::Cramfs,
        Change::Overwrite {
            path: file.clone(),
            source: Source::Bytes(data.clone().into()),
        },
    )
    .unwrap();
    rebuild_cramfs(&image, &list).unwrap();
    std::fs::write(&image, &before).unwrap();
    let err = apply_atomically_verified(
        &image,
        |f| build_cramfs_tree(&image, &list, f),
        |rebuilt, tree| {
            corrupt_noise(rebuilt, &data);
            verify_cramfs(rebuilt, &tree)
        },
    )
    .unwrap_err();
    match err {
        atlas_fs_core::error::Error::VerifyFailed { name, .. } => {
            assert!(name.ends_with(&format!("/{file}")), "{name}");
        }
        other => panic!("{other}"),
    }
    assert_eq!(std::fs::read(&image).unwrap(), before);
    assert!(!rebuild_path(&image).exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What the read-back costs (rule 5, Y5 A6): a 64-file, 128 MiB SquashFS image rebuilt with one
/// change, timed without and with `verify_squashfs`. Run with
/// `cargo test -p disk-atlas-lib --release --lib verify_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, writes 130 MiB to the temp folder"]
#[allow(clippy::print_stdout)] // the measurement is printed
fn verify_cost_of_a_rebuild() {
    use crate::fs::rebuild::{apply_atomically_verified, build_squashfs_tree, verify_squashfs};
    use atlas_squashfs::build::{Content, Data, Node, Options, encode};
    let dir = scratch("verify-cost");
    let image = dir.join("big.sqfs");
    let kids: Vec<Node> = (0..64)
        .map(|i| {
            let mut n = Node::dir(&format!("f{i}"), 0o644, Vec::new());
            n.content = Content::File(Data::Bytes(noise(2 << 20).into()));
            n
        })
        .collect();
    let root = Node::dir("", 0o755, kids);
    let options = Options {
        compressor: atlas_squashfs::Compressor::Gzip,
        block_size: 131_072,
        compressor_options: Vec::new(),
        mod_time: 1,
        fragments: true,
        exportable: false,
    };
    let mut f = File::create(&image).unwrap();
    encode(&root, &options, &mut f).unwrap();
    drop(f);
    for verify in [false, true] {
        let mut list = ChangeList::new();
        list.record(
            RebuildFormat::Squashfs,
            Change::NewFolder {
                parent: String::new(),
                name: format!("made-{verify}"),
            },
        )
        .unwrap();
        let started = std::time::Instant::now();
        apply_atomically_verified(
            &image,
            |f| {
                let mut out = std::io::BufWriter::with_capacity(1 << 20, f);
                let tree = build_squashfs_tree(&image, &list, &mut out)?;
                out.flush().unwrap();
                Ok(tree)
            },
            |rebuilt, tree| {
                if verify {
                    verify_squashfs(rebuilt, &tree)?;
                }
                Ok(())
            },
        )
        .unwrap();
        println!(
            "verify={verify}: {:.2} s for {} MiB",
            started.elapsed().as_secs_f64(),
            std::fs::metadata(&image).unwrap().len() >> 20
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
