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

//! Fuzzes unlocking a VeraCrypt or TrueCrypt volume, reading it, writing it and protecting a hidden volume (Y4 C5).
//!
//! Two inputs in one: the whole input as a volume (it is noise, so only the refusals run), and a volume built from
//! the input with a header the fuzzer controls (`atlas_veracrypt::test_util`: magic and CRCs made right, so the
//! header checks and the data-area checks are reached). A volume that unlocks is read at a few offsets, written
//! on a copy (every write that succeeded must read back through a fresh unlock, the header regions must be byte
//! for byte as they were, a refused write must change nothing) and unlocked again with itself as the hidden
//! volume. Errors are fine; a panic, a hang or a huge allocation is the bug.

#![no_main]

use std::sync::Arc;

use disk_atlas_lib::crypt::veracrypt::raw::{Credentials, Family, Options, open, open_writable};
use disk_atlas_lib::crypt::veracrypt::test_util::{PASSWORD, system_volume, truecrypt_volume};
use disk_atlas_lib::io::block::{BlockSource, BlockTarget, MemSource, MemTarget};
use libfuzzer_sys::fuzz_target;

const OPTIONS: Options = Options {
    family: Some(Family::TrueCrypt),
    system: false,
    backup: true,
    max_iterations: 20_000,
};

/// A system-encryption drive: the header at sector 62 of the host, VeraCrypt family, the iteration rule of system volumes.
const SYSTEM: Options = Options {
    family: None,
    system: true,
    backup: false,
    max_iterations: 20_000,
};

fn creds() -> Credentials<'static> {
    Credentials {
        password: PASSWORD,
        pim: 0,
        keyfiles: &[],
    }
}

fuzz_target!(|data: &[u8]| {
    // 1. The input as a volume.
    if let Ok(v) = open(Arc::new(MemSource::new(data))) {
        let _ = v.unlock_source(&creds(), &OPTIONS);
    }
    // 1b. The input as a system-encrypted drive (its header place is inside the first 32 KiB).
    if let Ok(v) = open(Arc::new(MemSource::new(data))) {
        let _ = v.unlock_source(&creds(), &SYSTEM);
    }
    // 2. A volume with the input's header: salt 64 bytes, body 448, the rest the data; flags in the first byte.
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let (salt, rest) = rest.split_at(rest.len().min(64));
    let (body, payload) = rest.split_at(rest.len().min(448));
    // 2b. The same bytes as the header of a system-encryption drive (PIM 1: cheap to derive): whatever it names,
    // writes through the device never reach the header sector or anything before it.
    {
        let drive = system_volume(salt, body, (2 << 20) + usize::from(flags >> 1) * 4096, flags & 1 == 1);
        let target = Arc::new(MemTarget::new(drive.clone()));
        let sys_creds = Credentials { password: PASSWORD, pim: 1, keyfiles: &[] };
        if let Ok(volume) = open_writable(Arc::clone(&target) as Arc<dyn BlockTarget>)
            && let Ok(plain) = volume.unlock_target(&sys_creds, &SYSTEM)
        {
            let len = plain.len();
            let mut buf = vec![0u8; 4096];
            let _ = plain.read_at(0, &mut buf[..len.min(4096) as usize]);
            for offset in [0, 1, 511, len / 2, len.saturating_sub(7)] {
                let _ = plain.write_at(offset, &[0xA5; 700]);
            }
            let after = target.snapshot();
            let guard = disk_atlas_lib::crypt::veracrypt::raw::SYSTEM_HEADER_AT as usize + 512;
            assert_eq!(after[..guard], drive[..guard], "a system drive's header track changed");
        }
    }
    let size = 262_144 + usize::from(flags >> 1) * 4096;
    let image = truecrypt_volume(salt, body, payload, size, flags & 1 == 1);
    let target = Arc::new(MemTarget::new(image.clone()));
    let Ok(volume) = open_writable(Arc::clone(&target) as Arc<dyn BlockTarget>) else {
        return;
    };
    let Ok(plain) = volume.unlock_target(&creds(), &OPTIONS) else {
        return;
    };
    let len = plain.len();
    let mut buf = vec![0u8; 8192];
    for offset in [0, 1, 511, 4095, len / 2, len.saturating_sub(100), len] {
        let take = (len.saturating_sub(offset)).min(buf.len() as u64) as usize;
        let _ = plain.read_at(offset, &mut buf[..take]);
    }
    let _ = plain.read_at(u64::MAX, &mut buf[..1]);
    let mut state = data.iter().fold(1u64, |h, &b| h.wrapping_mul(31).wrapping_add(u64::from(b))) | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut done: Vec<(u64, Vec<u8>)> = Vec::new();
    for round in 0..6u64 {
        let offset = match round {
            0 => 0,
            1 => 511,
            2 => 4095,
            _ => next() % len.max(1),
        };
        let bytes: Vec<u8> = (0..(next() % 9000) as usize).map(|i| (i as u8).wrapping_add(round as u8)).collect();
        let before = target.snapshot();
        match plain.write_at(offset, &bytes) {
            Ok(()) => done.push((offset, bytes)),
            Err(_) => assert_eq!(before, target.snapshot(), "a refused write changed the volume"),
        }
    }
    let after = target.snapshot();
    assert_eq!(after[..131_072], image[..131_072], "the header region changed");
    assert_eq!(after[after.len() - 131_072..], image[image.len() - 131_072..], "the backup header region changed");
    let Ok(fresh) = open(Arc::new(MemSource::new(after)))
        .and_then(|v| v.unlock_source(&creds(), &OPTIONS))
    else {
        panic!("a written volume does not unlock");
    };
    let mut model = std::collections::BTreeMap::new();
    for (offset, bytes) in &done {
        for (i, b) in bytes.iter().enumerate() {
            model.insert(offset + i as u64, *b);
        }
    }
    for (&at, &b) in model.iter().take(20_000) {
        let mut one = [0u8; 1];
        fresh.read_at(at, &mut one).expect("reads back");
        assert_eq!(one[0], b, "byte {at} reads back wrong");
    }
    // The same volume as its own hidden volume: either refused or a protected range inside the data area.
    let _ = volume.unlock_target_protecting(&creds(), &creds(), &OPTIONS);
});
