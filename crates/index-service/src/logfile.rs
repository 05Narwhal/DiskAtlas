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

//! The service's log file, `%ProgramData%\DiskAtlas\logs\index-service.log`.
//! The service has no console, so `engine::log` writes here once [`init`] has
//! opened it. A failure to open it is reported to the caller and nothing more:
//! logging never stops the service.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// A log larger than this at start is moved to `.old`.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// `FILE_ATTRIBUTE_REPARSE_POINT`.
const ATTR_REPARSE_POINT: u32 = 0x400;

static SINK: OnceLock<Mutex<File>> = OnceLock::new();

/// `%ProgramData%\DiskAtlas\logs\index-service.log`.
pub fn log_path() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    base.join("DiskAtlas")
        .join("logs")
        .join("index-service.log")
}

/// Moves `path` to `<path>.old` (replacing an older one) when it is over `cap` bytes.
/// A missing file is fine.
fn rotate_if_large(path: &Path, cap: u64) -> io::Result<()> {
    match std::fs::metadata(path) {
        Ok(m) if m.len() > cap => {
            let mut old = path.as_os_str().to_owned();
            old.push(".old");
            std::fs::rename(path, old)
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Refuses a link where a plain folder or file belongs: the service writes as LocalSystem,
/// so a junction or symlink planted by a user must not redirect it.
fn refuse_reparse_point(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & ATTR_REPARSE_POINT != 0 => {
            Err(io::Error::other(format!("{} is a link", path.display())))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn open(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        refuse_reparse_point(dir)?;
        if let Some(top) = dir.parent() {
            refuse_reparse_point(top)?;
        }
    }
    refuse_reparse_point(path)?;
    rotate_if_large(path, MAX_BYTES)?;
    OpenOptions::new().create(true).append(true).open(path)
}

/// Opens the log file; from now on `engine::log` writes to it instead of stderr.
pub fn init() -> io::Result<()> {
    let file = open(&log_path())?;
    // A second call keeps the first sink.
    let _ = SINK.set(Mutex::new(file));
    Ok(())
}

/// Writes one line to the log file; false when there is none (the caller uses stderr).
pub fn write_line(msg: &str) -> bool {
    let Some(sink) = SINK.get() else {
        return false;
    };
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut file = sink.lock().unwrap_or_else(PoisonError::into_inner);
    // A full disk or a vanished file is not worth stopping for.
    let _ = writeln!(file, "[{secs}] {msg}");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_log_is_moved_over_the_old_one_and_a_small_one_stays() {
        let dir = std::env::temp_dir().join(format!("da-logfile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("index-service.log");
        let old = dir.join("index-service.log.old");
        std::fs::write(&old, b"older").unwrap();
        std::fs::write(&log, b"0123456789").unwrap();

        rotate_if_large(&log, 10).unwrap();
        assert!(log.exists(), "10 bytes is not over a 10 byte cap");
        rotate_if_large(&log, 9).unwrap();
        assert!(!log.exists());
        assert_eq!(std::fs::read(&old).unwrap(), b"0123456789");
        rotate_if_large(&log, 9).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
