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

//! Emulated burners for driving Burn in the running app (Y4 F8, cargo feature
//! `emulated-burner`, off by default and never in a release). A few `emulated:` paths are listed
//! as optical drives with a burner flag; [`drive`] and [`source`] answer them from
//! `atlas-optical`'s emulated drive, which lives in a process-wide registry so a burn and the
//! read of the disc afterwards see the same disc. Nothing here touches a real device.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use atlas_fs_core::io::block::BlockSource;
use atlas_optical::emu::EmulatedDrive;
use atlas_optical::{Completion, Data, Drive, Media, Transport};

use super::disc::{BurnSettings, prepare};
use super::rebuild::{Change, ChangeList, RebuildFormat, Source};
use crate::io::device::{Bus, DeviceInfo};

/// Every emulated path starts with this.
pub const PREFIX: &str = "emulated:";

/// Room on every emulated disc: 2 GiB of 2048-byte blocks, as a small DVD would be.
const BLOCKS: u64 = 1 << 20;

/// What an emulated drive holds when the app starts.
#[derive(Clone, Copy)]
enum Disc {
    Blank,
    /// One session already burned: Enable writing on its volume appends.
    Burned,
}

const DRIVES: [(&str, &str, Media, Disc); 3] = [
    (
        "emulated:blank-dvd+r",
        "Emulated burner (blank DVD+R)",
        Media::DvdPlusR,
        Disc::Blank,
    ),
    (
        "emulated:appendable-dvd+r",
        "Emulated burner (appendable DVD+R)",
        Media::DvdPlusR,
        Disc::Burned,
    ),
    (
        "emulated:rewritable-dvd+rw",
        "Emulated burner (DVD+RW)",
        Media::DvdPlusRw,
        Disc::Burned,
    ),
];

fn registry() -> &'static Mutex<BTreeMap<String, Drive>> {
    static REGISTRY: OnceLock<Mutex<BTreeMap<String, Drive>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Whether `path` names an emulated drive.
pub fn is_emulated(path: &Path) -> bool {
    path.to_str().is_some_and(|text| text.starts_with(PREFIX))
}

/// A file with recognisable bytes, so a read-back shows the disc is the one that was written.
fn file(parent: &str, name: &str, len: usize, seed: u8) -> Change {
    let bytes: Vec<u8> = (0..len)
        .map(|i| {
            u8::try_from(i & 0xff)
                .unwrap_or(0)
                .wrapping_mul(31)
                .wrapping_add(seed)
        })
        .collect();
    Change::AddFile {
        parent: parent.into(),
        name: name.into(),
        mode: 0o644,
        source: Source::Bytes(bytes.into()),
    }
}

/// One burned session: a folder with two files and a file at the top.
fn first_session(drive: &Drive) {
    let mut list = ChangeList::new();
    for change in [
        Change::NewFolder {
            parent: String::new(),
            name: "Photos".into(),
        },
        file("Photos", "beach.jpg", 300_000, 1),
        file("Photos", "notes.txt", 2_000, 2),
        file("", "readme.txt", 500, 3),
    ] {
        if list.record(RebuildFormat::Udf, change).is_err() {
            return;
        }
    }
    let settings = BurnSettings {
        label: "Emulated disc".into(),
        finish_disc: false,
    };
    if let Ok(job) = prepare(drive, &list, &settings, None) {
        let cancel = AtomicBool::new(false);
        let _ = job.run(drive, false, &cancel, &|_| {});
    }
}

/// An emulated drive that takes its time over WRITE (10) and WRITE (12), as a real one does.
struct SlowWrites {
    inner: Arc<EmulatedDrive>,
    pause: Duration,
}

impl Transport for SlowWrites {
    fn execute(
        &self,
        cdb: &[u8],
        data: Data<'_>,
        timeout: Duration,
    ) -> std::io::Result<Completion> {
        if matches!(cdb.first(), Some(0x2a | 0xaa)) {
            std::thread::sleep(self.pause);
        }
        self.inner.execute(cdb, data, timeout)
    }

    fn max_transfer(&self) -> usize {
        self.inner.max_transfer()
    }
}

/// A rewritable disc has to hold a UDF volume already (Disk Atlas never formats a disc): when
/// `DISK_ATLAS_EMULATED_RW_IMAGE` names a `mkudffs` image, it is written to the emulated DVD+RW
/// before anything else, as a disc formatted by another program.
fn format_rewritable(drive: &Drive) {
    use atlas_fs_core::io::block::BlockTarget;
    let Some(image) = std::env::var_os("DISK_ATLAS_EMULATED_RW_IMAGE") else {
        return;
    };
    let (Ok(bytes), Ok(target)) = (std::fs::read(image), drive.target()) else {
        return;
    };
    for (i, chunk) in bytes.chunks(1 << 20).enumerate() {
        if chunk.iter().any(|&b| b != 0) {
            let _ = target.write_at((i as u64) << 20, chunk);
        }
    }
}

/// The emulated drive at `path`, made on first use.
pub fn drive(path: &Path) -> Option<Drive> {
    let text = path.to_str()?;
    let (_, _, media, disc) = DRIVES.iter().find(|(name, ..)| *name == text)?;
    let mut drives = registry().lock().ok()?;
    if let Some(drive) = drives.get(text) {
        return Some(drive.clone());
    }
    let emulated = Arc::new(EmulatedDrive::new(*media, BLOCKS).ok()?);
    // `DISK_ATLAS_EMULATED_WRITE_MS`: every write command waits that long, so a burn takes seconds
    // and the progress, speed, time left and Cancel can be looked at in the running app.
    let pause = std::env::var("DISK_ATLAS_EMULATED_WRITE_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|ms| *ms > 0);
    let drive = match pause {
        Some(ms) => Drive::new(Arc::new(SlowWrites {
            inner: emulated,
            pause: Duration::from_millis(ms),
        })),
        None => Drive::new(emulated),
    };
    drive.wait_ready(Duration::from_secs(1)).ok()?;
    if *media == Media::DvdPlusRw {
        format_rewritable(&drive);
    }
    if matches!(disc, Disc::Burned) {
        first_session(&drive);
    }
    drives.insert(text.to_owned(), drive.clone());
    Some(drive)
}

/// The disc in the emulated drive at `path` as bytes to read, as a real drive's device path
/// reads. `None` when `path` is not an emulated drive; an `Err` for a blank disc (a real blank
/// disc has nothing to read either).
pub fn source(path: &Path) -> Option<crate::error::Result<Arc<dyn BlockSource>>> {
    let drive = drive(path)?;
    Some(
        drive
            .source()
            .map(|source| Arc::new(source) as Arc<dyn BlockSource>)
            .map_err(|_| crate::error::Error::unsupported("the emulated disc has nothing to read")),
    )
}

/// The emulated drives as the device listing shows them.
pub fn list() -> Vec<DeviceInfo> {
    DRIVES
        .iter()
        .filter_map(|(path, model, ..)| {
            let drive = drive(Path::new(path))?;
            // A blank disc reports no capacity, as a real one does not.
            let size = drive
                .capacity()
                .map_or(0, |c| (u64::from(c.last_lba) + 1).saturating_mul(2048));
            Some(DeviceInfo {
                path: PathBuf::from(path),
                model: Some((*model).to_owned()),
                size,
                sector_size: 2048,
                removable: true,
                bus: Bus::Sata,
                optical: true,
                burner: true,
                // An ejected tray lists as a drive with no disc, as a real one does.
                media_present: drive.state().is_ok_and(|state| state.media.is_some()),
                stable_path: None,
            })
        })
        .collect()
}
