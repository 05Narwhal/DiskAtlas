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

//! NTFS change-journal engine for the index service (x3 Z2, unit S4).
//!
//! - [`record`]: `USN_RECORD_V2` and `V3` parsed in place from a buffer.
//! - [`tree`]: the volume as a map from file reference number to parent,
//!   name and kind, kept current from journal records and walked as a scan.
//! - `win` (Windows only): read-only access to a volume's MFT enumeration
//!   and change journal.
//! - [`wire`]: the messages between the app and the index service.
//!
//! Everything the kernel or the pipe hands over is hostile: lengths,
//! offsets and counts are checked before use and every loop is bounded.

use std::io;
use std::sync::atomic::AtomicBool;

use crate::search::Index;
use crate::search::build::{INDEX_LIMITS, ScanSource, build_scan};

pub mod record;
pub mod tree;
#[cfg(windows)]
pub mod win;
pub mod wire;

pub use record::{Record, RecordError, Records};
pub use tree::{TreeEntry, UsnTree};
#[cfg(windows)]
pub use win::{JournalInfo, Volume};

/// Longest file name NTFS allows, in UTF-16 units.
pub const MAX_NAME_UNITS: usize = 255;

/// Most entries a [`UsnTree`] and a wire reply may hold: the search index's own limit.
pub const MAX_ENTRIES: usize = crate::search::index::MAX_ENTRIES as usize;

/// What went wrong reading a volume's journal or applying its records.
#[derive(Debug, thiserror::Error)]
pub enum UsnError {
    /// The volume is not NTFS (the journal control codes are not supported).
    #[error("the volume is not NTFS")]
    NotNtfs,
    /// The volume has no active change journal.
    #[error("the volume has no active change journal")]
    NoJournal,
    /// The saved position is older than the journal's oldest entry.
    #[error("the saved journal position was purged")]
    Purged,
    /// The journal was deleted and recreated (its id differs).
    #[error("the change journal was recreated")]
    JournalChanged,
    /// Opening or querying the volume needs more rights.
    #[error("access to the volume was denied")]
    AccessDenied,
    /// The drive letter is not `A` to `Z`.
    #[error("invalid drive letter")]
    BadDrive,
    /// Any other operating system failure.
    #[error("{what}: {source}")]
    Io {
        /// The call that failed.
        what: &'static str,
        /// The operating system error.
        #[source]
        source: io::Error,
    },
    /// A record the kernel returned did not parse.
    #[error("bad journal record: {0}")]
    Record(#[from] RecordError),
    /// The tree would hold more than its limit.
    #[error("more than {limit} entries")]
    TooManyEntries {
        /// The limit.
        limit: usize,
    },
    /// The caller set the cancel flag.
    #[error("cancelled")]
    Cancelled,
    /// The kernel's answers stopped advancing or went on past the call cap.
    #[error("enumeration did not advance: {0}")]
    Stalled(&'static str),
    /// A file name over [`MAX_NAME_UNITS`] units or empty.
    #[error("invalid file name length")]
    BadName,
}

/// Builds a search index from `tree` as [`UsnTree::scan`] walks it from
/// `root_frn`, with the same limits as a host scan. The root is named
/// `name`. `None` when `cancel` was set.
pub fn build_index(
    tree: &UsnTree,
    root_frn: u128,
    name: &str,
    cancel: &AtomicBool,
) -> crate::error::Result<Option<Index>> {
    build_scan(
        ScanSource {
            root: tree::SCAN_ROOT,
            name,
            identity: None,
            scan: &mut |visit| Ok(tree.scan(root_frn, visit)),
        },
        cancel,
        &mut |_| {},
        INDEX_LIMITS,
    )
}

#[cfg(test)]
mod tests;
