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

//! Repair inside a write (Y5 M1): where the old bytes of a repair go.
//!
//! The contract is `atlas_fs_core::repair`: a writer fixes only what the native checker fixes
//! without asking, only inside a write on a volume that is not damaged, after the bytes it
//! changes are kept, and says what it did. This module holds the app's side: the journal
//! every writer mounted from here on gets ([`set_journal`]), and [`FileJournal`], which keeps
//! each repair in a file of its own.
//!
//! **The file**: the bytes `DATLASR1`, then each stretch as its offset in the volume (u64,
//! little-endian), its length (u64) and its bytes. Writing each stretch back at its offset
//! undoes the repair.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub use atlas_fs_core::repair::{RepairJournal, Saved};

use crate::error::{Error, IoContext, Result};

/// The first bytes of a backup file.
pub const MAGIC: &[u8; 8] = b"DATLASR1";

static JOURNAL: RwLock<Option<Arc<dyn RepairJournal>>> = RwLock::new(None);

/// Gives every writer mounted from now on this journal; `None` (the default): nothing is
/// repaired.
pub fn set_journal(journal: Option<Arc<dyn RepairJournal>>) {
    *JOURNAL.write().unwrap_or_else(PoisonError::into_inner) = journal;
}

/// The journal in force.
#[must_use]
pub fn journal() -> Option<Arc<dyn RepairJournal>> {
    JOURNAL
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Keeps each repair as a file in one folder.
#[derive(Debug)]
pub struct FileJournal {
    dir: PathBuf,
    /// Takes the one line per repair.
    log: fn(&str),
}

impl FileJournal {
    /// Backups in `dir` (made when the first repair needs it), lines to `log`.
    #[must_use]
    pub fn new(dir: PathBuf, log: fn(&str)) -> Self {
        Self { dir, log }
    }
}

impl RepairJournal for FileJournal {
    fn save(&self, volume: &str, saved: &[Saved]) -> Result<()> {
        let context = |path: &std::path::Path| IoContext::Path {
            op: "keeping a repair's old bytes in",
            path: path.to_path_buf(),
        };
        std::fs::create_dir_all(&self.dir).map_err(|e| Error::io(context(&self.dir), e))?;
        // The volume's name is from the disk: only what a file name always holds.
        let volume: String = volume
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(40)
            .collect();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = self.dir.join(format!("{now}-{volume}.bin"));
        let write = || -> std::io::Result<()> {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            let mut out = std::io::BufWriter::new(file);
            out.write_all(MAGIC)?;
            for s in saved {
                out.write_all(&s.offset.to_le_bytes())?;
                out.write_all(&(s.bytes.len() as u64).to_le_bytes())?;
                out.write_all(&s.bytes)?;
            }
            out.into_inner()?.sync_all()
        };
        write().map_err(|e| Error::io(context(&path), e))?;
        (self.log)(&format!("repair backup written: {}", path.display()));
        Ok(())
    }

    fn note(&self, volume: &str, line: &str) {
        (self.log)(&format!("repair on {volume}: {line}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_holds_each_stretch_and_a_disk_name_cannot_leave_the_folder() {
        let dir = std::env::temp_dir().join(format!("disk-atlas-repair-{}", std::process::id()));
        let journal = FileJournal::new(dir.join("repairs"), |_| {});
        let saved = [Saved {
            offset: 512,
            bytes: vec![1, 2, 3],
        }];
        journal.save("..\\..\\fat-1A2B", &saved).unwrap();
        let files: Vec<_> = std::fs::read_dir(dir.join("repairs"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        assert!(files[0].to_string_lossy().ends_with("-fat-1A2B.bin"));
        let mut expected = MAGIC.to_vec();
        expected.extend_from_slice(&512u64.to_le_bytes());
        expected.extend_from_slice(&3u64.to_le_bytes());
        expected.extend_from_slice(&[1, 2, 3]);
        assert_eq!(std::fs::read(&files[0]).unwrap(), expected);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
