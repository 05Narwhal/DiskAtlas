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

//! Labels read back from the folder shown (spec 3.8, unit S8 part c).
//!
//! On this computer: a throttled pass ([`PER_FILE`], at most 50 files a second) reads each
//! file's own tags, rating and comment and takes them when the conflict rule says the file
//! wins (another program changed them). It never writes: a write needs the user's action.
//! Each (path, mtime) is read once per session ([`Seen`]), so going back to a folder costs a
//! stat per file and listings never pay.
//!
//! On a Mac disk Disk Atlas reads: the Finder tags of each item, from the
//! `_kMDItemUserTags` attribute, as a label colour for the rows. Read-only; nothing is stored.
//!
//! Every function here reads the disk: background executor only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use disk_atlas_lib::fs::{FileSystem, NodeId};
use disk_atlas_lib::mac::xattr::{MAX_XATTR, Tag, USER_TAGS, user_tags};

use crate::platform::file_meta::ExternalTag;
use crate::state::{label_sync, labels};

/// The time one host file read takes from the pass at least: 50 files a second.
pub const PER_FILE: Duration = Duration::from_millis(20);
/// Host files read between two waits.
pub const HOST_CHUNK: usize = 10;
/// Items of a Mac disk folder read in one background job.
pub const MAC_CHUNK: usize = 256;
/// Most rows of one host folder the pass looks at (400 s at full rate).
pub const MAX_HOST_ITEMS: usize = 20_000;
/// Most rows of one Mac disk folder whose tags are read.
pub const MAX_MAC_ITEMS: usize = 100_000;
/// Most (path, mtime) pairs remembered; the memory starts over when full.
const MAX_SEEN: usize = 200_000;

/// The host files already read this session, with the mtime they had.
#[derive(Debug, Default)]
pub struct Seen {
    map: HashMap<PathBuf, u64>,
}

impl Seen {
    /// True when `path` was read at this `mtime` already.
    pub fn fresh(&self, path: &Path, mtime: u64) -> bool {
        self.map.get(path) == Some(&mtime)
    }

    /// Remembers that `path` was read at `mtime`. A full memory is cleared first.
    pub fn note(&mut self, path: &Path, mtime: u64) {
        if self.map.len() >= MAX_SEEN && !self.map.contains_key(path) {
            self.map.clear();
        }
        self.map.insert(path.to_path_buf(), mtime);
    }
}

fn seen() -> MutexGuard<'static, Seen> {
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a host chunk did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HostChunk {
    /// Files whose own values were read (the rest were fresh or gone).
    pub reads: u32,
    /// Files whose values replaced ours: the rows must redraw and the store be saved.
    pub took: u32,
}

/// Reads the files of one chunk that changed since the pass last saw them, and takes their
/// values where they win. Saves the store when one was taken. Blocking.
pub fn host_chunk(paths: &[PathBuf]) -> HostChunk {
    let mut out = HostChunk::default();
    for path in paths {
        let Some(mtime) = std::fs::metadata(path)
            .and_then(|md| md.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
        else {
            continue;
        };
        if seen().fresh(path, mtime) {
            continue;
        }
        out.reads += 1;
        if label_sync::take_if_newer(path, Some(mtime)) {
            out.took += 1;
        }
        seen().note(path, mtime);
    }
    if out.took > 0 {
        labels::save();
    }
    out
}

/// The label colour (0 none, 1 to 7) of a Finder tag list: a tag's colour index first, then a
/// tag named like a label.
pub fn colour_of_tags(tags: &[Tag]) -> u8 {
    let tags: Vec<ExternalTag> = tags
        .iter()
        .map(|tag| ExternalTag {
            name: tag.name.clone(),
            colour: (tag.colour > 0).then_some(tag.colour),
        })
        .collect();
    labels::colour_from_tags(&tags).unwrap_or(0)
}

/// The label colour of a `_kMDItemUserTags` value; 0 when it is not a tag list.
pub fn colour_of_value(value: &[u8]) -> u8 {
    user_tags(value).map_or(0, |tags| colour_of_tags(&tags))
}

/// The label colours of Mac disk items that carry one. Unreadable attributes count as none.
/// Blocking.
pub fn mac_chunk(fs: &dyn FileSystem, nodes: &[NodeId]) -> Vec<(NodeId, u8)> {
    nodes
        .iter()
        .filter_map(|&node| {
            let value = fs.read_xattr(node, USER_TAGS, MAX_XATTR).ok().flatten()?;
            let colour = colour_of_value(&value);
            (colour != 0).then_some((node, colour))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_is_keyed_by_path_and_mtime_and_bounded() {
        let mut seen = Seen::default();
        let a = Path::new("/a/one.jpg");
        assert!(!seen.fresh(a, 10));
        seen.note(a, 10);
        assert!(seen.fresh(a, 10));
        assert!(!seen.fresh(a, 11), "a newer mtime is read again");
        for n in 0..MAX_SEEN {
            seen.note(&PathBuf::from(format!("/b/{n}")), 1);
        }
        assert!(seen.map.len() <= MAX_SEEN);
        seen.note(a, 12);
        assert!(seen.fresh(a, 12));
    }

    #[test]
    fn finder_tags_give_the_label_colour() {
        let tag = |name: &str, colour| Tag {
            name: name.to_owned(),
            colour,
        };
        assert_eq!(colour_of_tags(&[]), 0);
        assert_eq!(colour_of_tags(&[tag("Work", 0)]), 0);
        // The colour index wins over the name.
        assert_eq!(colour_of_tags(&[tag("Work", 0), tag("Red", 4)]), 4);
        // A name alone still means its colour.
        assert_eq!(colour_of_tags(&[tag("green", 0)]), 2);
    }

    #[test]
    fn hostile_tag_values_are_no_label() {
        assert_eq!(colour_of_value(b""), 0);
        assert_eq!(colour_of_value(b"bplist00"), 0);
        assert_eq!(colour_of_value(&[0xFF; 300]), 0);
        let mut truncated = b"bplist00".to_vec();
        truncated.extend_from_slice(&[0xA1, 0x01, 0x51, b'x']);
        assert_eq!(colour_of_value(&truncated), 0);
    }
}
