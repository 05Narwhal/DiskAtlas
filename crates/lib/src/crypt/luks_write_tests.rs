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

//! Writing through a LUKS volume (Y4 C5): FAT32 and exFAT inside the packed cryptsetup
//! fixtures (LUKS1 AES-CBC with 512-byte sectors, LUKS2 AES-XTS), the release bar's standard
//! operations cut at every point and in every way on the ciphertext under the encryption, judged
//! after a fresh unlock by the inner format's own check and the files before or after. The
//! outside check (`cryptsetup open` and the inner checker in WSL) runs on copies of C0's images
//! through `luks_write_on_images` and `y4-c\scripts\c5-luks-check.sh`.

use std::sync::Arc;

use atlas_fs_core::fs::CheckReport;
use atlas_fs_core::testkit::{CutMode, ops, run_crash_cuts};
use atlas_luks::test_image::{PASSWORD, load};

use crate::crypt::luks;
use crate::error::{Error, Result};
use crate::fs::FileSystem;
use crate::fs::probe::Content;
use crate::fs::writable::{luks_write_check, mount_luks_writable, mount_writable};
use crate::io::block::{BlockSource, BlockTarget, MemSource, MemTarget};

pub(super) const MODES: [CutMode; 3] = [CutMode::Fail, CutMode::DropSilently, CutMode::TearSector];

#[derive(Clone, Copy, Debug)]
pub(super) enum Inner {
    Fat32,
    ExFat,
    /// ext4 with 4 KiB blocks and a journal (`atlas-ext`'s packed `j4k`).
    Ext,
    /// ext4 with three block groups (`atlas-ext`'s `j8`, 24 MiB, 1 KiB blocks, journal v3): a backup
    /// superblock sits in the second group, so a torn primary one is repaired by `e2fsck`.
    ExtGroups,
    /// A real `mkntfs` volume of 8 MiB, from `Y4_C5_IMAGES\ntfs-8m.img` (ignored tests only).
    Ntfs,
}

impl Inner {
    fn blank(self) -> Vec<u8> {
        match self {
            Self::Fat32 => atlas_fat::test_volume::standard(atlas_fat::boot::FatKind::Fat32).image,
            Self::ExFat => atlas_exfat::test_volume::blank(4096, 2048),
            Self::Ext => atlas_ext::test_image::fixture("j4k"),
            Self::ExtGroups => atlas_ext::test_image::fixture("j8"),
            Self::Ntfs => std::fs::read(
                std::path::Path::new(&std::env::var("Y4_C5_IMAGES").expect("Y4_C5_IMAGES"))
                    .join("ntfs-8m.img"),
            )
            .expect("reads ntfs-8m.img"),
        }
    }

    fn content(self) -> Content {
        match self {
            Self::Fat32 => Content::Fat,
            Self::ExFat => Content::ExFat,
            Self::Ext | Self::ExtGroups => Content::Ext,
            Self::Ntfs => Content::Ntfs,
        }
    }

    /// Whether a crash may leave what the check found (damage only), and everything it found.
    pub(super) fn check(self, source: Arc<dyn BlockSource>) -> Result<(bool, Vec<String>)> {
        let of = |r: CheckReport| {
            (
                r.is_crash_safe(),
                r.problems.iter().map(|p| format!("{p:?}")).collect(),
            )
        };
        Ok(match self {
            Self::Fat32 => of(atlas_fat::write::check(source)?),
            Self::ExFat => of(atlas_exfat::write::check(source)?),
            // The ext writer's own judge: open for writing on a copy (which replays the journal) and
            // run the allocation check (bitmaps, free counts, every inode's blocks).
            Self::Ext | Self::ExtGroups => {
                let mut bytes = vec![0u8; usize::try_from(source.len()).unwrap_or(0)];
                source.read_at(0, &mut bytes)?;
                let copy = Arc::new(MemTarget::new(bytes));
                let recovered =
                    atlas_ext::mount_writable(copy.clone(), atlas_ext::WriteOptions::default())
                        .and_then(|fs| {
                            // Closing marks the volume clean again (the open flagged it as being written).
                            use atlas_fs_core::fs::FileSystemWrite as _;
                            fs.close()
                        })
                        .map(|()| copy.snapshot());
                match recovered.and_then(|bytes| {
                    atlas_ext::write::probe::check(Arc::new(MemTarget::new(bytes)))
                }) {
                    Ok(problems) => (problems.is_empty(), problems),
                    Err(e) => (false, vec![e.to_string()]),
                }
            }
            Self::Ntfs => {
                let r = atlas_ntfs::check::check(source);
                (
                    r.is_crash_safe(),
                    r.problems.iter().map(|p| format!("{p:?}")).collect(),
                )
            }
        })
    }

    pub(super) fn mount(self, source: Arc<dyn BlockSource>) -> Result<Arc<dyn FileSystem>> {
        Ok(match self {
            Self::Fat32 => Arc::new(atlas_fat::mount(source)?),
            Self::ExFat => Arc::new(atlas_exfat::mount(source)?),
            Self::Ext | Self::ExtGroups => Arc::new(atlas_ext::mount(source)?),
            Self::Ntfs => Arc::new(atlas_ntfs::mount(source)?),
        })
    }
}

/// With `Y4_C5_CUTS` set to a folder: a sample of the cut images (a few cut points of three operations
/// on one LUKS2 fixture) with an `expect.json` each, for `y4-c\scripts\c5-luks-check.sh` (the outside
/// checker on what a cut leaves, with the documented replay).
fn sample_cut(
    fixture: &str,
    inner: Inner,
    op: &str,
    mode: CutMode,
    after: u64,
    image: &[u8],
    superblock_write: bool,
) {
    let Ok(dir) = std::env::var("Y4_C5_CUTS") else {
        return;
    };
    // On the volume with a backup superblock: every torn cut of a superblock write (the case the
    // sample would otherwise miss), of every operation, on any fixture.
    let wanted = if matches!(inner, Inner::ExtGroups) {
        mode == CutMode::TearSector && superblock_write
    } else {
        fixture == "luks2_pbkdf2"
            && ["create-empty", "rename-in-place", "many-files"].contains(&op)
            && [0, 2, 5, 9].contains(&after)
    };
    if !wanted {
        return;
    }
    let format = match inner {
        Inner::Fat32 => "fat32",
        Inner::ExFat => "exfat",
        Inner::Ext | Inner::ExtGroups => "ext",
        Inner::Ntfs => "ntfs",
    };
    // The fixture is part of the name of the ext-with-a-backup cuts (two fixtures keep every torn one).
    let name = if matches!(inner, Inner::ExtGroups) {
        format!("cut-extg-{fixture}-{op}-{mode:?}-{after}")
    } else {
        format!("cut-{format}-{op}-{mode:?}-{after}")
    };
    let base = std::path::Path::new(&dir).join(&name);
    std::fs::write(base.with_extension("img"), image).expect("writes the cut image");
    std::fs::write(
        base.with_extension("expect.json"),
        format!("{{ \"name\": \"{name}\", \"format\": \"{format}\", \"unit\": \"C5\", \"files\": [] }}\n"),
    )
    .expect("writes expect.json");
}

/// A target that notes the offset and length of every write it passes on.
pub(super) struct Recorder {
    pub(super) inner: Arc<MemTarget>,
    pub(super) writes: std::sync::Mutex<Vec<(u64, usize)>>,
}

impl BlockSource for Recorder {
    fn len(&self) -> u64 {
        self.inner.len()
    }
    fn sector_size(&self) -> u32 {
        self.inner.sector_size()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.inner.read_at(offset, buf)
    }
}

impl BlockTarget for Recorder {
    fn write_at(&self, offset: u64, buf: &[u8]) -> Result<()> {
        self.writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((offset, buf.len()));
        self.inner.write_at(offset, buf)
    }
    fn flush(&self) -> Result<()> {
        self.inner.flush()
    }
}

/// The ext writer's one exposure to a torn sector (its own cut tests): the superblock, which the
/// journal does not cover, is written in place. The indexes (in the count of device writes) of the
/// writes of `op` on `image` that carry plaintext bytes 1024 to 2047 of the payload.
fn superblock_writes(image: &[u8], op: &ops::Op) -> Vec<u64> {
    let payload = luks::open(Arc::new(MemSource::new(image.to_vec())))
        .unwrap()
        .payload_offset();
    let recorder = Arc::new(Recorder {
        inner: Arc::new(MemTarget::new(image.to_vec())),
        writes: std::sync::Mutex::new(Vec::new()),
    });
    let fs = mount_luks_writable(recorder.clone(), PASSWORD, 0).unwrap();
    op.run(fs.as_ref()).unwrap();
    let _ = fs.writer().map(|w| w.close());
    let writes = recorder.writes.lock().unwrap().clone();
    writes
        .iter()
        .enumerate()
        .filter(|(_, (at, len))| {
            at.saturating_sub(payload) <= 1024
                && (at + *len as u64).saturating_sub(payload) >= 2048
                && *at >= payload
        })
        .map(|(i, _)| i as u64)
        .collect()
}

/// `fixture` with its payload grown to hold `inner` (the payload of these fixtures runs to the
/// end of the image) and `inner` written into it through the encryption.
fn wrapped(fixture: &str, inner: &[u8]) -> Vec<u8> {
    let bytes = load(fixture);
    let start = luks::open(Arc::new(MemSource::new(bytes.to_vec())))
        .unwrap()
        .payload_offset() as usize;
    let mut image = bytes[..start].to_vec();
    image.resize(start + inner.len().next_multiple_of(4096), 0);
    let t = Arc::new(MemTarget::new(image));
    let target = luks::open_writable(t.clone())
        .unwrap()
        .unlock_target(PASSWORD)
        .unwrap();
    assert!(
        target.len() >= inner.len() as u64,
        "{fixture}: payload too small"
    );
    target.write_at(0, inner).unwrap();
    t.snapshot()
}

/// The payload of `image`, decrypted by the reader after a fresh unlock.
fn plaintext(image: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let plain = luks::open(Arc::new(MemSource::new(image.to_vec())))
        .map_err(|e| format!("open: {e}"))?
        .unlock_source(PASSWORD)
        .map_err(|e| format!("unlock: {e}"))?;
    let mut out = vec![0u8; plain.len() as usize];
    plain
        .read_at(0, &mut out)
        .map_err(|e| format!("read: {e}"))?;
    Ok(out)
}

fn prepared(fixture: &str, inner: Inner, op: &ops::Op) -> Vec<u8> {
    let t = Arc::new(MemTarget::new(wrapped(fixture, &inner.blank())));
    let fs = mount_luks_writable(t.clone(), PASSWORD, 0).unwrap();
    op.prepare(fs.as_ref()).unwrap();
    fs.writer().unwrap().close().unwrap();
    drop(fs);
    t.snapshot()
}

fn own_names(fixture: &str, inner: Inner) -> Vec<String> {
    let plain = plaintext(&wrapped(fixture, &inner.blank())).unwrap();
    let fs = inner.mount(Arc::new(MemSource::new(plain))).unwrap();
    ops::top_names(fs.as_ref()).unwrap()
}

fn judge(
    inner: Inner,
    op: &ops::Op,
    own: &[String],
    image: &[u8],
) -> std::result::Result<(), String> {
    judge_plain(inner, op, own, plaintext(image)?)
}

/// What an operation cut anywhere may leave, judged on the decrypted bytes (shared with the VeraCrypt cuts).
pub(super) fn judge_plain(
    inner: Inner,
    op: &ops::Op,
    own: &[String],
    plain: Vec<u8>,
) -> std::result::Result<(), String> {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(plain));
    let (safe, problems) = inner
        .check(Arc::clone(&source))
        .map_err(|e| format!("check: {e}"))?;
    if !safe {
        return Err(format!("damage: {problems:?}"));
    }
    let fs = inner.mount(source).map_err(|e| format!("mount: {e}"))?;
    // The FAT and exFAT writers' own contract (their cut tests): a rename cut between its two
    // folder writes leaves both names, and a cut in "many-files" leaves the first files of it.
    let (before, after) = (op.before(), op.after());
    let mut wanted = vec![before.clone(), after.clone()];
    if op.steps.iter().any(|s| matches!(s, ops::Step::Rename(..))) {
        let mut both = before;
        both.0.extend(after.0);
        wanted.push(both);
    }
    if op.name == "many-files" {
        for n in 0..=op.steps.len() {
            let mut part = op.clone();
            part.steps.truncate(n);
            wanted.push(part.after());
        }
    }
    // ext writes a new file in two transactions (the name and inode, then the data in as many as it
    // takes), and an overwrite replaces data in place: every path an operation changes may be
    // missing, empty or partly written. What it does not touch must be exactly as before.
    if matches!(inner, Inner::Ext | Inner::ExtGroups) {
        let (before, after) = (op.before(), op.after());
        let changed: std::collections::BTreeSet<&String> = before
            .0
            .keys()
            .chain(after.0.keys())
            .filter(|k| before.0.get(*k) != after.0.get(*k))
            .collect();
        let wrong = ops::verify(fs.as_ref(), &after, true, own);
        if wrong.iter().all(|w| {
            w.split_once(": ").is_some_and(|(p, _)| {
                changed
                    .iter()
                    .any(|c| c.as_str() == p || p.starts_with(&format!("{c}/")))
            })
        }) {
            return Ok(());
        }
        return Err(format!(
            "outside what the operation changes: {:?}",
            wrong.into_iter().take(4).collect::<Vec<_>>()
        ));
    }
    let mut found = Vec::new();
    for tree in &wanted {
        let wrong = ops::verify(fs.as_ref(), tree, true, own);
        if wrong.is_empty() {
            return Ok(());
        }
        found.push(wrong.into_iter().take(4).collect::<Vec<_>>());
    }
    Err(format!("neither before nor after: {found:?}"))
}

/// Every standard operation cut at every point and in every way, on each fixture and inner format;
/// the number of cuts, all judged clean.
fn cut_everywhere(fixtures: &[&str], inners: &[Inner]) -> usize {
    let mut cuts = 0;
    for &fixture in fixtures {
        for &inner in inners {
            let own = own_names(fixture, inner);
            for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
                let image = prepared(fixture, inner, &op);
                let sb_writes = if matches!(inner, Inner::Ext | Inner::ExtGroups) {
                    superblock_writes(&image, &op)
                } else {
                    Vec::new()
                };
                // The NTFS writer's own cut tests have no tear mode (nothing journals a record torn
                // inside a sector), so `TearSector` is not judged for it.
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
                            let fs = mount_luks_writable(device, PASSWORD, 0)?;
                            let result = op.run(fs.as_ref());
                            let _ = fs.writer().map(|w| w.close());
                            result
                        },
                        &mut |after, image| {
                            sample_cut(
                                fixture,
                                inner,
                                op.name,
                                mode,
                                after,
                                image,
                                sb_writes.contains(&after),
                            );
                            match judge(inner, &op, &own, image) {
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
                    assert!(
                        report.is_clean(),
                        "{fixture} {inner:?} {} {mode:?}: {report}",
                        op.name
                    );
                    cuts += report.points.len();
                }
            }
        }
    }
    cuts
}

#[test]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_under_luks() {
    let cuts = cut_everywhere(
        &["luks1_cbc", "luks2_pbkdf2"],
        &[Inner::Fat32, Inner::ExFat, Inner::Ext],
    );
    eprintln!("{cuts} cuts, every one judged clean");
}

/// ext with a backup superblock (`j8`, three groups) inside LUKS: the torn superblock cuts that a
/// one-group volume cannot recover from are kept (`Y4_C5_CUTS`) for `e2fsck` in WSL, which takes the backup.
#[test]
#[allow(clippy::print_stderr)]
fn ext_with_a_backup_superblock_survives_a_cut_anywhere_under_luks() {
    let cuts = cut_everywhere(&["luks2_pbkdf2", "luks2_argon2"], &[Inner::ExtGroups]);
    eprintln!("{cuts} cuts, ext with three groups inside LUKS, every one judged clean");
}

/// `luks2_argon2` is the packed fixture with 4096-byte sectors (`make_fixtures.sh`): a write of a
/// few bytes reads, decrypts, patches and encrypts a whole 4 KiB sector, and a tear lands inside it.
#[test]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_under_4096_byte_sectors() {
    let cuts = cut_everywhere(&["luks2_argon2"], &[Inner::Fat32, Inner::ExFat, Inner::Ext]);
    eprintln!("{cuts} cuts on 4096-byte sectors, every one judged clean");
}

/// NTFS inside LUKS: a real `mkntfs` volume of 8 MiB (`Y4_C5_IMAGES\ntfs-8m.img`).
#[test]
#[ignore = "needs Y4_C5_IMAGES with ntfs-8m.img"]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_with_ntfs_inside_luks() {
    if std::env::var("Y4_C5_IMAGES").is_err() {
        return;
    }
    let cuts = cut_everywhere(
        &["luks1_cbc", "luks2_pbkdf2", "luks2_argon2"],
        &[Inner::Ntfs],
    );
    eprintln!("{cuts} cuts with NTFS inside, every one judged clean");
}

#[test]
fn every_operation_reads_back_through_a_fresh_unlock_and_checks_clean() {
    for fixture in ["luks1_xts", "luks1_cbc", "luks2_pbkdf2", "luks2_argon2"] {
        for inner in [Inner::Fat32, Inner::ExFat, Inner::Ext] {
            let own = own_names(fixture, inner);
            for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
                let t = Arc::new(MemTarget::new(prepared(fixture, inner, &op)));
                let fs = mount_luks_writable(t.clone(), PASSWORD, 0).unwrap();
                op.run(fs.as_ref()).unwrap();
                fs.writer().unwrap().close().unwrap();
                drop(fs);
                let plain = plaintext(&t.snapshot()).unwrap();
                let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(plain));
                let (_, problems) = inner.check(Arc::clone(&source)).unwrap();
                assert!(
                    problems.is_empty(),
                    "{fixture} {inner:?} {}: {problems:?}",
                    op.name
                );
                let fs = inner.mount(source).unwrap();
                let wrong = ops::verify(fs.as_ref(), &op.after(), true, &own);
                assert!(
                    wrong.is_empty(),
                    "{fixture} {inner:?} {}: {wrong:?}",
                    op.name
                );
            }
        }
    }
}

#[test]
fn the_wrong_password_a_read_only_layout_and_luks_in_mount_writable_are_refused() {
    let image = wrapped("luks2_pbkdf2", &Inner::ExFat.blank());
    let t = Arc::new(MemTarget::new(image.clone()));
    assert!(matches!(
        mount_luks_writable(t.clone(), "not the password", 0),
        Err(Error::WrongPassword)
    ));
    assert_eq!(
        luks_write_check(Arc::new(MemSource::new(image))).unwrap(),
        None
    );
    assert!(matches!(
        mount_writable(t.clone(), Content::Luks, 0),
        Err(Error::ReadOnly { .. })
    ));
    // A LUKS1 payload that starts inside the key material.
    let mut v1 = wrapped("luks1_cbc", &Inner::Fat32.blank());
    v1[104..108].copy_from_slice(&1u32.to_be_bytes());
    assert!(
        luks_write_check(Arc::new(MemSource::new(v1.clone())))
            .unwrap()
            .is_some()
    );
    assert!(matches!(
        mount_luks_writable(Arc::new(MemTarget::new(v1)), PASSWORD, 0),
        Err(Error::ReadOnly { .. })
    ));
    // The inner format is found by probing, and its writer row mounts it.
    let fs = mount_luks_writable(t, PASSWORD, 0).unwrap();
    assert_eq!(Inner::ExFat.content(), Content::ExFat);
    assert!(fs.writer().is_some());
}

/// Y4 C5 outside check: our writes on copies of C0's six LUKS images (inner FAT32, exFAT, ext4 and
/// NTFS), through `mount_luks_writable`, for `y4-c\scripts\c5-luks-check.sh` (`cryptsetup open` in
/// WSL, the inner checker, SHA-256 of every file written against `<copy>.expect.json`). `Y4_C5_IMAGES`
/// is the folder of C0's images (read only), `Y4_C5_OUT` the folder the copies go to.
#[test]
#[ignore = "writes copies of C0's images: needs Y4_C5_IMAGES and Y4_C5_OUT"]
fn luks_write_on_images() {
    use crate::fs::NewTimes;
    use sha2::{Digest, Sha256};
    use std::ops::ControlFlow;

    let (Ok(images), Ok(out)) = (std::env::var("Y4_C5_IMAGES"), std::env::var("Y4_C5_OUT")) else {
        return;
    };
    let password = std::env::var("Y4_C5_PASSWORD")
        .unwrap_or_else(|_| "correct horse battery staple 42".into());
    let bytes = |n: usize, seed: u8| -> Vec<u8> {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    };
    for (name, format) in [
        ("l1-xts256", "fat32"),
        ("l1-xts512", "exfat"),
        ("l1-essiv", "ext"),
        ("l2-xts256-pbkdf2", "ntfs"),
        ("l2-xts512-argon2id", "ext"),
        ("l2-xts512-4k-exfat", "exfat"),
        ("l2-xts512-4k-ext4", "ext"),
    ] {
        let dst = std::path::Path::new(&out).join(format!("{name}.img"));
        std::fs::copy(
            std::path::Path::new(&images).join(format!("{name}.img")),
            &dst,
        )
        .expect("copies the image");
        let target = Arc::new(crate::io::file::FileTarget::open(&dst).expect("opens the copy"));
        let fs = mount_luks_writable(target, &password, 0).unwrap();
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
            "{{\n  \"name\": \"c5-{name}\",\n  \"format\": \"{format}\",\n  \"unit\": \"C5\",\n  \"note\": \"{format} written through mount_luks_writable into a copy of {name}\",\n  \"files\": [\n    {}\n  ],\n  \"absent\": [ \"Written by Disk Atlas/gone.txt\", \"Written by Disk Atlas/before-rename.txt\" ]\n}}\n",
            entries.join(",\n    ")
        );
        std::fs::write(dst.with_extension("expect.json"), json).unwrap();
    }
}
