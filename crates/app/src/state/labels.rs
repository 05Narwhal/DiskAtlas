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

//! Colour labels on host files and folders (`x1-explorer-parity.md` 3.10, decision X7).
//!
//! Windows and Linux have no Finder label, so Disk Atlas keeps its own: one file in the config
//! folder, `labels`, holding a colour number (1 to 7, the Finder numbers) per absolute path. The
//! store is one process-wide table, so the file operations (which know nothing of the UI) can
//! keep it right when an item is renamed, moved or deleted, and lane Q's `label:` search tag
//! can ask [`matches`] from any thread. The file is read from disk, so it is hostile: a size cap,
//! an entry cap, every line checked, bad lines skipped.

#![allow(
    dead_code,
    reason = "`matches`, `paths_with` are the search tag's and tests' hooks"
)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// The file's first line.
const MAGIC: &str = "DATLABELS 1";
/// The largest labels file read.
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// The most labelled paths kept.
pub const MAX_ENTRIES: usize = 100_000;
/// The longest path accepted.
const MAX_PATH: usize = 4096;

/// A label colour, 1 to 7: the Finder numbers, so a Mac disk's labels and ours draw the same.
/// In menu order (the Finder's): red, orange, yellow, green, blue, purple, gray.
pub const MENU_ORDER: [u8; 7] = [6, 7, 5, 2, 4, 3, 1];

/// The default name of a colour. `0` and anything above 7 have none.
pub fn default_name(colour: u8) -> Option<&'static str> {
    Some(match colour {
        1 => "Gray",
        2 => "Green",
        3 => "Purple",
        4 => "Blue",
        5 => "Yellow",
        6 => "Red",
        7 => "Orange",
        _ => return None,
    })
}

/// The most characters of a label name the user can set.
pub const MAX_NAME: usize = 24;

/// The setting key (a `label_name.` family key) that holds the name of `colour`.
pub fn name_key(colour: u8) -> String {
    format!("label_name.{colour}")
}

/// A name as typed, made storable: trimmed, control characters dropped, at most [`MAX_NAME`]
/// characters. `None` when nothing is left (the default name applies then).
pub fn clean_name(typed: &str) -> Option<String> {
    let name: String = typed
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_NAME)
        .collect();
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

fn names() -> MutexGuard<'static, [Option<String>; 8]> {
    static NAMES: OnceLock<Mutex<[Option<String>; 8]>> = OnceLock::new();
    NAMES
        .get_or_init(|| Mutex::new(Default::default()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What `colour` is called: the user's name for it, else the default.
pub fn name(colour: u8) -> String {
    let custom = names().get(usize::from(colour)).cloned().flatten();
    custom
        .or_else(|| default_name(colour).map(str::to_owned))
        .unwrap_or_default()
}

/// Reads the custom names from the settings (`label_name.<n>`). Run at start and after an edit.
pub fn sync_names(settings: &crate::state::settings::Settings) {
    let mut table = names();
    for colour in 1..=7u8 {
        table[usize::from(colour)] = settings.dynamic(&name_key(colour)).and_then(clean_name);
    }
}

/// Counts every change to the labels or their names, so the sidebar redraws.
#[derive(Default)]
pub struct LabelRevision(pub u64);

impl gpui::Global for LabelRevision {}

/// Tells observers that labels or names changed.
pub fn touch(cx: &mut gpui::App) {
    let next = cx.try_global::<LabelRevision>().map_or(0, |r| r.0) + 1;
    cx.set_global(LabelRevision(next));
}

/// The colour a typed name means (case-insensitive; the default names).
pub fn colour_named(name: &str) -> Option<u8> {
    (1..=7).find(|&c| default_name(c).is_some_and(|n| n.eq_ignore_ascii_case(name.trim())))
}

/// The table: a normalised path to its colour.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Labels {
    map: HashMap<String, u8>,
}

/// The key a path is stored under: lossy text, lower-cased on Windows (paths there ignore case).
fn key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.trim_end_matches(['\\', '/']);
    if cfg!(windows) {
        text.to_lowercase().replace('/', "\\")
    } else {
        text.to_owned()
    }
}

/// True when `key` is `parent` or lies under it.
fn is_within(candidate: &str, parent: &str) -> bool {
    let Some(rest) = candidate.strip_prefix(parent) else {
        return false;
    };
    rest.is_empty() || rest.starts_with(['\\', '/'])
}

impl Labels {
    /// Reads the file's text. Bad lines are skipped; too many entries end the read.
    pub fn parse(text: &str) -> Self {
        let mut map = HashMap::new();
        let mut lines = text.lines();
        if lines.next() != Some(MAGIC) {
            return Self::default();
        }
        for line in lines {
            if map.len() >= MAX_ENTRIES {
                break;
            }
            let Some((colour, path)) = line.split_once('\t') else {
                continue;
            };
            let Ok(colour) = colour.parse::<u8>() else {
                continue;
            };
            if !(1..=7).contains(&colour) || path.is_empty() || path.len() > MAX_PATH {
                continue;
            }
            map.insert(key(Path::new(path)), colour);
        }
        Self { map }
    }

    /// The file's text. Sorted, so a save of an unchanged table is the same bytes.
    pub fn render(&self) -> String {
        let mut rows: Vec<(&String, &u8)> = self.map.iter().collect();
        rows.sort();
        let mut out = String::with_capacity(16 + rows.len() * 48);
        out.push_str(MAGIC);
        out.push('\n');
        for (path, colour) in rows {
            // A path with a line break could forge another row; none is ever stored.
            if path.contains(['\n', '\r']) {
                continue;
            }
            out.push_str(&format!("{colour}\t{path}\n"));
        }
        out
    }

    /// The colour of `path`, 0 for none.
    pub fn get(&self, path: &Path) -> u8 {
        self.map.get(&key(path)).copied().unwrap_or(0)
    }

    /// Sets (1 to 7) or clears (0) the label of each path. Returns true when anything changed.
    pub fn set(&mut self, paths: &[PathBuf], colour: u8) -> bool {
        let mut changed = false;
        for path in paths {
            let k = key(path);
            if k.is_empty() || k.len() > MAX_PATH || k.contains(['\n', '\r', '\t']) {
                continue;
            }
            if (1..=7).contains(&colour) {
                if self.map.len() >= MAX_ENTRIES && !self.map.contains_key(&k) {
                    continue;
                }
                changed |= self.map.insert(k, colour) != Some(colour);
            } else {
                changed |= self.map.remove(&k).is_some();
            }
        }
        changed
    }

    /// An item (and everything under it) moved or was renamed.
    pub fn moved(&mut self, from: &Path, to: &Path) -> bool {
        let (from, to) = (key(from), key(to));
        if from.is_empty() || to.is_empty() || from == to {
            return false;
        }
        let hit: Vec<String> = self
            .map
            .keys()
            .filter(|k| is_within(k, &from))
            .cloned()
            .collect();
        for old in &hit {
            if let Some(colour) = self.map.remove(old) {
                self.map
                    .insert(format!("{to}{}", &old[from.len()..]), colour);
            }
        }
        !hit.is_empty()
    }

    /// An item (and everything under it) was deleted.
    pub fn removed(&mut self, gone: &Path) -> bool {
        let gone = key(gone);
        if gone.is_empty() {
            return false;
        }
        let before = self.map.len();
        self.map.retain(|k, _| !is_within(k, &gone));
        before != self.map.len()
    }

    /// How many paths carry each colour (index 1 to 7; index 0 is unused).
    pub fn counts(&self) -> [usize; 8] {
        let mut counts = [0; 8];
        for &colour in self.map.values() {
            counts[usize::from(colour & 7)] += 1;
        }
        counts
    }

    /// Every path carrying `colour`, as the keys are stored (lower-cased on Windows).
    pub fn paths_with(&self, colour: u8) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self
            .map
            .iter()
            .filter(|&(_, &c)| c == colour)
            .map(|(k, _)| PathBuf::from(k))
            .collect();
        paths.sort();
        paths
    }
}

fn store() -> MutexGuard<'static, Labels> {
    static STORE: OnceLock<Mutex<Labels>> = OnceLock::new();
    STORE
        .get_or_init(|| Mutex::new(Labels::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where the file lives; `None` without a config folder (labels then last for the session).
fn file_path() -> Option<PathBuf> {
    use crate::state::settings::{Os, config_dir};
    config_dir(Os::current(), |name| -> Option<OsString> {
        std::env::var_os(name)
    })
    .map(|dir| dir.join("labels"))
}

/// Reads the saved labels into the store. One small read at start.
pub fn load() {
    let Some(path) = file_path() else { return };
    let Ok(meta) = std::fs::metadata(&path) else {
        return;
    };
    if meta.len() > MAX_FILE {
        tracing::warn!("labels file too large; ignored");
        return;
    }
    match std::fs::read(&path) {
        Ok(bytes) => *store() = Labels::parse(&String::from_utf8_lossy(&bytes)),
        Err(error) => tracing::debug!(%error, "labels file unreadable"),
    }
}

/// Writes the store to its file (temp file, then rename). Run it off the UI thread.
pub fn save() {
    let Some(path) = file_path() else { return };
    let text = store().render();
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return;
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The colour of `path`, 0 for none.
pub fn get(path: &Path) -> u8 {
    store().get(path)
}

/// Lane Q's `label:` tag asks this: does `path` carry `colour`?
pub fn matches(path: &Path, colour: u8) -> bool {
    colour != 0 && store().get(path) == colour
}

/// Sets or clears labels. True when anything changed (then [`save`] it).
pub fn set(paths: &[PathBuf], colour: u8) -> bool {
    store().set(paths, colour)
}

/// Hook for rename and move. True when anything changed.
pub fn moved(from: &Path, to: &Path) -> bool {
    store().moved(from, to)
}

/// Hook for permanent delete. True when anything changed.
pub fn removed(path: &Path) -> bool {
    store().removed(path)
}

/// Per-colour counts for the sidebar.
pub fn counts() -> [usize; 8] {
    store().counts()
}

/// The paths carrying one colour.
pub fn paths_with(colour: u8) -> Vec<PathBuf> {
    store().paths_with(colour)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn names_are_cleaned_and_fall_back() {
        assert_eq!(
            clean_name(
                "  Work 
"
            ),
            Some("Work".into())
        );
        assert_eq!(clean_name("   "), None);
        assert_eq!(
            clean_name(&"x".repeat(100)).map(|n| n.len()),
            Some(MAX_NAME)
        );
        assert_eq!(name_key(6), "label_name.6");
        assert_eq!(name(9), "");
    }

    #[test]
    fn set_get_clear_and_round_trip() {
        let mut l = Labels::default();
        assert!(l.set(&[p("/a/b"), p("/a/c")], 6));
        assert!(!l.set(&[p("/a/b")], 6), "same colour is no change");
        assert_eq!(l.get(&p("/a/b")), 6);
        let again = Labels::parse(&l.render());
        assert_eq!(again, l);
        assert!(l.set(&[p("/a/b")], 0));
        assert_eq!(l.get(&p("/a/b")), 0);
        assert_eq!(l.counts()[6], 1);
    }

    #[test]
    fn rename_moves_children_but_not_siblings() {
        let mut l = Labels::default();
        l.set(&[p("/a/dir"), p("/a/dir/x"), p("/a/dir2")], 2);
        assert!(l.moved(&p("/a/dir"), &p("/a/new")));
        assert_eq!(l.get(&p("/a/new")), 2);
        assert_eq!(l.get(&p("/a/new/x")), 2);
        assert_eq!(l.get(&p("/a/dir2")), 2, "a name sharing a prefix stays");
        assert_eq!(l.get(&p("/a/dir")), 0);
        assert!(l.removed(&p("/a/new")));
        assert_eq!(l.get(&p("/a/new/x")), 0);
        assert_eq!(l.get(&p("/a/dir2")), 2);
    }

    #[test]
    fn hostile_file_is_survived() {
        let text = format!(
            "{MAGIC}\n9\t/bad-colour\nx\t/nan\n3\t\n3\t{}\nno tab\n4\t/ok\n",
            "z".repeat(MAX_PATH + 1)
        );
        let l = Labels::parse(&text);
        assert_eq!(l.get(&p("/ok")), 4);
        assert_eq!(l.counts().iter().sum::<usize>(), 1);
        assert_eq!(Labels::parse("garbage"), Labels::default());
        assert_eq!(Labels::parse(""), Labels::default());
        // A forged line break in a path never reaches the file.
        let mut l = Labels::default();
        assert!(!l.set(&[p("/a\n1\t/forged")], 3));
    }

    #[test]
    fn names_by_colour() {
        assert_eq!(colour_named(" red "), Some(6));
        assert_eq!(colour_named("nope"), None);
        assert_eq!(default_name(0), None);
    }
}
