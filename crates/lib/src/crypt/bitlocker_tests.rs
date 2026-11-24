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

//! BitLocker tests that need the engine: the probe, the mounter and the NTFS
//! reader. The format tests are in the `atlas-bitlocker` library.

use std::sync::Arc;

use atlas_bitlocker::bitlocker::{self, BitLocker, Limits};
use atlas_bitlocker::bitlocker_image::{self as img, META_OFFSETS, PASSWORD, Spec};

use crate::error::Error;
use crate::fs::probe::{self, ContainerVolume, Content, Mount, VolumeState};
use crate::io::block::{BlockSource, MemSource};

type Source = Arc<dyn BlockSource>;

const FAST: Limits = Limits { stretch_rounds: 16 };

fn mem(bytes: Vec<u8>) -> Source {
    Arc::new(MemSource::new(bytes))
}

fn volume(spec: &Spec) -> BitLocker {
    bitlocker::open_with_limits(mem(img::build(spec).image), FAST).unwrap()
}

#[test]
fn probe_names_the_volume_bitlocker_and_mount_gives_one_locked_volume() {
    let built = img::build(&Spec::new(img::METHOD_XTS128));
    let source = mem(built.image);
    let content = probe::probe(&*source).unwrap();
    assert_eq!(content, Content::BitLocker);
    assert_eq!(content.format_name(), "BitLocker");
    let Some(Mount::Container(mut volumes)) = probe::mount(source, content).unwrap() else {
        panic!("expected a container");
    };
    assert_eq!(volumes.len(), 1);
    let ContainerVolume { name, state, .. } = volumes.remove(0);
    assert_eq!(name, "");
    assert!(matches!(state, VolumeState::Locked(_)));
}

#[test]
fn a_header_that_cannot_be_used_is_a_failed_volume() {
    let mut image = img::build(&Spec::new(img::METHOD_XTS128)).image;
    for o in META_OFFSETS {
        image[o] = 0;
    }
    let source = mem(image);
    assert_eq!(probe::probe(&*source).unwrap(), Content::BitLocker);
    let Some(Mount::Container(volumes)) = probe::mount(source, Content::BitLocker).unwrap() else {
        panic!("expected a container");
    };
    assert!(matches!(volumes[0].state, VolumeState::Failed(_)));
}

#[test]
fn probe_names_the_to_go_header_and_the_relocated_first_sector() {
    // A To Go header (GUID at 424) is still BitLocker to the probe.
    let built = img::build(&Spec::new(img::METHOD_XTS128));
    let mut image = built.image;
    let boot = image[..512].to_vec();
    image[3..11].copy_from_slice(b"MSWIN4.1");
    image[160..176].fill(0);
    image[176..200].fill(0);
    image[424..464].copy_from_slice(&boot[160..200]);
    assert_eq!(probe::probe(&*mem(image)).unwrap(), Content::BitLocker);
    // The unlocked volume starts with the moved boot sector, which the probe sees as NTFS.
    let source = volume(&Spec::new(img::METHOD_XTS128))
        .unlock_source(PASSWORD)
        .unwrap();
    assert_eq!(probe::probe(&*source).unwrap(), Content::Ntfs);
}

#[test]
fn unlock_goes_through_the_probe_and_the_ntfs_reader() {
    // Through the probe the volume opens with the real stretch, so the image is built with it.
    let mut spec = Spec::new(img::METHOD_XTS128);
    spec.rounds = bitlocker::STRETCH_ROUNDS;
    let source = mem(img::build(&spec).image);
    let content = probe::probe(&*source).unwrap();
    let Some(Mount::Container(mut volumes)) = probe::mount(source, content).unwrap() else {
        panic!("expected a container");
    };
    let VolumeState::Locked(locked) = volumes.remove(0).state else {
        panic!("expected a locked volume");
    };
    assert!(locked.hint().is_none());
    // The probe sees NTFS and mounts it. The fixture is a boot-sector
    // lookalike with a pattern after it, so the NTFS reader rejects it as
    // damaged (a real volume is checked with the image from
    // `tools\make-bitlocker-test-vhd.ps1`).
    match locked.unlock(PASSWORD) {
        Err(Error::Unsupported(message)) => panic!("NTFS has a reader now: {message}"),
        Err(Error::WrongPassword) => panic!("the password is right"),
        Err(_) => {}
        Ok(_) => panic!("a pattern is not an NTFS volume"),
    }
    assert!(matches!(
        locked.unlock("wrong").err(),
        Some(Error::WrongPassword)
    ));
}
