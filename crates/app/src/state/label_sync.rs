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

//! Keeps a host file's labels, rating and comment in step with the file itself (spec 3.8, unit
//! S8 part b): [`refresh`] when an item is opened, [`write_through`] after every change.
//!
//! Both read or write the disk: background executor only. The store (`labels.rs`) holds the
//! app's copy; the conflict rule is [`labels::resolve`]. The caller saves the store afterwards
//! ([`labels::save`]) when [`Synced::changed`] says it moved or after a write-through.

use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::platform::file_meta::{self, ExternalMeta, ExternalTag, WriteOutcome};
use crate::state::labels::{self, Resolution};

/// What a [`refresh`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    /// The store changed (the file's values were taken, or a write-through stamped it).
    pub changed: bool,
    /// The file's values replaced ours: rows showing labels must redraw.
    pub took_file: bool,
    /// The file's tags that are not label names, for the read-only list.
    pub other_tags: Vec<String>,
    /// This kind of file cannot hold the values (learned from a write-through).
    pub unsupported: bool,
    /// A write-through failed: the message of the error.
    pub error: Option<String>,
}

/// Seconds since the epoch of a time, `None` before it.
fn secs(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// The tags of a file that are not label names.
pub fn other_tags(tags: &[ExternalTag]) -> Vec<String> {
    tags.iter()
        .filter(|tag| labels::colour_named(&tag.name).is_none())
        .map(|tag| tag.name.clone())
        .collect()
}

/// Reads the file's own copy, applies the conflict rule and acts on it. Blocking.
pub fn refresh(path: &Path) -> Synced {
    let file = file_meta::read(path);
    let mtime = std::fs::metadata(path)
        .and_then(|md| md.modified())
        .ok()
        .and_then(secs);
    let mut out = Synced {
        other_tags: file
            .as_ref()
            .map(|meta| other_tags(&meta.tags))
            .unwrap_or_default(),
        ..Synced::default()
    };
    let ours = labels::entry(path);
    match labels::resolve(ours.as_ref(), file.as_ref(), mtime) {
        Resolution::Same => {}
        Resolution::TakeFile => {
            let meta = file.unwrap_or_default();
            if labels::take_file(path, &meta, mtime) {
                labels::save();
                out.changed = true;
                out.took_file = true;
            }
        }
        Resolution::KeepOurs { write } => {
            if write {
                match write_through(path) {
                    Ok(WriteOutcome::Written { .. }) => {
                        labels::save();
                        out.changed = true;
                    }
                    Ok(WriteOutcome::Unsupported) => out.unsupported = true,
                    Err(error) => out.error = Some(error.to_string()),
                }
            }
        }
    }
    out
}

/// The background pass's read (part c): takes the file's values when the conflict rule says
/// the file wins, and never writes. True when the store changed; the caller saves it.
/// Blocking.
pub fn take_if_newer(path: &Path, mtime: Option<u64>) -> bool {
    let file = file_meta::read(path);
    match labels::resolve(labels::entry(path).as_ref(), file.as_ref(), mtime) {
        Resolution::TakeFile => labels::take_file(path, &file.unwrap_or_default(), mtime),
        Resolution::KeepOurs { .. } | Resolution::Same => false,
    }
}

/// Writes our entry for `path` to the file, keeping the file's tags that are not labels. On a
/// write the entry is stamped with the file's new mtime; the caller then saves the store.
/// Blocking.
pub fn write_through(path: &Path) -> io::Result<WriteOutcome> {
    let ours = labels::entry(path).unwrap_or_default();
    let existing = file_meta::read(path).map(|m| m.tags).unwrap_or_default();
    let meta = ExternalMeta {
        tags: labels::tags_for(ours.colour, &existing),
        rating: ours.rating,
        comment: ours.comment,
    };
    let outcome = file_meta::write(path, &meta)?;
    if let WriteOutcome::Written { mtime: Some(time) } = outcome
        && let Some(at) = secs(time)
    {
        labels::stamp(path, at);
    }
    Ok(outcome)
}

/// The most stars.
const MAX_STARS: u8 = 5;

/// What a key does to a rating: `Some(new)` for Left and Right (one step, kept within 0 to 5)
/// and the digits 0 to 5 (0 clears), `None` for any other key. 0 stars is `None`.
pub fn star_key(current: Option<u8>, key: &str) -> Option<Option<u8>> {
    let now = current.unwrap_or(0).min(MAX_STARS);
    let next = match key {
        "left" => now.saturating_sub(1),
        "right" => (now + 1).min(MAX_STARS),
        digit if digit.len() == 1 => {
            let n = digit.parse::<u8>().ok()?;
            if n > MAX_STARS {
                return None;
            }
            n
        }
        _ => return None,
    };
    Some((next > 0).then_some(next))
}

/// A click on star `n` (1 to 5): sets it, or clears it when it is the one already set.
pub fn star_click(current: Option<u8>, n: u8) -> Option<u8> {
    if current == Some(n) {
        None
    } else {
        Some(n.clamp(1, MAX_STARS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str) -> ExternalTag {
        ExternalTag {
            name: name.into(),
            colour: None,
        }
    }

    #[test]
    fn other_tags_leave_out_label_names() {
        let tags = [tag("Red"), tag("Holiday"), tag("blue"), tag("Work")];
        assert_eq!(other_tags(&tags), vec!["Holiday", "Work"]);
    }

    #[test]
    fn star_keys_step_set_and_clear() {
        assert_eq!(star_key(None, "right"), Some(Some(1)));
        assert_eq!(star_key(Some(5), "right"), Some(Some(5)));
        assert_eq!(star_key(Some(1), "left"), Some(None));
        assert_eq!(star_key(None, "left"), Some(None));
        assert_eq!(star_key(Some(2), "4"), Some(Some(4)));
        assert_eq!(star_key(Some(2), "0"), Some(None));
        assert_eq!(star_key(Some(2), "6"), None);
        assert_eq!(star_key(Some(2), "x"), None);
        assert_eq!(star_click(Some(3), 3), None);
        assert_eq!(star_click(Some(3), 4), Some(4));
    }
}
