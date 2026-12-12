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

//! Y4 F5 (writers §9): every writer, driven through a Linux block device the
//! way the app drives a disk: [`list`](super::list) shows it,
//! [`open_writable`](super::open_writable) puts it through the guard and the
//! `O_EXCL` open, the probe names the volume, the writer table mounts it, and
//! after `close` the volume is read back through [`open`](super::open).
//! `tools/y4/f5-drive.sh` makes each image and device in WSL as root, runs
//! these (ignored) tests, and then the outside checker on the image.
//!
//! **Never a real disk.** The device must be a loop device whose backing file
//! lies under `Y4_F5_ALLOWED`, or (for a VHD attached with `wsl --mount
//! --bare`) a disk whose GPT disk GUID, read before anything else, is
//! `Y4_F5_DISK_GUID`, a GUID the script wrote into that VHD.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlas_partition::Guid;

use super::{list, open, open_writable};
use crate::error::Error;
use crate::fs::probe::{self, Content};
use crate::fs::writable;
use crate::fs::{FileSystem, NewTimes, NodeId, Stream};
use crate::io::block::{BlockSource, BlockTarget};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// The device of `Y4_F5_DEV`, after checking that it may be written.
fn checked_device() -> PathBuf {
    let dev = PathBuf::from(env("Y4_F5_DEV"));
    let name = dev
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    assert_eq!(
        dev.parent(),
        Some(Path::new("/dev")),
        "not a /dev node: {dev:?}"
    );
    let is_loop = name
        .strip_prefix("loop")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if is_loop {
        let backing =
            std::fs::read_to_string(format!("/sys/block/{name}/loop/backing_file")).unwrap();
        assert!(
            backing.trim().starts_with(&env("Y4_F5_ALLOWED")),
            "backing file {backing}"
        );
    } else {
        // A disk attached by `wsl --mount --bare`: its GPT header (LBA 1,
        // read-only) must carry the disk GUID the script wrote.
        let want = env("Y4_F5_DISK_GUID").to_ascii_uppercase();
        let disk = open(&dev).unwrap();
        let sector = u64::from(disk.sector_size());
        let mut header = [0u8; 92];
        disk.read_at(sector, &mut header).unwrap();
        assert_eq!(&header[..8], b"EFI PART", "no GPT on {dev:?}");
        let mut guid = [0u8; 16];
        guid.copy_from_slice(&header[56..72]);
        assert_eq!(
            Guid(guid).to_string().to_ascii_uppercase(),
            want,
            "not the test VHD"
        );
    }
    dev
}

fn range() -> (u64, u64) {
    (
        env("Y4_F5_START").parse().unwrap(),
        env("Y4_F5_LEN").parse().unwrap(),
    )
}

fn at(fs: &dyn FileSystem, path: &str) -> Option<NodeId> {
    path.split('/')
        .filter(|name| !name.is_empty())
        .try_fold(fs.root(), |dir, name| fs.lookup(dir, name).unwrap())
}

fn read(fs: &dyn FileSystem, path: &str) -> Vec<u8> {
    let node = at(fs, path).unwrap_or_else(|| panic!("{path} is missing"));
    let source = fs.open(node, Stream::Data).unwrap();
    let mut buf = vec![0u8; usize::try_from(source.len()).unwrap()];
    source.read_at(0, &mut buf).unwrap();
    buf
}

/// The bytes of the large file: not a repeating block, so a misplaced
/// cluster shows.
fn big() -> Vec<u8> {
    (0u32..300 * 1024)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

const HELLO_1: &[u8] = b"first version, written through the device\n";
const HELLO_2: &[u8] = b"second version: overwritten through /dev on Linux by Disk Atlas\n";

/// The files the volume holds after [`write_all`], as (path, bytes); `gone.txt`
/// and `f5/big.bin` must be absent.
fn expected() -> Vec<(&'static str, Vec<u8>)> {
    vec![("f5/hello.txt", HELLO_2.to_vec()), ("moved.bin", big())]
}

/// Every operation kind the writers share: create a folder, create two
/// files, overwrite one, rename and move one, create and remove a third.
/// Whether the writer answers `check()`. The HFS family, NTFS and APFS writers do not (their volume checkers live
/// outside the writer API and the outside tools, `fsck.hfsplus`, `ntfsfix` and `apfsck`, are this test's check for
/// them); every other format must.
fn has_volume_check(content: &Content) -> bool {
    !matches!(
        content,
        Content::Hfs
            | Content::HfsPlus
            | Content::Hfsx
            | Content::HfsWrapped
            | Content::Ntfs
            | Content::Apfs
    )
}

fn write_all(fs: &dyn FileSystem, has_check: bool) {
    let w = fs.writer().expect("mounted without a writer");
    let times = NewTimes::default();
    let mut go = |_| ControlFlow::Continue(());
    let dir = w.create_dir(fs.root(), "f5", &times).unwrap();
    let hello = w
        .create_file(
            dir,
            "hello.txt",
            &mut &HELLO_1[..],
            HELLO_1.len() as u64,
            &times,
            &mut go,
        )
        .unwrap();
    let data = big();
    let big_node = w
        .create_file(
            dir,
            "big.bin",
            &mut &data[..],
            data.len() as u64,
            &times,
            &mut go,
        )
        .unwrap();
    w.overwrite(
        hello,
        &mut &HELLO_2[..],
        HELLO_2.len() as u64,
        &times,
        &mut go,
    )
    .unwrap();
    w.rename(big_node, fs.root(), "moved.bin").unwrap();
    let gone = w
        .create_file(fs.root(), "gone.txt", &mut &b"bye"[..], 3, &times, &mut go)
        .unwrap();
    w.remove(gone).unwrap();
    // A format without a writer-side check says Unsupported (see `has_volume_check`); any other answer must be clean.
    match w.check() {
        Ok(report) => assert!(
            report.problems.is_empty(),
            "our check: {:?}",
            report.problems
        ),
        Err(crate::error::Error::Unsupported(_)) if !has_check => {}
        Err(e) => panic!("our check: {e}"),
    }
    w.close().unwrap();
}

fn assert_read_back(fs: &dyn FileSystem) {
    for (path, bytes) in expected() {
        assert!(read(fs, path) == bytes, "{path} reads back different");
    }
    assert!(at(fs, "gone.txt").is_none());
    assert!(at(fs, "f5/big.bin").is_none());
}

/// Run with the volume unmounted: the whole path, then the read-back.
#[test]
#[allow(clippy::print_stderr)] // the progress line f5-drive.sh reads
#[ignore = "needs a device: tools/y4/f5-drive.sh in WSL as root"]
fn y4_f5_every_writer_through_a_device() {
    let dev = checked_device();
    let (start, len) = range();
    // The listing shows the device (a loop device with its file).
    let listed = list().unwrap();
    assert!(
        listed.iter().any(|d| d.path == dev),
        "{dev:?} is not listed: {listed:?}"
    );
    let target: Arc<dyn BlockTarget> = Arc::new(open_writable(&dev, start, len).unwrap());
    let content = probe::probe(&*target).unwrap();
    eprintln!("F5: {dev:?} {start}+{len}: {}", content.format_name());
    if content == Content::Apfs {
        let container = writable::mount_apfs_writable(Arc::clone(&target)).unwrap();
        let volume = container.volume(0).unwrap();
        write_all(&*volume, false);
        drop(volume);
        container.close().unwrap();
        let again = writable::mount_apfs_writable(target).unwrap();
        assert_read_back(&*again.volume(0).unwrap());
        // A writable mount marks the container in use until it is closed.
        again.close().unwrap();
        return;
    }
    let fs = writable::mount_writable(Arc::clone(&target), content, 0).unwrap();
    write_all(&*fs, has_volume_check(&content));
    drop(fs);
    drop(target);
    // Read back through a read-only open of the same device.
    let source: Arc<dyn BlockSource> =
        Arc::new(crate::io::block::Slice::new(Arc::new(open(&dev).unwrap()), start, len).unwrap());
    let mounted = probe::mount(source, content).unwrap().unwrap();
    assert_read_back(&*mounted.into_volume().unwrap());
}

/// Run with the volume mounted by Linux: refused before anything is opened
/// for writing, and the mounted volume is named.
#[test]
#[ignore = "needs a device: tools/y4/f5-drive.sh in WSL as root"]
fn y4_f5_a_mounted_volume_is_refused() {
    let dev = checked_device();
    let (start, len) = range();
    let err = open_writable(&dev, start, len).unwrap_err();
    assert!(
        matches!(&err, Error::ReadOnly { reason } if reason.contains("unmount")),
        "{err:?}"
    );
    assert!(!super::mounted_volumes(&dev).unwrap().is_empty());
}
