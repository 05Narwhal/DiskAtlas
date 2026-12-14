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

use super::{list, open, open_writable, open_writable_container};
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

/// The number a problem message starts with ("11769 FAT entries ..."), 0 when it starts with none.
fn leading_count(message: &str) -> u64 {
    message
        .split_whitespace()
        .next()
        .and_then(|word| word.parse().ok())
        .unwrap_or(0)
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

/// `leftover_baseline`: the stale entries the volume already had before any write of ours. A volume made
/// on an encrypted device whose decrypted bytes were noise before the maker ran (a LUKS volume over a
/// zeroed file) keeps stale FAT entries in the clusters the maker does not use (the outside checker does not
/// mind them); the check may then report that many `Leftover` entries or fewer, and no other kind of problem.
fn write_all(fs: &dyn FileSystem, has_check: bool, leftover_baseline: Option<u64>) {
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
            leftover_baseline.is_some_and(|baseline| {
                report.problems.iter().all(|problem| {
                    problem.kind == crate::fs::ProblemKind::Leftover
                        && leading_count(&problem.message) <= baseline
                })
            }) || report.problems.is_empty(),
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
        write_all(&*volume, false, None);
        drop(volume);
        container.close().unwrap();
        let again = writable::mount_apfs_writable(target).unwrap();
        assert_read_back(&*again.volume(0).unwrap());
        // A writable mount marks the container in use until it is closed.
        again.close().unwrap();
        return;
    }
    let fs = writable::mount_writable(Arc::clone(&target), content, 0).unwrap();
    write_all(&*fs, has_volume_check(&content), None);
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

/// Y4 C6: an encrypted volume (LUKS, Core Storage or VeraCrypt) driven through a Linux block device as the app
/// drives it: the device is opened through the guard and `O_EXCL`, the container is unlocked for writing with
/// `Y4_C6_SECRET`, the writers' operations run on the file system inside, the device is closed and opened again
/// (a fresh unlock) to read everything back. A wrong secret must fail before anything is written, and the header
/// bytes of the container must be as they were. `Y4_C6_KIND` is `luks`, `corestorage` or `veracrypt`;
/// `Y4_C6_PIM` is the VeraCrypt PIM (default 0). `tools/y4/c6-drive.sh` makes the devices and runs the
/// outside checkers on the images afterwards.
#[test]
#[allow(clippy::print_stderr)]
#[ignore = "needs a device: tools/y4/c6-drive.sh in WSL as root"]
fn y4_c6_an_encrypted_volume_through_a_device() {
    use crate::crypt::veracrypt::{Credentials, Options, mount_veracrypt_writable};
    use crate::fs::writable::{mount_corestorage_writable, mount_luks_writable};

    let dev = checked_device();
    let (start, len) = range();
    let kind = env("Y4_C6_KIND");
    let secret = env("Y4_C6_SECRET");
    let pim: u32 = std::env::var("Y4_C6_PIM").map_or(0, |pim| pim.parse().unwrap());
    let mount =
        |target: Arc<dyn BlockTarget>, secret: &str| -> crate::error::Result<Arc<dyn FileSystem>> {
            match kind.as_str() {
                "luks" => mount_luks_writable(target, secret, 0),
                "corestorage" => mount_corestorage_writable(target, 0, Some(secret), 0),
                "veracrypt" | "veracrypt-system" => mount_veracrypt_writable(
                    target,
                    &Credentials {
                        password: secret.as_bytes(),
                        pim,
                        keyfiles: &[],
                    },
                    &Options {
                        // A system drive is opened whole: its header is in the boot track.
                        system: kind == "veracrypt-system",
                        ..Options::default()
                    },
                    0,
                ),
                other => panic!("unknown Y4_C6_KIND {other}"),
            }
        };
    let header_of = |dev: &Path| {
        let source = open(dev).unwrap();
        let mut head = vec![0u8; 1 << 20];
        source.read_at(start, &mut head).unwrap();
        head
    };
    let before = header_of(&dev);
    // VeraCrypt keeps its headers in the first and the last 128 KiB of the volume (outer, hidden and backup).
    let tail_of = |dev: &Path| {
        let source = open(dev).unwrap();
        let mut tail = vec![0u8; 128 << 10];
        source
            .read_at(start + len - (128 << 10), &mut tail)
            .unwrap();
        tail
    };
    let tail_before = tail_of(&dev);
    let system = kind == "veracrypt-system";
    let head_len = match kind.as_str() {
        "veracrypt" => 128 << 10,
        // The boot track, the header at sector 62 and everything before the partition.
        "veracrypt-system" => 1 << 20,
        _ => 64 << 10,
    };
    // A VeraCrypt volume has no signature: the caller proved the secret on a read view, so it says so.
    let open_dev = || -> Arc<dyn BlockTarget> {
        if kind == "veracrypt" || system {
            Arc::new(open_writable_container(&dev, start, len).unwrap())
        } else {
            Arc::new(open_writable(&dev, start, len).unwrap())
        }
    };
    if kind == "veracrypt" || system {
        assert!(
            matches!(open_writable(&dev, start, len), Err(Error::ReadOnly { .. })),
            "without the container flag the guard must refuse a volume with no signature"
        );
    }

    // A wrong secret: refused, nothing written, the device free again.
    let target = open_dev();
    assert!(
        matches!(
            mount(Arc::clone(&target), "not the secret 1234"),
            Err(Error::WrongPassword)
        ),
        "a wrong secret was not refused"
    );
    drop(target);
    assert!(
        header_of(&dev) == before,
        "a wrong secret changed the header"
    );

    let target = open_dev();
    let fs = mount(target, &secret).unwrap();
    eprintln!(
        "C6: {dev:?} {start}+{len}: {kind} unlocked, inside {}",
        fs.info().format.unwrap_or("?")
    );
    // The volume as the container's maker left it, before any write of ours (what our check says of it).
    let mut baseline = None;
    if let Some(writer) = fs.writer()
        && let Ok(report) = writer.check()
        && !report.problems.is_empty()
        && report
            .problems
            .iter()
            .all(|problem| problem.kind == crate::fs::ProblemKind::Leftover)
    {
        let stale = report
            .problems
            .iter()
            .map(|problem| leading_count(&problem.message))
            .sum();
        eprintln!("C6: the maker left {stale} stale entries before any write of ours");
        baseline = Some(stale);
    }
    write_all(&*fs, false, baseline);
    drop(fs);
    assert!(
        header_of(&dev)[..head_len] == before[..head_len],
        "writing changed the container's header"
    );
    assert!(
        kind != "veracrypt" || tail_of(&dev) == tail_before,
        "writing changed the VeraCrypt backup headers"
    );

    // Opened again, unlocked again: everything is there.
    let target = open_dev();
    let fs = mount(target, &secret).unwrap();
    assert_read_back(&*fs);
    // The read-back mounted for writing too (FAT and ext mark the volume in use): close it as it was.
    fs.writer().expect("a writer").close().unwrap();
    drop(fs);
    eprintln!("C6: {kind} written through {dev:?}, unlocked again, read back");
}
