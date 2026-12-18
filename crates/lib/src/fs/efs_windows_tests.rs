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

//! The Windows certificate store as the key source, against the Windows-made EFS volume
//! (`Y5_N2B_EFS=<folder>`, see `atlas-ntfs`'s `efs_measure`). The test needs the test
//! certificate in the user's store: `tools`-side script `efs-import.ps1` puts it there and
//! takes it out again.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use super::efs::{self, Keyring, granted, keyring};
use crate::fs::{FileSystem, Stream};
use atlas_fs_core::io::block::{BlockSource, Slice};
use atlas_fs_core::io::file::FileSource;

fn volume(dir: &Path) -> atlas_ntfs::Ntfs {
    let file: Arc<dyn BlockSource> = Arc::new(FileSource::open(&dir.join("efs.vhd")).unwrap());
    let mut head = vec![0u8; 1 << 20];
    file.read_at(0, &mut head).unwrap();
    let at = (0..head.len() / 512)
        .map(|i| i * 512)
        .find(|&o| head.get(o + 3..o + 11) == Some(b"NTFS    "))
        .unwrap();
    let sectors = u64::from_le_bytes(head[at + 0x28..at + 0x30].try_into().unwrap());
    let part: Arc<dyn BlockSource> =
        Arc::new(Slice::new(file, at as u64, (sectors + 1) * 512).unwrap());
    let fs = atlas_ntfs::mount(part).unwrap();
    efs::attach(&fs);
    fs
}

fn sha(b: &[u8]) -> String {
    atlas_ntfs::efs::hex(&Sha256::digest(b))
}

#[test]
#[ignore = "needs the Windows-made EFS volume and its certificate in the user's store: set Y5_N2B_EFS"]
fn the_windows_store_unwraps_the_key_only_inside_a_grant() {
    let Ok(dir) = std::env::var("Y5_N2B_EFS") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let fs = volume(&dir);
    let node = fs.lookup(fs.root(), "big.bin").unwrap().unwrap();
    // Nothing offered yet: no key. Offered but not granted: refused, whatever the key.
    keyring().clear();
    let e = granted(true, || fs.open(node, Stream::Data)).err().unwrap();
    assert!(atlas_ntfs::efs::is_key_error(&e), "{e}");
    keyring().add_windows_store().unwrap();
    assert!(keyring().add_windows_store().is_ok() && keyring().sources().len() == 1);
    let e = fs.open(node, Stream::Data).err().unwrap();
    assert!(
        atlas_ntfs::efs::is_key_error(&e) && e.to_string().contains("not read without"),
        "{e}"
    );
    // Granted: the key is unwrapped by Windows and the content matches Windows' hash.
    let src = granted(true, || fs.open(node, Stream::Data)).unwrap();
    let mut all = vec![0u8; src.len() as usize];
    src.read_at(0, &mut all).unwrap();
    let want = std::fs::read_to_string(dir.join("efs.manifest.tsv"))
        .unwrap()
        .lines()
        .find(|l| l.starts_with("big.bin\t"))
        .map(|l| l.split('\t').nth(3).unwrap().to_lowercase())
        .unwrap();
    assert_eq!(sha(&all), want);
    keyring().clear();
    let _ = Keyring::default();
}
