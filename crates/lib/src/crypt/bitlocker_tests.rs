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

// ------------------------------------------------------------------- writing

use crate::fs::writable::unlock_bitlocker_writable_with_limits;
use crate::io::block::MemTarget;

#[test]
fn a_bitlocker_volume_unlocks_writable_and_its_writes_read_back() {
    for method in [img::METHOD_XTS128, img::METHOD_CBC256] {
        let built = img::build(&Spec::new(method));
        let mem = Arc::new(MemTarget::new(built.image));
        let unlocked = unlock_bitlocker_writable_with_limits(mem.clone(), PASSWORD, FAST).unwrap();
        assert!(unlocked.reserved.len() >= 3);
        unlocked.target.write_at(100, b"written").unwrap();
        // A second, independent reader over the bytes on the medium.
        let again = bitlocker::open_with_limits(mem_source(mem.snapshot()), FAST)
            .unwrap()
            .unlock_source(PASSWORD)
            .unwrap();
        let mut got = [0u8; 7];
        again.read_at(100, &mut got).unwrap();
        assert_eq!(&got, b"written");
        // A write into BitLocker's own space is refused.
        let first = unlocked.reserved[0].start;
        assert!(matches!(
            unlocked.target.write_at(first, &[0]).unwrap_err(),
            Error::ReadOnly { .. }
        ));
    }
}

#[test]
fn a_partly_encrypted_or_wrongly_unlocked_volume_gets_no_writable_target() {
    let mut spec = Spec::new(img::METHOD_XTS128);
    spec.encrypted_len = 65_536;
    let mem = Arc::new(MemTarget::new(img::build(&spec).image));
    assert!(matches!(
        unlock_bitlocker_writable_with_limits(mem, PASSWORD, FAST)
            .err()
            .unwrap(),
        Error::ReadOnly { .. }
    ));
    let mem = Arc::new(MemTarget::new(
        img::build(&Spec::new(img::METHOD_XTS128)).image,
    ));
    assert!(matches!(
        unlock_bitlocker_writable_with_limits(mem, "wrong", FAST)
            .err()
            .unwrap(),
        Error::WrongPassword
    ));
}

fn mem_source(bytes: Vec<u8>) -> Source {
    mem(bytes)
}

/// The whole chain on volumes Windows made (Y3 F4): unlock writable, mount the
/// NTFS inside over the target, pass the writer's preflight, find BitLocker's
/// reserved space marked used. `Y3_F4_VHDS` (a `;` list of fixed VHDs with a
/// GPT) and `Y3_F4_PASSWORD`. Works on copies in memory; nothing on disk is
/// written.
#[test]
#[ignore = "needs Windows-made BitLocker VHDs: set Y3_F4_VHDS and Y3_F4_PASSWORD"]
fn windows_bitlocker_volumes_unlock_writable_mount_ntfs_and_pass_its_checks() {
    use crate::fs::ntfs;
    let Ok(list) = std::env::var("Y3_F4_VHDS") else {
        return;
    };
    let password = std::env::var("Y3_F4_PASSWORD").expect("Y3_F4_PASSWORD");
    for path in list.split(';').filter(|p| !p.is_empty()) {
        let disk = std::fs::read(path).expect("reads the VHD");
        let at = (0..disk.len().min(64 << 20) / 512)
            .map(|i| i * 512)
            .find(|&o| disk.get(o + 3..o + 11) == Some(b"-FVE-FS-"))
            .expect("a BitLocker boot sector");
        // The GPT entry that starts there gives the length.
        let gpt = &disk[512..1024];
        let entries = u64::from_le_bytes(gpt[72..80].try_into().unwrap()) as usize * 512;
        let size = u32::from_le_bytes(gpt[84..88].try_into().unwrap()) as usize;
        let len = (0..u32::from_le_bytes(gpt[80..84].try_into().unwrap()) as usize)
            .find_map(|i| {
                let e = &disk[entries + i * size..entries + (i + 1) * size];
                let first = u64::from_le_bytes(e[32..40].try_into().unwrap()) as usize;
                let last = u64::from_le_bytes(e[40..48].try_into().unwrap()) as usize;
                (first * 512 == at).then(|| (last - first + 1) * 512)
            })
            .expect("its GPT entry");
        let mem = Arc::new(MemTarget::new(disk[at..at + len].to_vec()));
        let unlocked =
            crate::fs::writable::unlock_bitlocker_writable(mem.clone(), &password).unwrap();
        let source: Source = unlocked.target.clone();
        assert_eq!(probe::probe(&*source).unwrap(), Content::Ntfs, "{path}");
        let fs = ntfs::mount(source).unwrap();
        // The plain preflight refuses BitLocker's 0x57 backup sector; the
        // under-BitLocker one (with the reserved-space check) accepts it.
        assert!(fs.check_writable().is_err(), "{path}");
        fs.check_writable_under_bitlocker(&unlocked.reserved)
            .unwrap_or_else(|e| panic!("{path}: under BitLocker: {e}"));
        // The mount and the checks wrote nothing.
        assert!(mem.snapshot() == disk[at..at + len], "{path}");
    }
}

/// Y3 N3: writes into copies of the Windows-made BitLocker bases through the
/// encrypting target and the NTFS writer, and queues them for chkdsk with
/// `Unlock-BitLocker`: `Y3_N3_BASES`, `Y3_N3_QUEUE` and `Y3_N3_PASSWORD`.
#[test]
#[ignore = "needs the Windows-made BitLocker bases: set Y3_N3_BASES, Y3_N3_QUEUE, Y3_N3_PASSWORD"]
fn write_ntfs_through_bitlocker_into_copies_of_windows_bases() {
    use std::ops::ControlFlow;

    use crate::fs::NewTimes;
    use crate::io::block::WritableSlice;
    let (Ok(bases), Ok(queue), Ok(password)) = (
        std::env::var("Y3_N3_BASES"),
        std::env::var("Y3_N3_QUEUE"),
        std::env::var("Y3_N3_PASSWORD"),
    ) else {
        return;
    };
    for base in ["bitlocker-aes128", "bitlocker-xtsaes256"] {
        let src = std::path::Path::new(&bases).join(format!("{base}.vhd"));
        let dst = std::path::Path::new(&queue).join(format!("n3-{base}.vhd"));
        std::fs::copy(&src, &dst).expect("copies the base");
        let disk = std::fs::read(&dst).expect("reads");
        let at = (0..disk.len().min(64 << 20) / 512)
            .map(|i| i * 512)
            .find(|&o| disk.get(o + 3..o + 11) == Some(b"-FVE-FS-"))
            .expect("a BitLocker boot sector");
        let gpt = &disk[512..1024];
        let entries = u64::from_le_bytes(gpt[72..80].try_into().unwrap()) as usize * 512;
        let size = u32::from_le_bytes(gpt[84..88].try_into().unwrap()) as usize;
        let len = (0..u32::from_le_bytes(gpt[80..84].try_into().unwrap()) as usize)
            .find_map(|i| {
                let e = &disk[entries + i * size..entries + (i + 1) * size];
                let first = u64::from_le_bytes(e[32..40].try_into().unwrap()) as usize;
                let last = u64::from_le_bytes(e[40..48].try_into().unwrap()) as usize;
                (first * 512 == at).then(|| (last - first + 1) * 512)
            })
            .expect("its GPT entry");
        drop(disk);
        let whole = Arc::new(crate::io::file::FileTarget::open(&dst).expect("opens"));
        let part = Arc::new(WritableSlice::new(whole, at as u64, len as u64).expect("slice"));
        let unlocked = crate::fs::writable::unlock_bitlocker_writable(part, &password).unwrap();
        let fs = crate::fs::writable::mount_bitlocker_writable(unlocked).unwrap();
        let w = fs.writer().expect("a writer");
        let dir = w
            .create_dir(fs.root(), "Written by Disk Atlas", &NewTimes::default())
            .unwrap();
        let mut files = Vec::new();
        for (name, n, seed) in [("note.txt", 30usize, 1u8), ("data.bin", 700_000, 2)] {
            let bytes: Vec<u8> = (0..n)
                .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
                .collect();
            w.create_file(
                dir,
                name,
                &mut &bytes[..],
                n as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
            files.push((format!("Written by Disk Atlas/{name}"), bytes));
        }
        w.close().unwrap();
        let entries: Vec<String> = files
            .iter()
            .map(|(p, b)| {
                use sha2::{Digest, Sha256};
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
            "{{\n  \"name\": \"n3-{base}\",\n  \"unit\": \"N3\",\n  \"note\": \"NTFS written through atlas-bitlocker's BitLockerTarget into a copy of {base}\",\n  \"password\": \"{password}\",\n  \"files\": [\n    {}\n  ]\n}}\n",
            entries.join(",\n    ")
        );
        std::fs::write(dst.with_extension("expect.json"), json).unwrap();
    }
}

/// Y4 F4 measurement: a Windows-made BitLocker To Go VHD (MBR, one partition). Unlocks it writable
/// on a copy in memory, prints what BitLocker keeps (the reserved ranges) and the inner format, and
/// with `Y4_F4_DUMP` writes the decrypted volume there, for looking at how Windows marks the reserved
/// space in the file system inside. `Y4_F4_VHD` and `Y4_F4_PASSWORD`; nothing on disk is written.
#[test]
#[ignore = "needs a Windows-made BitLocker To Go VHD: set Y4_F4_VHD and Y4_F4_PASSWORD"]
#[allow(clippy::print_stdout)]
fn windows_bitlocker_to_go_layout() {
    let Ok(path) = std::env::var("Y4_F4_VHD") else {
        return;
    };
    let password = std::env::var("Y4_F4_PASSWORD").expect("Y4_F4_PASSWORD");
    let disk = std::fs::read(&path).expect("reads the VHD");
    let entry = &disk[446..462];
    let first = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize * 512;
    let sectors = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize * 512;
    let mem = Arc::new(MemTarget::new(disk[first..first + sectors].to_vec()));
    println!(
        "boot sector: oem {:?}, partition at {first}, {sectors} bytes",
        String::from_utf8_lossy(&disk[first + 3..first + 11])
    );
    let unlocked = crate::fs::writable::unlock_bitlocker_writable(mem.clone(), &password).unwrap();
    println!("reserved ranges: {:?}", unlocked.reserved);
    let source: Source = unlocked.target.clone();
    println!("inner: {:?}", probe::probe(&*source));
    if let Ok(out) = std::env::var("Y4_F4_DUMP") {
        let mut all = vec![0; usize::try_from(source.len()).unwrap()];
        source.read_at(0, &mut all).unwrap();
        std::fs::write(out, all).unwrap();
    }
    // The file system inside mounts for writing with BitLocker's ranges kept out of its allocator, and
    // its own check, told about them, finds nothing lost.
    let content = probe::probe(&*source).unwrap();
    let fs = crate::fs::writable::mount_bitlocker_writable_as(unlocked, content, 3600).unwrap();
    let report = fs.writer().unwrap().check().unwrap();
    println!("check: {report:?}");
    // Windows keeps BitLocker's space as files (System Volume Information\FVE2.{...}), so the file system
    // is whole; an exFAT volume it formatted may hold chains in the FAT of clusters nobody owns, which is
    // a leftover, not damage.
    assert!(report.is_crash_safe(), "{report:?}");
    fs.writer().unwrap().close().unwrap();
    let _ = disk;
}

/// Y4 F4, the release bar for BitLocker To Go: a file written into a FAT32 or exFAT volume inside
/// BitLocker, cut off at every point (the three cut modes on exFAT, `Fail` on FAT32), leaves a volume
/// whose own check finds no damage and whose files from before are all there, read through the
/// password. The dirty marks of the file system sit in the first sector, which BitLocker keeps in its
/// relocated header copy, so the cuts run across writes through that redirect.
/// `Y4_F4_BASES` is the folder with `togo-exfat.vhd` and `togo-fat32.vhd`, `Y4_F4_PASSWORD` the password.
/// In memory: nothing on disk is written, unless `Y4_F4_CUT_QUEUE` names the Windows check queue: then
/// the cuts after the 3rd and 6th write (6th only for the torn and dropped modes) are put there as
/// copies of the base VHD with the cut volume inside, each with its `expect.json` (the password,
/// `hello.txt` unchanged), for `check-win`.
#[test]
#[ignore = "needs the Windows-made BitLocker To Go bases: set Y4_F4_BASES and Y4_F4_PASSWORD"]
fn a_write_into_a_bitlocker_to_go_volume_survives_a_cut_anywhere() {
    use crate::fs::NewTimes;
    use atlas_fs_core::testkit::{CutMode, run_crash_cuts};

    let (Ok(bases), Ok(password)) = (
        std::env::var("Y4_F4_BASES"),
        std::env::var("Y4_F4_PASSWORD"),
    ) else {
        return;
    };
    let queue = std::env::var("Y4_F4_CUT_QUEUE").ok();
    // A cut image into the queue: the base VHD with the cut volume put back at its partition.
    let enqueue = |base: &str, mode: CutMode, after: u64, first: usize, image: &[u8]| {
        use sha2::{Digest, Sha256};
        let Some(queue) = queue.as_deref() else {
            return;
        };
        let tag = match mode {
            CutMode::Fail => "fail",
            CutMode::DropSilently => "drop",
            CutMode::TearSector => "tear",
        };
        let name = format!("f4-cut-{base}-{tag}-{after}");
        let mut disk = std::fs::read(format!("{bases}/{base}.vhd")).expect("reads the VHD");
        disk[first..first + image.len()].copy_from_slice(image);
        std::fs::write(format!("{queue}/{name}.vhd"), disk).expect("writes the cut VHD");
        let hello = b"hello disk atlas\r\n";
        let hex: String = Sha256::digest(hello)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect();
        let format = if base.contains("exfat") {
            "exfat"
        } else {
            "fat32"
        };
        let json = format!(
            "{{\n  \"name\": \"{name}\",\n  \"format\": \"{format}\",\n  \"unit\": \"F4\",\n  \"note\": \"cut after write {after} ({tag}) of a 20000-byte cut.bin created through BitLockerTarget in a copy of {base}; cut.bin may be whole or absent\",\n  \"password\": \"{password}\",\n  \"files\": [\n    {{ \"path\": \"hello.txt\", \"size\": {}, \"sha256\": \"{hex}\" }}\n  ]\n}}\n",
            hello.len()
        );
        std::fs::write(format!("{queue}/{name}.expect.json"), json).expect("writes expect.json");
    };
    for (base, modes) in [
        (
            "togo-exfat",
            vec![CutMode::Fail, CutMode::DropSilently, CutMode::TearSector],
        ),
        ("togo-fat32", vec![CutMode::Fail]),
    ] {
        let disk = std::fs::read(format!("{bases}/{base}.vhd")).expect("reads the VHD");
        let entry = &disk[446..462];
        let first = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize * 512;
        let len = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize * 512;
        let volume = disk[first..first + len].to_vec();
        drop(disk);
        let exfat = base == "togo-exfat";
        for mode in modes {
            let cuts = run_crash_cuts(
                mode,
                &mut || volume.clone(),
                &mut |device| {
                    let unlocked =
                        crate::fs::writable::unlock_bitlocker_writable(device, &password)?;
                    let content = if exfat { Content::ExFat } else { Content::Fat };
                    let fs =
                        crate::fs::writable::mount_bitlocker_writable_as(unlocked, content, 0)?;
                    let w = fs.writer().expect("a writer");
                    let data: Vec<u8> = (0..20_000u32).map(|i| (i * 7) as u8).collect();
                    let result = w
                        .create_file(
                            fs.root(),
                            "cut.bin",
                            &mut std::io::Cursor::new(&data),
                            data.len() as u64,
                            &NewTimes::default(),
                            &mut |_| std::ops::ControlFlow::Continue(()),
                        )
                        .map(|_| ());
                    let _ = w.close();
                    result
                },
                &mut |after, image| {
                    if after == 6 || (after == 3 && mode == CutMode::Fail) {
                        enqueue(base, mode, after, first, image);
                    }
                    // What a person who plugs the stick in again sees: the password, then the volume.
                    let source: Source = Arc::new(MemSource::new(image.to_vec()));
                    let plain = bitlocker::open(source)
                        .and_then(|v| v.unlock_source(&password))
                        .map_err(|e| format!("unlock: {e}"))?;
                    let report = if exfat {
                        crate::fs::exfat::write::check(Arc::clone(&plain))
                    } else {
                        crate::fs::fat::write::check(Arc::clone(&plain))
                    }
                    .map_err(|e| format!("check: {e}"))?;
                    if !report.is_crash_safe() {
                        return Err(format!("damage: {:?}", report.problems));
                    }
                    let fs: Arc<dyn crate::fs::FileSystem> = if exfat {
                        Arc::new(crate::fs::exfat::mount(plain).map_err(|e| format!("{e}"))?)
                    } else {
                        Arc::new(crate::fs::fat::mount(plain).map_err(|e| format!("{e}"))?)
                    };
                    let hello = fs
                        .lookup(fs.root(), "hello.txt")
                        .map_err(|e| format!("{e}"))?
                        .ok_or("hello.txt is gone")?;
                    let stream = fs
                        .open(hello, crate::fs::Stream::Data)
                        .map_err(|e| format!("{e}"))?;
                    let mut text = vec![0; usize::try_from(stream.len()).unwrap_or(0)];
                    stream.read_at(0, &mut text).map_err(|e| format!("{e}"))?;
                    if text != b"hello disk atlas\r\n" {
                        return Err("hello.txt changed".into());
                    }
                    // The new file is whole or not there.
                    if let Some(node) = fs
                        .lookup(fs.root(), "cut.bin")
                        .map_err(|e| format!("{e}"))?
                    {
                        let n = fs
                            .open(node, crate::fs::Stream::Data)
                            .map_err(|e| format!("{e}"))?;
                        if n.len() != 20_000 {
                            return Err(format!("cut.bin is {} bytes", n.len()));
                        }
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert!(
                cuts.failures.is_empty(),
                "{base} {mode:?}: {} writes, {} cuts, failures {:?}",
                cuts.writes,
                cuts.points.len(),
                cuts.failures
                    .iter()
                    .take(5)
                    .map(|f| format!("{}: {}", f.after, f.message))
                    .collect::<Vec<_>>()
            );
        }
    }
}
