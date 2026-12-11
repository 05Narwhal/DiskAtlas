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

const MODES: [CutMode; 3] = [CutMode::Fail, CutMode::DropSilently, CutMode::TearSector];

#[derive(Clone, Copy, Debug)]
enum Inner {
    Fat32,
    ExFat,
}

impl Inner {
    fn blank(self) -> Vec<u8> {
        match self {
            Self::Fat32 => atlas_fat::test_volume::standard(atlas_fat::boot::FatKind::Fat32).image,
            Self::ExFat => atlas_exfat::test_volume::blank(4096, 2048),
        }
    }

    fn content(self) -> Content {
        match self {
            Self::Fat32 => Content::Fat,
            Self::ExFat => Content::ExFat,
        }
    }

    fn check(self, source: Arc<dyn BlockSource>) -> Result<CheckReport> {
        match self {
            Self::Fat32 => atlas_fat::write::check(source),
            Self::ExFat => atlas_exfat::write::check(source),
        }
    }

    fn mount(self, source: Arc<dyn BlockSource>) -> Result<Arc<dyn FileSystem>> {
        Ok(match self {
            Self::Fat32 => Arc::new(atlas_fat::mount(source)?),
            Self::ExFat => Arc::new(atlas_exfat::mount(source)?),
        })
    }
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
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(plaintext(image)?));
    let report = inner
        .check(Arc::clone(&source))
        .map_err(|e| format!("check: {e}"))?;
    if !report.is_crash_safe() {
        return Err(format!("damage: {:?}", report.problems));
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

#[test]
#[allow(clippy::print_stderr)]
fn the_standard_operations_survive_a_cut_anywhere_under_luks() {
    let mut cuts = 0;
    for fixture in ["luks1_cbc", "luks2_pbkdf2"] {
        for inner in [Inner::Fat32, Inner::ExFat] {
            let own = own_names(fixture, inner);
            for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
                let image = prepared(fixture, inner, &op);
                for mode in MODES {
                    let report = run_crash_cuts(
                        mode,
                        &mut || image.clone(),
                        &mut |device: Arc<dyn BlockTarget>| {
                            let fs = mount_luks_writable(device, PASSWORD, 0)?;
                            let result = op.run(fs.as_ref());
                            let _ = fs.writer().map(|w| w.close());
                            result
                        },
                        &mut |_, image| judge(inner, &op, &own, image),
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
    eprintln!("{cuts} cuts, every one judged clean");
}

#[test]
fn every_operation_reads_back_through_a_fresh_unlock_and_checks_clean() {
    for fixture in ["luks1_xts", "luks1_cbc", "luks2_pbkdf2", "luks2_argon2"] {
        for inner in [Inner::Fat32, Inner::ExFat] {
            let own = own_names(fixture, inner);
            for op in ops::standard(4096).into_iter().filter(|op| !op.heavy) {
                let t = Arc::new(MemTarget::new(prepared(fixture, inner, &op)));
                let fs = mount_luks_writable(t.clone(), PASSWORD, 0).unwrap();
                op.run(fs.as_ref()).unwrap();
                fs.writer().unwrap().close().unwrap();
                drop(fs);
                let plain = plaintext(&t.snapshot()).unwrap();
                let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(plain));
                let report = inner.check(Arc::clone(&source)).unwrap();
                assert!(
                    report.problems.is_empty(),
                    "{fixture} {inner:?} {}: {:?}",
                    op.name,
                    report.problems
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
