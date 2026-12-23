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

//! Colour labels, ratings and comments on host files and folders (`x1-explorer-parity.md` 3.10,
//! decision X7; `x2-look-reach-preview.md` 3.8, unit S8).
//!
//! Windows and Linux have no Finder label, so Disk Atlas keeps its own: one file in the config
//! folder, `labels`, holding per absolute path a colour number (1 to 7, the Finder numbers), a
//! star rating, a comment and the time of the last change. The store is one process-wide table,
//! so the file operations (which know nothing of the UI) can keep it right when an item is
//! renamed, moved or deleted, and lane Q's `label:` search tag can ask [`matches`] from any
//! thread. The file is read from disk, so it is hostile: a size cap, an entry cap, every line
//! checked, bad lines skipped.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::platform::file_meta::{
    ExternalMeta, ExternalTag, MAX_COMMENT, clean_comment, clean_rating,
};
use crate::state::temp_file;

/// The first line of the current file format.
const MAGIC: &str = "DATLABELS 2";
/// The first line of the older format (`colour <tab> path`), still read.
const MAGIC_V1: &str = "DATLABELS 1";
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

/// The colour a typed name or a file's tag means (case-insensitive): the user's name for a
/// colour first, then the default names. A renamed label must read back from the tags it wrote.
pub fn colour_named(name: &str) -> Option<u8> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    (1..=7)
        .find(|&c| {
            names()[usize::from(c)]
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .or_else(|| {
            (1..=7).find(|&c| default_name(c).is_some_and(|n| n.eq_ignore_ascii_case(name)))
        })
}

/// Whether this platform's files carry a rating (Finder has none, so on macOS it is app-only).
pub const FILES_CARRY_RATING: bool = !cfg!(target_os = "macos");

/// What the app keeps for one path.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The label colour, 1 to 7, 0 for none.
    pub colour: u8,
    /// Stars, 1 to 5; `None` for unset.
    pub rating: Option<u8>,
    /// The comment, at most [`MAX_COMMENT`] bytes.
    pub comment: Option<String>,
    /// Unix seconds when the user last set any of the three in the app; 0 when unknown.
    pub changed_at: u64,
}

impl Entry {
    /// True when nothing is set (such an entry is not kept).
    fn is_empty(&self) -> bool {
        self.colour == 0 && self.rating.is_none() && self.comment.is_none()
    }
}

/// The table: a normalised path to its entry.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Labels {
    map: HashMap<String, Entry>,
}

/// The store as this process last read or saved it: what it has changed since is the difference.
fn seen() -> MutexGuard<'static, Labels> {
    static SEEN: OnceLock<Mutex<Labels>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(Labels::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What to save when another process may have saved since: `file`, with every path this process
/// changed (from `seen` to `ours`) as `ours` has it.
fn merged(seen: &Labels, ours: &Labels, mut file: Labels) -> Labels {
    for path in seen.map.keys().chain(ours.map.keys()) {
        let now = ours.map.get(path);
        if now == seen.map.get(path) {
            continue;
        }
        match now {
            Some(entry) => file.map.insert(path.clone(), entry.clone()),
            None => file.map.remove(path),
        };
    }
    file
}

/// Seconds since the Unix epoch, 0 if the clock is before it.
fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A comment as stored on a file line: backslash, tab and line breaks escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// The inverse of [`escape`]; an unknown escape keeps the character after the backslash.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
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
    /// Reads the file's text (version 2, or the older version 1). Bad lines are skipped; too
    /// many entries end the read.
    pub fn parse(text: &str) -> Self {
        let mut map = HashMap::new();
        let mut lines = text.lines();
        let v2 = match lines.next() {
            Some(MAGIC) => true,
            Some(MAGIC_V1) => false,
            _ => return Self::default(),
        };
        for line in lines {
            if map.len() >= MAX_ENTRIES {
                break;
            }
            let parsed = if v2 {
                Self::parse_v2(line)
            } else {
                Self::parse_v1(line)
            };
            if let Some((path, entry)) = parsed {
                map.insert(key(Path::new(path)), entry);
            }
        }
        Self { map }
    }

    fn parse_v1(line: &str) -> Option<(&str, Entry)> {
        let (colour, path) = line.split_once('\t')?;
        let colour = colour.parse::<u8>().ok()?;
        if !(1..=7).contains(&colour) || path.is_empty() || path.len() > MAX_PATH {
            return None;
        }
        Some((
            path,
            Entry {
                colour,
                ..Entry::default()
            },
        ))
    }

    /// `colour <tab> rating <tab> changed_at <tab> comment <tab> path`; the path is the rest of
    /// the line, so it may hold anything but a tab-free assumption does not apply to it.
    fn parse_v2(line: &str) -> Option<(&str, Entry)> {
        let mut parts = line.splitn(5, '\t');
        let colour = parts.next()?.parse::<u8>().ok().filter(|c| *c <= 7)?;
        let rating = match parts.next()? {
            "-" => None,
            text => clean_rating(Some(text.parse::<u8>().ok()?)),
        };
        // A time ahead of the clock (skew, or a forged file) would make ours win forever.
        let changed_at = parts.next()?.parse::<u64>().ok()?.min(now_secs());
        let comment = parts.next()?;
        let path = parts.next()?;
        if path.is_empty() || path.len() > MAX_PATH || comment.len() > MAX_COMMENT * 2 {
            return None;
        }
        let entry = Entry {
            colour,
            rating,
            comment: clean_comment(&unescape(comment)),
            changed_at,
        };
        (!entry.is_empty()).then_some((path, entry))
    }

    /// The file's text. Sorted, so a save of an unchanged table is the same bytes.
    pub fn render(&self) -> String {
        let mut rows: Vec<(&String, &Entry)> = self.map.iter().collect();
        rows.sort_by(|a, b| a.0.cmp(b.0));
        let mut out = String::with_capacity(16 + rows.len() * 48);
        out.push_str(MAGIC);
        out.push('\n');
        for (path, entry) in rows {
            // A path with a line break could forge another row; none is ever stored.
            if path.contains(['\n', '\r']) {
                continue;
            }
            let rating = entry
                .rating
                .map_or_else(|| "-".to_owned(), |r| r.to_string());
            let comment = entry.comment.as_deref().map(escape).unwrap_or_default();
            out.push_str(&format!(
                "{}\t{rating}\t{}\t{comment}\t{path}\n",
                entry.colour, entry.changed_at
            ));
        }
        out
    }

    /// The entry of `path`, if any of its fields is set.
    pub fn entry(&self, path: &Path) -> Option<Entry> {
        self.map.get(&key(path)).cloned()
    }

    /// The colour of `path`, 0 for none.
    pub fn get(&self, path: &Path) -> u8 {
        self.map.get(&key(path)).map_or(0, |e| e.colour)
    }

    /// The key `path` is stored under, if it can be stored.
    fn storable(path: &Path) -> Option<String> {
        let k = key(path);
        (!k.is_empty() && k.len() <= MAX_PATH && !k.contains(['\n', '\r', '\t'])).then_some(k)
    }

    /// Applies `change` to the entry of each path (a missing one starts empty), stamps a changed
    /// entry and drops an emptied one. True when anything changed.
    fn edit(&mut self, paths: &[PathBuf], mut change: impl FnMut(&mut Entry) -> bool) -> bool {
        let mut changed = false;
        for path in paths {
            let Some(k) = Self::storable(path) else {
                continue;
            };
            if self.map.len() >= MAX_ENTRIES && !self.map.contains_key(&k) {
                continue;
            }
            let mut entry = self.map.get(&k).cloned().unwrap_or_default();
            if !change(&mut entry) {
                continue;
            }
            changed = true;
            entry.changed_at = now_secs();
            if entry.is_empty() {
                self.map.remove(&k);
            } else {
                self.map.insert(k, entry);
            }
        }
        changed
    }

    /// Sets (1 to 7) or clears (0) the label of each path. Returns true when anything changed.
    pub fn set(&mut self, paths: &[PathBuf], colour: u8) -> bool {
        let colour = if (1..=7).contains(&colour) { colour } else { 0 };
        self.edit(paths, |e| {
            let was = e.colour;
            e.colour = colour;
            was != colour
        })
    }

    /// Sets (1 to 5 stars) or clears (`None`, 0) the rating of each path.
    pub fn set_rating(&mut self, paths: &[PathBuf], rating: Option<u8>) -> bool {
        let rating = clean_rating(rating);
        self.edit(paths, |e| {
            let was = e.rating;
            e.rating = rating;
            was != rating
        })
    }

    /// Sets or clears the comment of one path (cleaned and cut as [`clean_comment`] says).
    pub fn set_comment(&mut self, path: &Path, comment: Option<String>) -> bool {
        let comment = comment.as_deref().and_then(clean_comment);
        self.edit(&[path.to_path_buf()], |e| {
            let changed = e.comment != comment;
            e.comment.clone_from(&comment);
            changed
        })
    }

    /// After [`resolve`] said [`Resolution::TakeFile`]: the file's colour, rating and comment
    /// replace ours (a rating stays ours where files carry none), stamped with the file's mtime.
    pub fn take_file(&mut self, path: &Path, file: &ExternalMeta, file_mtime: Option<u64>) -> bool {
        let Some(k) = Self::storable(path) else {
            return false;
        };
        let mut entry = self.map.get(&k).cloned().unwrap_or_default();
        let before = entry.clone();
        entry.colour = colour_from_tags(&file.tags).unwrap_or(0);
        if FILES_CARRY_RATING {
            entry.rating = clean_rating(file.rating);
        }
        entry.comment = file.comment.as_deref().and_then(clean_comment);
        entry.changed_at = file_mtime
            .unwrap_or(0)
            .min(now_secs())
            .max(entry.changed_at);
        if entry == before {
            return false;
        }
        if entry.is_empty() {
            self.map.remove(&k);
        } else if self.map.len() < MAX_ENTRIES || self.map.contains_key(&k) {
            self.map.insert(k, entry);
        }
        true
    }

    /// After a write-through: moves `changed_at` up to the file's new mtime, so the file's own
    /// write does not later count as a newer change on the file.
    pub fn stamp(&mut self, path: &Path, file_mtime: u64) {
        if let Some(entry) = self.map.get_mut(&key(path)) {
            entry.changed_at = entry.changed_at.max(file_mtime.min(now_secs()));
        }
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
            if let Some(entry) = self.map.remove(old) {
                self.map
                    .insert(format!("{to}{}", &old[from.len()..]), entry);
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
        for entry in self.map.values() {
            counts[usize::from(entry.colour & 7)] += 1;
        }
        counts
    }

    /// Every path carrying `colour`, as the keys are stored (lower-cased on Windows).
    #[allow(dead_code, reason = "the search tag's hook")]
    pub fn paths_with(&self, colour: u8) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self
            .map
            .iter()
            .filter(|&(_, e)| e.colour == colour)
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
        Ok(bytes) => {
            let read = Labels::parse(&String::from_utf8_lossy(&bytes));
            seen().clone_from(&read);
            *store() = read;
        }
        Err(error) => tracing::debug!(%error, "labels file unreadable"),
    }
}

/// Writes the store to its file (temp file, then rename). Run it off the UI thread.
pub fn save() {
    let Some(path) = file_path() else { return };
    // Before the store is read, so that two saves of this process do not cross.
    let mut seen = seen();
    let ours = store().clone();
    write(&path, &mut seen, ours);
}

/// Writes `ours` to `path`, keeping what another process saved there, and remembers it in `seen`.
fn write(path: &Path, seen: &mut Labels, ours: Labels) {
    // Held from the read to the rename, so that another Disk Atlas cannot write in between.
    let _held = temp_file::hold(path);
    let small = std::fs::metadata(path).is_ok_and(|meta| meta.len() <= MAX_FILE);
    let text = match small.then(|| std::fs::read(path)) {
        Some(Ok(bytes)) => {
            let file = Labels::parse(&String::from_utf8_lossy(&bytes));
            merged(seen, &ours, file).render()
        }
        _ => ours.render(),
    };
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return;
    }
    let tmp = temp_file::beside(path);
    if std::fs::write(&tmp, text).is_ok() {
        match std::fs::rename(&tmp, path) {
            Ok(()) => *seen = ours,
            Err(_) => {
                let _ = std::fs::remove_file(&tmp);
            }
        }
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

/// The whole entry of `path`.
pub fn entry(path: &Path) -> Option<Entry> {
    store().entry(path)
}

/// Sets or clears the star rating of each path. True when anything changed (then [`save`] it).
pub fn set_rating(paths: &[PathBuf], rating: Option<u8>) -> bool {
    store().set_rating(paths, rating)
}

/// Sets or clears the comment of a path. True when anything changed (then [`save`] it).
pub fn set_comment(path: &Path, comment: Option<String>) -> bool {
    store().set_comment(path, comment)
}

/// See [`Labels::take_file`]. True when anything changed (then [`save`] it).
pub fn take_file(path: &Path, file: &ExternalMeta, file_mtime: Option<u64>) -> bool {
    store().take_file(path, file, file_mtime)
}

/// See [`Labels::stamp`].
pub fn stamp(path: &Path, file_mtime: u64) {
    store().stamp(path, file_mtime);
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
#[allow(dead_code, reason = "the search tag's hook")]
pub fn paths_with(colour: u8) -> Vec<PathBuf> {
    store().paths_with(colour)
}

/// What the app does with a file's own copy of the metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The file's values replace ours.
    TakeFile,
    /// Ours stand; `write` says the file differs and should be rewritten from ours.
    KeepOurs { write: bool },
    /// Both agree; nothing to do.
    Same,
}

/// The label colour a file's tags say: the first tag with a Finder colour index, else the first
/// whose name is a default label name.
pub fn colour_from_tags(tags: &[ExternalTag]) -> Option<u8> {
    tags.iter()
        .find_map(|t| t.colour.filter(|c| (1..=7).contains(c)))
        .or_else(|| tags.iter().find_map(|t| colour_named(&t.name)))
}

/// The tag list to write for a label: `existing` without any label-named tag, plus the label's
/// display name with its Finder colour index (when `colour` is 1 to 7).
pub fn tags_for(colour: u8, existing: &[ExternalTag]) -> Vec<ExternalTag> {
    let label = (1..=7).contains(&colour).then(|| name(colour));
    let mut out: Vec<ExternalTag> = existing
        .iter()
        .filter(|t| {
            colour_named(&t.name).is_none()
                && !label
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case(t.name.trim()))
        })
        .cloned()
        .collect();
    if let Some(label) = label {
        out.push(ExternalTag {
            name: label,
            colour: Some(colour),
        });
    }
    out
}

/// The conflict rule (spec 3.8): the file wins when its mtime is newer than our `changed_at`,
/// else ours wins. Values compared are colour, rating (0 is unset; not compared where files
/// carry none, [`FILES_CARRY_RATING`]) and comment; tags that are not label names do not count.
/// With nothing of ours, a file that carries any value wins.
///
/// A file that carries none of the three never wins (lead's call, S8 part b): a kind that
/// cannot store them (Windows reads a `.txt` as empty) and an editor's save-by-replace (which
/// drops xattrs) both look like that, and neither is the user clearing them. Clearing all three
/// in Finder or Dolphin therefore does not clear ours; clearing some of them does.
/// `KeepOurs { write: false }` is never returned today: values that agree give `Same`.
pub fn resolve(
    ours: Option<&Entry>,
    file: Option<&ExternalMeta>,
    file_mtime: Option<u64>,
) -> Resolution {
    let (f_colour, f_rating, f_comment) = file.map_or((0, None, None), |m| {
        (
            colour_from_tags(&m.tags).unwrap_or(0),
            clean_rating(m.rating),
            m.comment.as_deref().and_then(clean_comment),
        )
    });
    let (o_colour, o_rating, o_comment, o_at) = ours.map_or((0, None, None, 0), |e| {
        (e.colour, e.rating, e.comment.clone(), e.changed_at)
    });
    let (f_rating, o_rating) = if FILES_CARRY_RATING {
        (f_rating, o_rating)
    } else {
        (None, None)
    };
    if (f_colour, f_rating, &f_comment) == (o_colour, o_rating, &o_comment) {
        return Resolution::Same;
    }
    let file_blank = f_colour == 0 && f_rating.is_none() && f_comment.is_none();
    if ours.is_none() || (!file_blank && file_mtime.is_some_and(|m| m > o_at)) {
        return Resolution::TakeFile;
    }
    Resolution::KeepOurs { write: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn tag(name: &str, colour: Option<u8>) -> ExternalTag {
        ExternalTag {
            name: name.into(),
            colour,
        }
    }

    #[test]
    fn two_processes_saving_one_labels_file_keep_each_others_labels() {
        let dir = std::env::temp_dir().join(format!("disk-atlas-labels-{}", std::process::id()));
        let path = dir.join("labels");
        let [a, b, c] = ["a", "b", "c"].map(|name| dir.join(name));
        let colours = || {
            let saved = Labels::parse(&std::fs::read_to_string(&path).expect("saved"));
            [&a, &b, &c].map(|item| saved.get(item))
        };
        let set = |labels: &mut Labels, item: &PathBuf, colour: u8| {
            labels.set(std::slice::from_ref(item), colour);
        };
        // Each process: what it last read or wrote, and its store.
        let (mut app_seen, mut app) = (Labels::default(), Labels::default());
        set(&mut app, &a, 6);
        write(&path, &mut app_seen, app.clone());
        let (mut other_seen, mut other) = (app.clone(), app.clone());

        set(&mut app, &b, 4);
        write(&path, &mut app_seen, app.clone());
        set(&mut other, &c, 2);
        write(&path, &mut other_seen, other.clone());
        assert_eq!(colours(), [6, 4, 2]);

        set(&mut app, &a, 0);
        write(&path, &mut app_seen, app.clone());
        assert_eq!(colours(), [0, 4, 2]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_save_keeps_the_labels_another_process_set() {
        let [a, b, c] = ["a", "b", "c"].map(|name| std::env::temp_dir().join(name));
        let labelled = |paths: &[(&PathBuf, u8)]| {
            let mut labels = Labels::default();
            for (path, colour) in paths {
                labels.set(std::slice::from_ref(*path), *colour);
            }
            labels
        };
        let colours = |labels: &Labels| [&a, &b, &c].map(|path| labels.get(path));

        // This process added b; the other, c.
        let seen = labelled(&[(&a, 6)]);
        let ours = labelled(&[(&a, 6), (&b, 4)]);
        let file = labelled(&[(&a, 6), (&c, 2)]);
        assert_eq!(colours(&merged(&seen, &ours, file)), [6, 4, 2]);

        // This process removed a; the other had recoloured b, which it did not touch.
        let seen = labelled(&[(&a, 6), (&b, 4)]);
        let ours = labelled(&[(&b, 4)]);
        let file = labelled(&[(&a, 6), (&b, 7)]);
        assert_eq!(colours(&merged(&seen, &ours, file)), [0, 7, 0]);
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
            "{MAGIC_V1}\n9\t/bad-colour\nx\t/nan\n3\t\n3\t{}\nno tab\n4\t/ok\n",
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

    #[test]
    fn v1_file_still_loads_and_v2_round_trips() {
        let l = Labels::parse("DATLABELS 1\n6\t/a/b\n");
        assert_eq!(l.get(&p("/a/b")), 6);
        let mut l = Labels::default();
        let nasty = "line1\nline2\twith tab \\ backslash \\n literal";
        assert!(l.set(&[p("/a/b")], 3));
        assert!(l.set_rating(&[p("/a/b"), p("/c")], Some(4)));
        assert!(l.set_comment(&p("/c"), Some(nasty.into())));
        assert!(!l.set_comment(&p("/c"), Some(nasty.into())));
        let text = l.render();
        assert!(text.starts_with("DATLABELS 2\n"));
        let again = Labels::parse(&text);
        assert_eq!(again, l);
        assert_eq!(
            again.entry(&p("/c")).unwrap().comment.as_deref(),
            Some(nasty)
        );
        assert_eq!(again.get(&p("/c")), 0);
        // An entry with nothing set is dropped.
        assert!(l.set(&[p("/a/b")], 0));
        assert!(l.set_rating(&[p("/a/b")], None));
        assert!(l.entry(&p("/a/b")).is_none());
        assert!(l.entry(&p("/c")).unwrap().changed_at > 0);
    }

    #[test]
    fn hostile_v2_lines() {
        let long = "c".repeat(10_000);
        let text = format!(
            "{MAGIC}\n\
             0\t9\t5\t\t/clamped\n\
             0\tx\t5\t\t/bad-rating\n\
             0\t-\t5\t{long}\t/huge-comment\n\
             0\t-\t5\t\t/empty\n\
             8\t3\t5\t\t/bad-colour\n\
             1\t-\tx\t\t/bad-time\n\
             1\t-\t5\n\
             2\t-\t7\t\ta\tpath with tab\n"
        );
        let l = Labels::parse(&text);
        assert_eq!(l.entry(&p("/clamped")).unwrap().rating, Some(5));
        assert!(l.entry(&p("/bad-rating")).is_none());
        assert!(l.entry(&p("/huge-comment")).is_none());
        assert!(l.entry(&p("/empty")).is_none());
        assert!(l.entry(&p("/bad-colour")).is_none());
        assert!(l.entry(&p("/bad-time")).is_none());
        // The path is the rest of the line, so a tab inside it survives the read.
        assert_eq!(l.get(&p("a\tpath with tab")), 2);
        let mut l = Labels::default();
        let big = "é".repeat(5000);
        assert!(l.set_comment(&p("/x"), Some(big)));
        assert!(l.entry(&p("/x")).unwrap().comment.unwrap().len() <= MAX_COMMENT);
    }

    #[test]
    fn conflict_rule() {
        let ours = Entry {
            colour: 6,
            rating: Some(3),
            comment: Some("mine".into()),
            changed_at: 1000,
        };
        let same = ExternalMeta {
            tags: vec![tag("Red", Some(6)), tag("other", None)],
            rating: Some(3),
            comment: Some("mine".into()),
        };
        assert_eq!(
            resolve(Some(&ours), Some(&same), Some(5000)),
            Resolution::Same
        );
        let theirs = ExternalMeta {
            rating: Some(5),
            ..same.clone()
        };
        assert_eq!(
            resolve(Some(&ours), Some(&theirs), Some(2000)),
            Resolution::TakeFile
        );
        assert_eq!(
            resolve(Some(&ours), Some(&theirs), Some(500)),
            Resolution::KeepOurs { write: true }
        );
        assert_eq!(
            resolve(Some(&ours), Some(&theirs), None),
            Resolution::KeepOurs { write: true }
        );
        assert_eq!(resolve(None, Some(&theirs), Some(1)), Resolution::TakeFile);
        assert_eq!(resolve(None, None, None), Resolution::Same);
        assert_eq!(
            resolve(None, Some(&ExternalMeta::default()), Some(9)),
            Resolution::Same
        );
        // A blank file (cannot store, or saved by replace) never wins, however new.
        assert_eq!(
            resolve(Some(&ours), Some(&ExternalMeta::default()), Some(9999)),
            Resolution::KeepOurs { write: true }
        );
        assert_eq!(
            resolve(Some(&ours), None, Some(9999)),
            Resolution::KeepOurs { write: true }
        );
    }

    #[test]
    fn take_file_and_stamp() {
        let mut labels = Labels::default();
        let path = p("/x/a.jpg");
        labels.set(std::slice::from_ref(&path), 6);
        let file = ExternalMeta {
            tags: vec![tag("Blue", None)],
            rating: Some(4),
            comment: Some("theirs".into()),
        };
        assert!(labels.take_file(&path, &file, Some(1234)));
        let entry = labels.entry(&path).unwrap();
        assert_eq!(entry.colour, 4);
        assert_eq!(entry.comment.as_deref(), Some("theirs"));
        assert_eq!(entry.rating, FILES_CARRY_RATING.then_some(4));
        assert!(entry.changed_at >= 1234);
        assert!(!labels.take_file(&path, &file, Some(1234)));
        // A time far ahead of the clock is cut to now.
        labels.stamp(&path, u64::MAX);
        assert!(labels.entry(&path).unwrap().changed_at <= now_secs());
        // A future time in the file is cut on load too.
        let text = format!("{MAGIC}\n6\t-\t{}\t\t/x/b\n", u64::MAX);
        let loaded = Labels::parse(&text);
        assert!(loaded.entry(&p("/x/b")).unwrap().changed_at <= now_secs());
    }

    #[test]
    fn label_and_tags() {
        let existing = [tag("Work", None), tag("red", Some(6)), tag("Green", None)];
        assert_eq!(
            tags_for(4, &existing),
            vec![tag("Work", None), tag("Blue", Some(4))]
        );
        assert_eq!(tags_for(0, &existing), vec![tag("Work", None)]);
        assert_eq!(colour_from_tags(&existing), Some(6));
        assert_eq!(
            colour_from_tags(&[tag("Work", None), tag("green", None)]),
            Some(2)
        );
        assert_eq!(colour_from_tags(&[tag("Work", Some(0))]), None);
    }
}
