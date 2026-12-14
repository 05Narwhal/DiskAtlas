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

//! LUKS tests that need the engine: the probe, the mounter and the `ext`
//! reader. The format tests are in the `atlas-luks` library.

use std::sync::Arc;

use atlas_luks::luks;
use atlas_luks::test_image::{HELLO, NAMES, PASSWORD, load};

use crate::error::Error;
use crate::fs::probe::{self, ContainerVolume, Content, LockedVolume, Mount, VolumeState};
use crate::fs::{FileSystem, Stream};
use crate::io::block::{BlockSource, MemSource};

fn mem(bytes: Vec<u8>) -> Arc<dyn BlockSource> {
    Arc::new(MemSource::new(bytes))
}

fn image(name: &str) -> Arc<dyn BlockSource> {
    mem(load(name).to_vec())
}

fn read_file(fs: &dyn FileSystem, path: &str) -> Vec<u8> {
    let mut node = fs.root();
    for part in path.split('/') {
        node = fs
            .lookup(node, part)
            .unwrap()
            .unwrap_or_else(|| panic!("{path}: no {part}"));
    }
    let file = fs.open(node, Stream::Data).unwrap();
    let mut buf = vec![0u8; usize::try_from(file.len()).unwrap()];
    file.read_at(0, &mut buf).unwrap();
    buf
}

fn locked(source: Arc<dyn BlockSource>) -> Arc<dyn LockedVolume> {
    let content = probe::probe(&*source).unwrap();
    assert_eq!(content, Content::Luks);
    let Some(Mount::Container(mut volumes)) = probe::mount(source, content).unwrap() else {
        panic!("expected a container");
    };
    assert_eq!(volumes.len(), 1);
    let ContainerVolume { name, state, .. } = volumes.remove(0);
    assert_eq!(name, "");
    match state {
        VolumeState::Locked(volume) => volume,
        VolumeState::Failed(e) => panic!("failed: {e}"),
        _ => panic!("expected a locked volume"),
    }
}

#[test]
fn every_fixture_unlocks_and_reads() {
    for name in NAMES {
        let volume = locked(image(name));
        assert_eq!(volume.hint(), None);
        let fs = volume
            .unlock(PASSWORD)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(fs.info().format, Some("ext"), "{name}");
        assert_eq!(read_file(&*fs, "hello.txt"), HELLO, "{name}");
        assert_eq!(
            read_file(&*fs, "sub/nested.txt"),
            b"nested file\n",
            "{name}"
        );
    }
}

#[test]
fn the_locked_volume_reports_the_cipher_of_its_header() {
    for name in NAMES {
        let volume = locked(image(name));
        let cipher = volume
            .cipher()
            .unwrap_or_else(|| panic!("{name}: no cipher"));
        assert!(cipher.starts_with("aes-"), "{name}: {cipher}");
    }
}

#[test]
fn a_wrong_password_is_wrong_password() {
    for name in NAMES {
        let volume = locked(image(name));
        for password in ["atlas-tes", "Atlas-test", "", "atlas-test "] {
            let Err(e) = volume.unlock(password) else {
                panic!("{name}: {password:?} unlocked");
            };
            assert!(matches!(e, Error::WrongPassword), "{name}: {e}");
        }
    }
}

#[test]
fn probe_names_luks_and_the_volume_inside() {
    for name in NAMES {
        let source = image(name);
        assert_eq!(probe::probe(&*source).unwrap(), Content::Luks);
        assert_eq!(Content::Luks.format_name(), "LUKS");
        let luks = luks::open(source).unwrap();
        let plain = luks.unlock_source(PASSWORD).unwrap();
        assert_eq!(probe::probe(&*plain).unwrap(), Content::Ext, "{name}");
    }
}

#[test]
fn truncated_headers_fail_cleanly_through_the_registry() {
    for name in NAMES {
        let full = load(name);
        for cut in [
            0usize, 1, 5, 6, 7, 8, 100, 591, 592, 593, 4095, 4096, 4097, 16383, 16384, 20000,
            100_000,
        ] {
            let Some(part) = full.get(..cut) else {
                continue;
            };
            // A damaged header is a volume that failed, not an error.
            let head = &part[..part.len().min(probe::PROBE_BYTES)];
            if probe::probe_bytes(head, part.len() as u64) == Content::Luks {
                let Some(Mount::Container(v)) =
                    probe::mount(mem(part.to_vec()), Content::Luks).unwrap()
                else {
                    panic!()
                };
                assert_eq!(v.len(), 1);
            }
        }
    }
}
