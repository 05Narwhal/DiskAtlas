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

//! Archives as folders (`x2-look-reach-preview.md` 3.5): the pure decisions around opening one.
//! The opening itself is `Sources::open_archive`.

use std::path::{Path, PathBuf};

use disk_atlas_lib::error::Error;

use super::sources::SourceId;

/// At most this many archives are kept open as sources (`Sources::open_archive`).
pub const MAX_OPEN_ARCHIVES: usize = 8;

/// File name endings the app tries to open as an archive. The engine's `detect` decides for
/// real; this only keeps a double-click on a `.txt` from reading the file.
const EXTENSIONS: [&str; 21] = [
    ".zip", ".7z", ".rar", ".tar", ".tgz", ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tbz2",
    ".txz", ".gz", ".bz2", ".xz", ".zst", ".cpio", ".a", ".cab", ".lzh", ".lha", ".sit",
];

/// True when `name` ends like an archive the engine reads.
pub fn is_archive_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// The archive to close before another is added: the least recently opened of `open` (each with
/// its use counter, higher is more recent) that no window shows (`in_use`), once `open` is at
/// the cap. `None` when there is room, or when every one is shown (the cap is then exceeded
/// until a window moves on).
pub fn eviction_choice(open: &[(SourceId, u64)], in_use: &[SourceId]) -> Option<SourceId> {
    if open.len() < MAX_OPEN_ARCHIVES {
        return None;
    }
    open.iter()
        .filter(|(id, _)| !in_use.contains(id))
        .min_by_key(|(_, used)| *used)
        .map(|(id, _)| *id)
}

/// Endings taken off an archive's name to make the folder an extract creates. The compound ones
/// come first, so `a.tar.gz` gives `a`, not `a.tar`.
const STEM_ENDINGS: [&str; 21] = [
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".txz", ".zip", ".7z", ".rar",
    ".tar", ".gz", ".bz2", ".xz", ".zst", ".cpio", ".a", ".cab", ".lzh", ".lha", ".sit",
];

/// The name of the folder an extract makes for the archive file `name`: the name without its
/// archive ending (all of `.tar.gz`, not just `.gz`). A name that is only an ending gives
/// "Archive".
pub fn archive_stem(name: &str) -> String {
    // ASCII lower-casing keeps every byte offset, so the cut is valid in `name` too.
    let lower = name.to_ascii_lowercase();
    let stem = STEM_ENDINGS
        .iter()
        .find(|ending| lower.ends_with(**ending))
        .map_or(name, |ending| &name[..name.len() - ending.len()]);
    if stem.trim().is_empty() {
        "Archive".to_owned()
    } else {
        stem.to_owned()
    }
}

/// How "Extract here" and "Extract to\u{2026}" treat the top level: `Smart` copies a single
/// top-level folder as it is; `Folder` always makes a folder named for the archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractMode {
    Smart,
    Folder,
}

/// What an extract does with the archive's top level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractPlan {
    /// Copy the top-level entries straight into the destination.
    Direct,
    /// Make a new folder (a unique name from the archive's stem) and copy them into it.
    Wrapped,
}

/// The decision, from whether each top-level entry is a folder. A single folder is not wrapped
/// again by `Smart`; everything else, an empty archive included, is.
pub fn extract_plan(mode: ExtractMode, root_is_folder: &[bool]) -> ExtractPlan {
    match (mode, root_is_folder) {
        (ExtractMode::Smart, [true]) => ExtractPlan::Direct,
        _ => ExtractPlan::Wrapped,
    }
}

/// The sentence for the footer when `name` could not be opened.
pub fn open_failure_text(name: &str, error: &Error) -> String {
    match error {
        Error::Unsupported(what) if what.contains("RAR") => {
            format!("This RAR archive is not supported: {what}.")
        }
        Error::Unsupported(_) => format!("Couldn't open {name}: it is not a supported archive."),
        Error::Cancelled => format!("Stopped opening {name}."),
        other => format!("Couldn't open {name}: {other}."),
    }
}

/// The path field's text inside an archive: the host path of the folder holding the archive,
/// then the archive's name and the folders inside it, with the host's separator.
pub fn archive_path_text(outer: &Path, inside: &[&str]) -> String {
    let mut path: PathBuf = outer.to_path_buf();
    for name in inside {
        path.push(name);
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_names() {
        for name in [
            "a.zip",
            "A.ZIP",
            "x.7z",
            "y.rar",
            "z.tar",
            "p.tgz",
            "q.tar.gz",
            "r.tar.bz2",
            "s.tar.xz",
            "t.tar.zst",
            "u.tbz2",
            "v.txz",
            "w.gz",
            "w.bz2",
            "w.xz",
            "w.zst",
        ] {
            assert!(is_archive_name(name), "{name}");
        }
        for name in ["zip", "notes.txt", "a.zip.txt", "archive", "", "a.docx"] {
            assert!(!is_archive_name(name), "{name}");
        }
    }

    #[test]
    fn archive_stems_lose_the_whole_ending() {
        assert_eq!(archive_stem("photos.zip"), "photos");
        assert_eq!(archive_stem("src.TAR.GZ"), "src");
        assert_eq!(archive_stem("a.b.tar.zst"), "a.b");
        assert_eq!(archive_stem("x.tgz"), "x");
        assert_eq!(archive_stem("notes.txt.gz"), "notes.txt");
        assert_eq!(archive_stem("plain"), "plain");
        assert_eq!(archive_stem(".zip"), "Archive");
    }

    #[test]
    fn smart_extract_wraps_everything_but_a_single_folder() {
        use ExtractMode::{Folder, Smart};
        assert_eq!(extract_plan(Smart, &[true]), ExtractPlan::Direct);
        assert_eq!(extract_plan(Smart, &[false]), ExtractPlan::Wrapped);
        assert_eq!(extract_plan(Smart, &[true, false]), ExtractPlan::Wrapped);
        assert_eq!(extract_plan(Smart, &[true, true]), ExtractPlan::Wrapped);
        assert_eq!(extract_plan(Smart, &[]), ExtractPlan::Wrapped);
        assert_eq!(extract_plan(Folder, &[true]), ExtractPlan::Wrapped);
    }

    #[test]
    fn eviction_picks_the_oldest_unshown_archive_at_the_cap() {
        let ids: Vec<(SourceId, u64)> = (0..MAX_OPEN_ARCHIVES as u32)
            .map(|n| (SourceId::for_test(n), u64::from(n) + 10))
            .collect();
        // Room: nothing goes.
        assert_eq!(eviction_choice(&ids[..ids.len() - 1], &[]), None);
        // Full: the least recently used goes, unless a window shows it.
        assert_eq!(eviction_choice(&ids, &[]), Some(SourceId::for_test(0)));
        assert_eq!(
            eviction_choice(&ids, &[SourceId::for_test(0)]),
            Some(SourceId::for_test(1))
        );
        let all: Vec<SourceId> = ids.iter().map(|(id, _)| *id).collect();
        assert_eq!(eviction_choice(&ids, &all), None);
    }

    #[test]
    fn archive_path_is_host_path_then_archive_then_inside() {
        let text = archive_path_text(Path::new("base"), &["a.zip", "docs"]);
        let expected: PathBuf = ["base", "a.zip", "docs"].iter().collect();
        assert_eq!(text, expected.display().to_string());
    }
}
