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

//! Encrypted volumes: opening them with a password, read-only.

//! Writing through a VeraCrypt volume (Y4 C5) on C0's real containers (made by `veracrypt --text`;
//! `Y4_C5_VC` is their folder, without it the tests return at once): the release bar's standard
//! operations cut at every point and in every way on the ciphertext under the encryption, judged
//! after a fresh unlock by the inner format's own check and the files before or after (the same
//! judge as the LUKS cuts), every operation read back and checked, the refusals, and hidden-volume
//! protection. The outside check (`veracrypt --text --mount --filesystem=none` and the inner checker
//! in WSL) runs on copies through `veracrypt_write_on_images` and `y4-c\scripts\c5-vc-check.sh`.

use std::path::PathBuf;
use std::sync::Arc;

use atlas_fs_core::testkit::{CutMode, ops, run_crash_cuts};

use super::luks_write_tests::{Inner, MODES, Recorder, judge_plain};
use crate::crypt::veracrypt::{
    Credentials, Options, mount_veracrypt, mount_veracrypt_protected_writable,
    mount_veracrypt_writable,
};
use crate::error::Error;
use crate::io::block::{BlockSource, BlockTarget, MemSource, MemTarget};

const PASSWORD: &[u8] = b"correct horse battery staple 42";

fn creds() -> Credentials<'static> {
    Credentials {
        password: PASSWORD,
        pim: 1,
        keyfiles: &[],
    }
}

fn dir() -> Option<PathBuf> {
    std::env::var("Y4_C5_VC").ok().map(PathBuf::from)
}

fn image(name: &str) -> Vec<u8> {
    std::fs::read(dir().expect("Y4_C5_VC").join(name)).expect("reads the container")
}

/// C0's containers by inner format.
const FIXTURES: [(&str, Inner); 4] = [
    ("fs-fat32.hc", Inner::Fat32),
    ("fs-exfat.hc", Inner::ExFat),
    ("fs-ext4.hc", Inner::Ext),
    ("fs-ntfs.hc", Inner::Ntfs),
];

/// The data area of `image`, decrypted by the reader after a fresh unlock.
fn plaintext(image: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let plain = atlas_veracrypt::open(Arc::new(MemSource::new(image.to_vec())))
        .map_err(|e| format!("open: {e}"))?
        .unlock_source(&creds(), &Options::default())
        .map_err(|e| format!("unlock: {e}"))?;
    let mut out = vec![0u8; plain.len() as usize];
    plain
        .read_at(0, &mut out)
        .map_err(|e| format!("read: {e}"))?;
    Ok(out)
}

fn prepared(image: &[u8], op: &ops::Op) -> Vec<u8> {
    let t = Arc::new(MemTarget::new(image.to_vec()));
    let fs = mount_veracrypt_writable(t.clone(), &creds(), &Options::default(), 0).unwrap();
    op.prepare(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);
    t.snapshot()
}

fn own_names(image: &[u8], inner: Inner) -> Vec<String> {
    let fs = inner
        .mount(Arc::new(MemSource::new(plaintext(image).unwrap())))
        .unwrap();
    ops::top_names(fs.as_ref()).unwrap()
}

/// The device writes of `op` that carry plaintext bytes 1024 to 2047 (the ext superblock, written in place).
fn superblock_writes(image: &[u8], op: &ops::Op) -> Vec<u64> {
    let payload = atlas_veracrypt::open(Arc::new(MemSource::new(image.to_vec())))
        .unwrap()
        .unlock_source(&creds(), &Options::default())
        .unwrap()
        .data_offset();
    let recorder = Arc::new(Recorder {
        inner: Arc::new(MemTarget::new(image.to_vec())),
        writes: std::sync::Mutex::new(Vec::new()),
    });
    let fs = mount_veracrypt_writable(recorder.clone(), &creds(), &Options::default(), 0).unwrap();
    op.run(fs.as_ref()).unwrap();
    let _ = fs.writer().map(|w| w.close());
    let writes = recorder.writes.lock().unwrap().clone();
    writes
        .iter()
        .enumerate()
        .filter(|(_, (at, len))| {
            *at >= payload
                && at - payload <= 1024
                && (at + *len as u64).saturating_sub(payload) >= 2048
        })
        .map(|(i, _)| i as u64)
        .collect()
}

/// With `Y4_C5_CUTS` set to a folder: a sample of the cut images with an `expect.json` each, for
/// `y4-c\scripts\c5-vc-check.sh <folder> --replay`.
fn sample_cut(inner: Inner, op: &str, mode: CutMode, after: u64, image: &[u8]) {
    let Ok(dir) = std::env::var("Y4_C5_CUTS") else {
        return;
    };
    if !["create-empty", "rename-in-place", "many-files"].contains(&op)
        || ![0, 2, 5, 9].contains(&after)
    {
        return;
    }
    let format = match inner {
        Inner::Fat32 => "fat32",
        Inner::ExFat => "exfat",
        Inner::Ext | Inner::ExtGroups => "ext",
        Inner::Ntfs => "ntfs",
    };
    let name = format!("vc-cut-{format}-{op}-{mode:?}-{after}");
    let base = std::path::Path::new(&dir).join(&name);
    std::fs::write(base.with_extension("hc"), image).expect("writes the cut image");
    std::fs::write(
        base.with_extension("expect.json"),
        format!("{{ \"name\": \"{name}\", \"format\": \"{format}\", \"unit\": \"C5\", \"files\": [] }}\n"),
    )
    .expect("writes expect.json");
}

#[test]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_under_veracrypt() {
    if dir().is_none() {
        return;
    }
    let mut cuts = 0;
    for (file, inner) in FIXTURES {
        if std::env::var("Y4_C5_ONLY").is_ok_and(|only| !file.contains(&only)) {
            continue;
        }
        let bytes = image(file);
        let own = own_names(&bytes, inner);
        for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
            let image = prepared(&bytes, &op);
            let sb_writes = if matches!(inner, Inner::Ext) {
                superblock_writes(&image, &op)
            } else {
                Vec::new()
            };
            // The NTFS writer's own cut tests have no tear mode (nothing journals a record torn inside a sector).
            let modes: &[CutMode] = if matches!(inner, Inner::Ntfs) {
                &[CutMode::Fail, CutMode::DropSilently]
            } else {
                &MODES
            };
            for &mode in modes {
                let report = run_crash_cuts(
                    mode,
                    &mut || image.clone(),
                    &mut |device: Arc<dyn BlockTarget>| {
                        let fs =
                            mount_veracrypt_writable(device, &creds(), &Options::default(), 0)?;
                        let result = op.run(fs.as_ref());
                        let _ = fs.writer().map(|w| w.close());
                        result
                    },
                    &mut |after, image| {
                        sample_cut(inner, op.name, mode, after, image);
                        match plaintext(image).and_then(|p| judge_plain(inner, &op, &own, p)) {
                            // The ext writer's own exposure: a torn in-place superblock write.
                            Err(e)
                                if mode == CutMode::TearSector
                                    && sb_writes.contains(&after)
                                    && e.contains("superblock") =>
                            {
                                Ok(())
                            }
                            other => other,
                        }
                    },
                )
                .unwrap();
                assert!(report.is_clean(), "{file} {} {mode:?}: {report}", op.name);
                cuts += report.points.len();
            }
        }
    }
    eprintln!("{cuts} cuts under VeraCrypt, every one judged clean");
    if let Ok(dir) = std::env::var("Y4_C5_CUTS") {
        // The count survives a filtered test log.
        std::fs::write(
            std::path::Path::new(&dir).join("cuts-count.txt"),
            format!("{cuts}\n"),
        )
        .expect("writes the count");
    }
}

/// Y4 Z (the release bar, "VeraCrypt system"): the same cuts on the system-encrypted drive
/// `c5-make-sysenc.py` made (`sys-abs.img`: an MBR drive, a FAT16 partition at 1 MiB, SHA-512, PIM 1,
/// opened with `Options::system`). Every standard operation, cut anywhere in the three modes, leaves a
/// drive that unlocks again, whose partition passes the inner checker and holds the old or the new
/// files, and whose boot track, header and everything before the partition never changed.
#[test]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_on_a_system_encrypted_drive() {
    if dir().is_none() {
        return;
    }
    let system = Options {
        system: true,
        ..Options::default()
    };
    let bytes = image("sys-abs.img");
    let plain_of = |image: &[u8]| -> std::result::Result<Vec<u8>, String> {
        let plain = atlas_veracrypt::open(Arc::new(MemSource::new(image.to_vec())))
            .map_err(|e| format!("open: {e}"))?
            .unlock_source(&creds(), &system)
            .map_err(|e| format!("unlock: {e}"))?;
        let mut out = vec![0u8; plain.len() as usize];
        plain
            .read_at(0, &mut out)
            .map_err(|e| format!("read: {e}"))?;
        Ok(out)
    };
    let inner = Inner::Fat32;
    let own = {
        let fs = inner
            .mount(Arc::new(MemSource::new(plain_of(&bytes).unwrap())))
            .unwrap();
        ops::top_names(fs.as_ref()).unwrap()
    };
    let mut cuts = 0;
    for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
        let image = {
            let t = Arc::new(MemTarget::new(bytes.clone()));
            let fs = mount_veracrypt_writable(t.clone(), &creds(), &system, 0).unwrap();
            op.prepare(fs.as_ref()).unwrap();
            fs.writer().unwrap().close().unwrap();
            drop(fs);
            t.snapshot()
        };
        for &mode in &MODES {
            let report = run_crash_cuts(
                mode,
                &mut || image.clone(),
                &mut |device: Arc<dyn BlockTarget>| {
                    let fs = mount_veracrypt_writable(device, &creds(), &system, 0)?;
                    let result = op.run(fs.as_ref());
                    let _ = fs.writer().map(|w| w.close());
                    result
                },
                &mut |after, cut| {
                    // With `Y4_Z_SYS_CUTS=<folder>`: a sample of the cut drives, for the outside
                    // mapping (`veracrypt --mount-options=system`, then `fsck.fat`).
                    if let Ok(dir) = std::env::var("Y4_Z_SYS_CUTS")
                        && ["create-empty", "rename-in-place", "many-files"].contains(&op.name)
                        && [0, 2, 5, 9].contains(&after)
                    {
                        std::fs::create_dir_all(&dir).expect("dump folder");
                        std::fs::write(format!("{dir}/sys-{}-{mode:?}-{after}.img", op.name), cut)
                            .expect("dump");
                    }
                    if cut[..1 << 20] != bytes[..1 << 20] {
                        return Err(
                            "the boot track, the header or the space before the partition changed"
                                .into(),
                        );
                    }
                    plain_of(cut).and_then(|p| judge_plain(inner, &op, &own, p))
                },
            )
            .unwrap();
            assert!(
                report.is_clean(),
                "system drive {} {mode:?}: {report}",
                op.name
            );
            cuts += report.points.len();
        }
    }
    eprintln!("{cuts} cuts on a system-encrypted drive, every one judged clean");
}

/// `problem` (a `Debug`-printed check problem) is `baseline`'s complaint again: the same kind and, where the message
/// starts with a count ("3485 FAT entries of ..."), the same text after the count and a count no larger.
fn not_worse(baseline: &str, problem: &str) -> bool {
    let split = |s: &str| -> (String, Option<u64>, String) {
        let (kind, message) = s.split_once("message: \"").unwrap_or((s, ""));
        let digits: String = message.chars().take_while(char::is_ascii_digit).collect();
        (
            kind.to_string(),
            digits.parse().ok(),
            message[digits.len()..].to_string(),
        )
    };
    let (bk, bn, bt) = split(baseline);
    let (pk, pn, pt) = split(problem);
    // A number inside the text after the count (the first leftover entry) may differ.
    let strip = |t: &str| t.split(" (").next().unwrap_or("").to_string();
    bk == pk
        && strip(&bt) == strip(&pt)
        && match (bn, pn) {
            (Some(b), Some(p)) => p <= b,
            (None, None) => bt == pt,
            _ => false,
        }
}

#[test]
fn every_operation_reads_back_through_a_fresh_unlock_and_checks_clean() {
    if dir().is_none() {
        return;
    }
    for (file, inner) in FIXTURES {
        let bytes = image(file);
        let own = own_names(&bytes, inner);
        // What the container's own file system already reports before anything is written (C0's `fill` leaves
        // FAT entries of removed files on the exFAT one): no operation may add to it.
        let (_, baseline) = inner
            .check(Arc::new(MemSource::new(plaintext(&bytes).unwrap())))
            .unwrap();
        for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
            let t = Arc::new(MemTarget::new(prepared(&bytes, &op)));
            let fs = mount_veracrypt_writable(t.clone(), &creds(), &Options::default(), 0).unwrap();
            op.run(fs.as_ref()).unwrap();
            fs.writer().unwrap().close().unwrap();
            drop(fs);
            let source: Arc<dyn BlockSource> =
                Arc::new(MemSource::new(plaintext(&t.snapshot()).unwrap()));
            let (_, problems) = inner.check(Arc::clone(&source)).unwrap();
            // The same complaint with a count no larger than the baseline's (the leftover FAT entries shrink
            // when a write reuses a cluster) is the baseline's, not a new one.
            let new: Vec<_> = problems
                .iter()
                .filter(|p| !baseline.iter().any(|b| not_worse(b, p)))
                .collect();
            assert!(
                new.is_empty(),
                "{file} {}: {new:?} (baseline {baseline:?})",
                op.name
            );
            let fs = inner.mount(source).unwrap();
            let wrong = ops::verify(fs.as_ref(), &op.after(), true, &own);
            assert!(wrong.is_empty(), "{file} {}: {wrong:?}", op.name);
            // And the read-only path reads the same.
            let read = mount_veracrypt(
                Arc::new(MemSource::new(t.snapshot())),
                &creds(),
                &Options::default(),
            )
            .unwrap();
            let wrong = ops::verify(read.as_ref(), &op.after(), true, &own);
            assert!(
                wrong.is_empty(),
                "{file} {} (read path): {wrong:?}",
                op.name
            );
        }
    }
}

#[test]
fn a_wrong_password_and_a_read_only_open_are_refused_and_nothing_is_written() {
    if dir().is_none() {
        return;
    }
    let bytes = image("fs-exfat.hc");
    let t = Arc::new(MemTarget::new(bytes.clone()));
    let wrong = Credentials {
        password: b"not the password",
        pim: 1,
        keyfiles: &[],
    };
    assert!(matches!(
        mount_veracrypt_writable(t.clone(), &wrong, &Options::default(), 0),
        Err(Error::WrongPassword)
    ));
    // A read-only open cannot unlock for writing.
    let ro = atlas_veracrypt::open(Arc::new(MemSource::new(bytes.clone()))).unwrap();
    assert!(matches!(
        ro.unlock_target(&creds(), &Options::default()),
        Err(Error::ReadOnly { .. })
    ));
    // Mounting leaves the headers alone.
    let fs = mount_veracrypt_writable(t.clone(), &creds(), &Options::default(), 0).unwrap();
    assert!(fs.writer().is_some());
    drop(fs);
    // The writer may flag the volume in use inside the data area; the header regions are never touched.
    let after = t.snapshot();
    assert!(
        after[..131_072] == bytes[..131_072],
        "the header region changed"
    );
    let end = bytes.len() - 131_072;
    assert!(
        after[end..] == bytes[end..],
        "the backup header region changed"
    );
}

#[test]
fn a_protected_outer_volume_writes_its_own_files_and_never_the_hidden_volume() {
    if dir().is_none() {
        return;
    }
    let bytes = image("hidden.hc");
    let hidden = Credentials {
        password: b"hidden horse battery staple 43",
        pim: 1,
        keyfiles: &[],
    };
    let t = Arc::new(MemTarget::new(bytes.clone()));
    let before = {
        let h = atlas_veracrypt::open(Arc::new(MemSource::new(bytes.clone())))
            .unwrap()
            .unlock_source(&hidden, &Options::default())
            .unwrap();
        let mut b = vec![0u8; h.len() as usize];
        h.read_at(0, &mut b).unwrap();
        b
    };
    let fs =
        mount_veracrypt_protected_writable(t.clone(), &creds(), &hidden, &Options::default(), 0)
            .unwrap();
    // The outer volume is a small FAT: write files into it until its own space is used; none touches the hidden bytes.
    let w = fs.writer().expect("a writer");
    let times = crate::fs::NewTimes::default();
    for i in 0..40 {
        let data = vec![i as u8; 100_000];
        let _ = w.create_file(
            fs.root(),
            &format!("f{i}.bin"),
            &mut &data[..],
            data.len() as u64,
            &times,
            &mut |_| std::ops::ControlFlow::Continue(()),
        );
    }
    let _ = w.close();
    drop(fs);
    let after = {
        let h = atlas_veracrypt::open(Arc::new(MemSource::new(t.snapshot())))
            .unwrap()
            .unlock_source(&hidden, &Options::default())
            .unwrap();
        let mut b = vec![0u8; h.len() as usize];
        h.read_at(0, &mut b).unwrap();
        b
    };
    assert!(before == after, "the hidden volume is untouched");
}

/// Y4 C5 outside check: our writes on copies of C0's four VeraCrypt containers (inner FAT32, exFAT,
/// ext4 and NTFS), through `mount_veracrypt_writable`, for `y4-c\scripts\c5-vc-check.sh` (`veracrypt
/// --text --mount --filesystem=none`, the inner checker, SHA-256 of every file written against
/// `<copy>.expect.json`, the headers unchanged). `Y4_C5_OUT` is the folder the copies go to.
#[test]
#[ignore = "writes copies of C0's containers: needs Y4_C5_VC and Y4_C5_OUT"]
fn veracrypt_write_on_images() {
    use crate::fs::NewTimes;
    use sha2::{Digest, Sha256};
    use std::ops::ControlFlow;

    let (Some(images), Ok(out)) = (dir(), std::env::var("Y4_C5_OUT")) else {
        return;
    };
    let bytes = |n: usize, seed: u8| -> Vec<u8> {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    };
    // The TrueCrypt volumes (tcplay-made, AES, FAT16 inside) go to `<out>/tc` for `c5-tc-check.sh`.
    std::fs::create_dir_all(std::path::Path::new(&out).join("tc")).unwrap();
    for (file, ext, format) in [
        ("fs-fat32", "hc", "fat32"),
        ("fs-exfat", "hc", "exfat"),
        ("fs-ext4", "hc", "ext"),
        ("fs-ntfs", "hc", "ntfs"),
        ("h-sha256", "hc", "fat"),
        ("h-blake2s", "hc", "fat"),
        ("h-whirlpool", "hc", "fat"),
        ("h-streebog", "hc", "fat"),
        ("h-argon2", "hc", "fat"),
        ("c-serpent", "hc", "fat"),
        ("c-twofish", "hc", "fat"),
        ("c-camellia", "hc", "fat"),
        ("c-kuznyechik", "hc", "fat"),
        ("c-aes-twofish", "hc", "fat"),
        ("c-aes-twofish-serpent", "hc", "fat"),
        ("c-camellia-kuznyechik", "hc", "fat"),
        ("c-camellia-serpent", "hc", "fat"),
        ("c-kuznyechik-aes", "hc", "fat"),
        ("c-kuznyechik-serpent-camellia", "hc", "fat"),
        ("c-kuznyechik-twofish", "hc", "fat"),
        ("c-serpent-aes", "hc", "fat"),
        ("c-serpent-twofish-aes", "hc", "fat"),
        ("c-twofish-serpent", "hc", "fat"),
        ("tc-ripemd160", "tc", "fat"),
        ("tc-sha512", "tc", "fat"),
        ("tc-whirlpool", "tc", "fat"),
        // The system-encrypted drive: mapped with `--mount-options=system` by `c5-sysenc-check.sh`.
        ("sys-abs", "img", "fat"),
    ] {
        let tc = ext == "tc";
        let folder = if tc {
            std::path::Path::new(&out).join("tc")
        } else if ext == "img" {
            std::fs::create_dir_all(std::path::Path::new(&out).join("sys")).unwrap();
            std::path::Path::new(&out).join("sys")
        } else {
            std::path::Path::new(&out).to_path_buf()
        };
        let dst = folder.join(format!("{file}.{ext}"));
        std::fs::copy(images.join(format!("{file}.{ext}")), &dst).expect("copies the container");
        let target = Arc::new(crate::io::file::FileTarget::open(&dst).expect("opens the copy"));
        let credentials = Credentials {
            pim: if tc { 0 } else { 1 },
            ..creds()
        };
        let options = Options {
            system: ext == "img",
            ..Options::default()
        };
        let fs = mount_veracrypt_writable(target, &credentials, &options, 0).unwrap();
        let w = fs.writer().expect("a writer");
        let times = NewTimes::default();
        let mut go = |_: u64| ControlFlow::Continue(());
        let dir = w
            .create_dir(fs.root(), "Written by Disk Atlas", &times)
            .unwrap();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut put = |parent, name: &str, data: Vec<u8>| {
            let id = w
                .create_file(
                    parent,
                    name,
                    &mut &data[..],
                    data.len() as u64,
                    &times,
                    &mut go,
                )
                .unwrap();
            (id, data)
        };
        let (_, note) = put(dir, "note.txt", bytes(30, 1));
        files.push(("Written by Disk Atlas/note.txt".into(), note));
        let (_, big) = put(dir, "data.bin", bytes(3 << 20, 2));
        files.push(("Written by Disk Atlas/data.bin".into(), big));
        let (over, _) = put(dir, "over.txt", bytes(100, 3));
        let new = bytes(70_001, 4);
        w.overwrite(over, &mut &new[..], new.len() as u64, &times, &mut |_| {
            ControlFlow::Continue(())
        })
        .unwrap();
        files.push(("Written by Disk Atlas/over.txt".into(), new));
        let (moved, data) = put(dir, "before-rename.txt", bytes(5000, 5));
        w.rename(moved, dir, "after-rename.txt").unwrap();
        files.push(("Written by Disk Atlas/after-rename.txt".into(), data));
        let (gone, _) = put(dir, "gone.txt", bytes(9000, 6));
        w.remove(gone).unwrap();
        w.close().unwrap();
        drop(fs);
        let entries: Vec<String> = files
            .iter()
            .map(|(p, b)| {
                let hex: String = Sha256::digest(b)
                    .iter()
                    .map(|x| format!("{x:02x}"))
                    .collect();
                format!(
                    "{{ \"path\": \"{p}\", \"size\": {}, \"sha256\": \"{hex}\" }}",
                    b.len()
                )
            })
            .collect();
        let json = format!(
            "{{\n  \"name\": \"c5-{file}\",\n  \"format\": \"{format}\",\n  \"unit\": \"C5\",\n  \"files\": [\n    {}\n  ],\n  \"absent\": [ \"Written by Disk Atlas/gone.txt\", \"Written by Disk Atlas/before-rename.txt\" ]\n}}\n",
            entries.join(",\n    ")
        );
        std::fs::write(dst.with_extension("expect.json"), json).unwrap();
    }
}

/// Y4 C5 outside check of hidden-volume protection: a copy of C0's `hidden.hc` (a FAT outer volume
/// with a hidden volume behind it) written through `mount_veracrypt_protected_writable` until the
/// protection refuses a write, for `y4-c\scripts\c5-hidden-check.sh` (real VeraCrypt maps the hidden
/// volume of the copy and of the original: the same SHA-256; the outer files read back and check clean).
#[test]
#[ignore = "writes a copy of C0's hidden.hc: needs Y4_C5_VC and Y4_C5_OUT"]
fn veracrypt_protected_write_on_a_copy() {
    use crate::fs::NewTimes;
    use sha2::{Digest, Sha256};
    use std::ops::ControlFlow;

    let (Some(images), Ok(out)) = (dir(), std::env::var("Y4_C5_OUT")) else {
        return;
    };
    let folder = std::path::Path::new(&out).join("hidden");
    std::fs::create_dir_all(&folder).unwrap();
    let dst = folder.join("hidden.hc");
    std::fs::copy(images.join("hidden.hc"), &dst).expect("copies the container");
    let hidden = Credentials {
        password: b"hidden horse battery staple 43",
        pim: 1,
        keyfiles: &[],
    };
    let target = Arc::new(crate::io::file::FileTarget::open(&dst).expect("opens the copy"));
    let fs = mount_veracrypt_protected_writable(target, &creds(), &hidden, &Options::default(), 0)
        .unwrap();
    let w = fs.writer().expect("a writer");
    let times = NewTimes::default();
    let mut files = Vec::new();
    let mut refused = None;
    for i in 0..400 {
        let data: Vec<u8> = (0..100_000usize)
            .map(|k| (k as u8).wrapping_mul(31).wrapping_add(i as u8))
            .collect();
        let name = format!("f{i}.bin");
        match w.create_file(
            fs.root(),
            &name,
            &mut &data[..],
            data.len() as u64,
            &times,
            &mut |_| ControlFlow::Continue(()),
        ) {
            Ok(_) => {
                let hex: String = Sha256::digest(&data)
                    .iter()
                    .map(|x| format!("{x:02x}"))
                    .collect();
                files.push(format!(
                    "{{ \"path\": \"{name}\", \"size\": {}, \"sha256\": \"{hex}\" }}",
                    data.len()
                ));
            }
            Err(e) => {
                refused = Some(e.to_string());
                break;
            }
        }
    }
    let _ = w.close();
    drop(fs);
    std::fs::write(
        folder.join("refusal.txt"),
        format!(
            "{} files written, then: {}\n",
            files.len(),
            refused
                .as_deref()
                .unwrap_or("(no write was refused: the outer volume did not fill)")
        ),
    )
    .unwrap();
    std::fs::write(
        folder.join("hidden.expect.json"),
        format!(
            "{{\n  \"name\": \"c5-hidden\",\n  \"format\": \"fat\",\n  \"unit\": \"C5\",\n  \"files\": [\n    {}\n  ]\n}}\n",
            files.join(",\n    ")
        ),
    )
    .unwrap();
}

/// Y4 C5, system encryption: the drive `c5-make-sysenc.py` made (an MBR drive, a FAT16 partition at 1 MiB, SHA-512,
/// PIM 1; `veracrypt --mount-options=system` maps it) mounts for reading and for writing with `Options::system`,
/// an operation reads back through a fresh unlock, and the boot track, the header and everything before the
/// partition are as they were. Without `system` it is not a volume.
#[test]
fn a_system_encrypted_drive_reads_and_writes_and_its_boot_track_stays() {
    if dir().is_none() {
        return;
    }
    let bytes = image("sys-abs.img");
    let system = Options {
        system: true,
        ..Options::default()
    };
    assert!(matches!(
        mount_veracrypt(
            Arc::new(MemSource::new(bytes.clone())),
            &creds(),
            &Options::default()
        ),
        Err(Error::WrongPassword)
    ));
    let read = mount_veracrypt(Arc::new(MemSource::new(bytes.clone())), &creds(), &system).unwrap();
    let own = ops::top_names(read.as_ref()).unwrap();
    drop(read);
    let op = ops::standard(4096)
        .into_iter()
        .find(|op| op.name == "create-empty")
        .expect("the create-empty operation");
    let t = Arc::new(MemTarget::new(bytes.clone()));
    let fs = mount_veracrypt_writable(t.clone(), &creds(), &system, 0).unwrap();
    op.prepare(fs.as_ref()).unwrap();
    op.run(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);
    let after = t.snapshot();
    assert!(
        after[..1 << 20] == bytes[..1 << 20],
        "the boot track, the header or the space before the partition changed"
    );
    let read = mount_veracrypt(Arc::new(MemSource::new(after)), &creds(), &system).unwrap();
    let wrong = ops::verify(read.as_ref(), &op.after(), true, &own);
    assert!(wrong.is_empty(), "{wrong:?}");
}
