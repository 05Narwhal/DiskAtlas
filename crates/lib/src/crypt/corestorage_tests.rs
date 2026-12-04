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

//! Core Storage tests that need the engine: the probe, the mounter and the
//! HFS+ reader on a logical volume. The format tests are in the
//! `atlas-corestorage` library. The sample volumes are the published dfvfs
//! ones under `X:\disk-atlas-testing\y4-c\` and are never committed.

use std::path::Path;
use std::sync::Arc;

use crate::error::Error;
use crate::fs::probe::{self, ContainerVolume, Content, LockedVolume, Mount, VolumeState};
use crate::fs::{DirBatch, DirProgress, FileSystem};
use crate::io::block::BlockSource;
use crate::io::file::FileSource;

const FILE_VAULT: &str = "X:/disk-atlas-testing/y4-c/images/corestorage/fvde-pv.raw";
const PLAIN: &str =
    "X:/disk-atlas-testing/y4-c/samples/dfvfs-cs_single_volume/cs_single_volume.raw";

fn volumes(path: &str) -> Vec<ContainerVolume> {
    let source: Arc<dyn BlockSource> = Arc::new(FileSource::open(Path::new(path)).unwrap());
    let content = probe::probe(&*source).unwrap();
    assert_eq!(content, Content::CoreStorage);
    let Some(Mount::Container(volumes)) = probe::mount(source, content).unwrap() else {
        panic!("expected a container");
    };
    volumes
}

fn root_names(fs: &dyn FileSystem) -> Vec<String> {
    let mut stream = fs.read_dir(fs.root()).unwrap();
    let mut batch = DirBatch::with_capacity(64, 1024);
    let mut names = Vec::new();
    loop {
        batch.clear();
        let progress = stream.next_batch(&mut batch, 64).unwrap();
        names.extend(batch.iter().map(|e| e.name.to_string()));
        if matches!(progress, DirProgress::Done) {
            return names;
        }
    }
}

#[test]
#[ignore = "needs the FileVault 2 sample"]
fn file_vault_volume_unlocks_to_hfs_plus() {
    let mut volumes = volumes(FILE_VAULT);
    assert_eq!(volumes.len(), 1);
    let ContainerVolume { name, state, .. } = volumes.remove(0);
    assert_eq!(name, "TestLV");
    let VolumeState::Locked(volume) = state else {
        panic!("expected a locked volume");
    };
    let locked: Arc<dyn LockedVolume> = volume;
    assert!(matches!(locked.unlock("nope"), Err(Error::WrongPassword)));
    let fs = locked.unlock("fvde-TEST").unwrap();
    assert_eq!(fs.info().format, Some("HFS+"));
    let names = root_names(&*fs);
    assert!(!names.is_empty(), "{names:?}");
}

#[test]
#[ignore = "needs the unencrypted Core Storage sample"]
fn plain_volume_mounts_at_once() {
    let mut volumes = volumes(PLAIN);
    assert_eq!(volumes.len(), 1);
    let ContainerVolume { name, state, .. } = volumes.remove(0);
    assert_eq!(name, "test_logical_volume");
    let VolumeState::Ready(fs) = state else {
        panic!("expected a ready volume");
    };
    assert_eq!(fs.info().format, Some("HFS+"));
    assert!(!root_names(&*fs).is_empty());
}
