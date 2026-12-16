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

//! The sidebar's "More places" (`x3-polish-speed-formats.md` Z12, 2.3): places that are hidden
//! until the user adds them in the customizer. Known folders, Windows Libraries and WSL distros
//! are found here; Frequent folders and Recent files come from the app's own history, kept as
//! two settings lists (`history.folders`, `history.files`, one `count|last|path` line each).
//!
//! Everything read from a file or a setting is hostile text: lines are length-capped, lists are
//! capped, and a line that does not parse is dropped.

use std::path::{Path, PathBuf};

use gpui::App;

use crate::state::settings::Settings;
use crate::theme::Icon;

/// The setting that holds the ids of the extras the user added (the same text format as the
/// hidden list: ids separated by commas).
pub const EXTRAS_KEY: &str = "sidebar.extras";
/// The settings list of visited folders.
pub const FOLDERS_KEY: &str = "history.folders";
/// The settings list of files opened (Quick Look, Open with).
pub const FILES_KEY: &str = "history.files";

/// The id of the Frequent folders group.
pub const FREQUENT: &str = "freq";
/// The id of the Recent files group.
pub const RECENT: &str = "recent";
/// How many rows each history group shows.
pub const GROUP_ROWS: usize = 5;

/// The folders the history remembers; the least visited and oldest go first.
const MAX_FOLDERS: usize = 200;
/// The files the history remembers, newest first.
const MAX_FILES: usize = 40;
/// The longest path a history line keeps.
const MAX_PATH: usize = 1024;
/// The most Libraries and distros listed.
const MAX_FOUND: usize = 32;
/// A `.library-ms` file is a few hundred bytes; more than this is not one.
const MAX_LIBRARY_BYTES: u64 = 64 * 1024;

/// One place the user can add to the sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct Extra {
    /// What names it across runs, in the extras setting.
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub icon: Icon,
}

// ---- history ----

/// One line of a history list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    pub count: u32,
    /// Seconds since the epoch.
    pub last: u64,
    pub path: String,
}

impl Visit {
    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(3, '|');
        let count = parts.next()?.parse().ok()?;
        let last = parts.next()?.parse().ok()?;
        let path = parts.next()?;
        valid_path(path).then(|| Self {
            count,
            last,
            path: path.to_owned(),
        })
    }

    fn line(&self) -> String {
        format!("{}|{}|{}", self.count, self.last, self.path)
    }
}

fn valid_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= MAX_PATH && !path.contains(['\n', '\r', '\0'])
}

fn visits(list: &[String]) -> Vec<Visit> {
    list.iter().filter_map(|line| Visit::parse(line)).collect()
}

fn same(a: &str, b: &str) -> bool {
    crate::state::pins::same(a, b)
}

/// `list` after a visit to the folder `path` at `now`: its count goes up and it is dated now. A
/// full list drops the entry with the lowest count, the oldest of those.
pub fn record_folder(list: &[String], path: &str, now: u64) -> Vec<String> {
    if !valid_path(path) {
        return list.to_vec();
    }
    let mut all = visits(list);
    match all.iter_mut().find(|visit| same(&visit.path, path)) {
        Some(visit) => {
            visit.count = visit.count.saturating_add(1);
            visit.last = now;
        }
        None => {
            if all.len() >= MAX_FOLDERS {
                all.sort_by_key(|v| std::cmp::Reverse((v.count, v.last)));
                all.truncate(MAX_FOLDERS - 1);
            }
            all.push(Visit {
                count: 1,
                last: now,
                path: path.to_owned(),
            });
        }
    }
    all.iter().map(Visit::line).collect()
}

/// `list` after the file `path` was opened at `now`: newest first, once each, capped.
pub fn record_file(list: &[String], path: &str, now: u64) -> Vec<String> {
    if !valid_path(path) {
        return list.to_vec();
    }
    let mut all: Vec<Visit> = visits(list)
        .into_iter()
        .filter(|visit| !same(&visit.path, path))
        .collect();
    all.insert(
        0,
        Visit {
            count: 1,
            last: now,
            path: path.to_owned(),
        },
    );
    all.truncate(MAX_FILES);
    all.iter().map(Visit::line).collect()
}

/// The `limit` most visited folders: by count, then by how recently.
pub fn frequent(list: &[String], limit: usize) -> Vec<String> {
    let mut all = visits(list);
    all.sort_by_key(|v| std::cmp::Reverse((v.count, v.last)));
    all.into_iter().take(limit).map(|v| v.path).collect()
}

/// The `limit` folders visited last, newest first.
pub fn recent_folders(list: &[String], limit: usize) -> Vec<String> {
    recent(list, limit)
}

/// The `limit` files opened last, newest first.
pub fn recent(list: &[String], limit: usize) -> Vec<String> {
    let mut all = visits(list);
    all.sort_by_key(|visit| std::cmp::Reverse(visit.last));
    all.into_iter().take(limit).map(|v| v.path).collect()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Counts a visit to the host folder `path`. A drive root is not counted, nor is a visit in the
/// file picker.
pub fn note_folder(cx: &mut App, path: &Path) {
    if path.parent().is_none() || crate::picker::active().is_some() {
        return;
    }
    let list = record_folder(
        Settings::get(cx).list_of(FOLDERS_KEY),
        &path.display().to_string(),
        now(),
    );
    Settings::set_list(cx, FOLDERS_KEY, list);
}

/// Notes that the file `path` was opened.
pub fn note_file(cx: &mut App, path: &Path) {
    if crate::picker::active().is_some() {
        return;
    }
    let list = record_file(
        Settings::get(cx).list_of(FILES_KEY),
        &path.display().to_string(),
        now(),
    );
    Settings::set_list(cx, FILES_KEY, list);
}

// ---- places ----

/// The Windows Libraries' first folder from the text of a `.library-ms` file: the first `<url>`,
/// either a path or `knownfolder:{GUID}` (resolved by `known`).
pub fn library_target(xml: &str, known: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let start = xml.find("<url>")? + "<url>".len();
    let end = start + xml.get(start..)?.find("</url>")?;
    let url = xml
        .get(start..end)?
        .trim()
        .replace("&amp;", "&")
        .replace("&apos;", "'");
    if url.len() > MAX_PATH || url.contains(['\n', '\r', '\0']) {
        return None;
    }
    if let Some(guid) = url.strip_prefix("knownfolder:") {
        return known(guid);
    }
    let path = PathBuf::from(&url);
    path.is_absolute().then_some(path)
}

/// The places found on this machine, for the customizer to offer: known folders the default
/// pins do not already hold, and Windows Libraries. Reads the disk; run it on a background
/// thread.
pub fn discover() -> Vec<Extra> {
    use crate::state::pins::{self, Known};
    let mut found = Vec::new();
    for (known, dir) in pins::known_dirs() {
        let (id, name, icon) = match known {
            Known::Music => ("k:music", "Music", Icon::Music),
            Known::Videos => ("k:videos", "Videos", Icon::Videos),
            _ => continue,
        };
        if dir.is_dir() {
            found.push(Extra {
                id: id.into(),
                name: name.into(),
                path: dir.clone(),
                icon,
            });
        }
    }
    if let Some(dir) =
        crate::platform::shell::known_folder("{4C5C32FF-BB9D-43B0-B5B4-2D72E54EAAA4}")
        && dir.is_dir()
    {
        found.push(Extra {
            id: "k:savedgames".into(),
            name: "Saved Games".into(),
            path: dir,
            icon: Icon::FolderPin,
        });
    }
    // A library that is just a known folder already listed (Music, Videos) adds nothing.
    for library in libraries() {
        let path = library.path.display().to_string();
        if !found
            .iter()
            .any(|have| crate::state::pins::same(&have.path.display().to_string(), &path))
        {
            found.push(library);
        }
    }
    found
}

/// The Windows Libraries (`%APPDATA%\Microsoft\Windows\Libraries\*.library-ms`).
fn libraries() -> Vec<Extra> {
    if !cfg!(target_os = "windows") {
        return Vec::new();
    }
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let dir = PathBuf::from(appdata).join(r"Microsoft\Windows\Libraries");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten().take(MAX_FOUND * 2) {
        let path = entry.path();
        let is_library = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("library-ms"));
        let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        if !is_library
            || entry
                .metadata()
                .map_or(true, |meta| meta.len() > MAX_LIBRARY_BYTES)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(target) =
            library_target(&text, &|guid| crate::platform::shell::known_folder(guid))
            && target.is_dir()
        {
            found.push(Extra {
                id: format!("lib:{name}"),
                name: format!("{name} library"),
                path: target,
                icon: Icon::Documents,
            });
        }
        if found.len() == MAX_FOUND {
            break;
        }
    }
    found.sort_by_key(|d| d.name.to_lowercase());
    found
}

/// The WSL distros Windows lists under `\\wsl.localhost`. Slow when WSL has to wake up: run it on
/// a background thread, and only after the first paint.
pub fn wsl_distros() -> Vec<Extra> {
    if !cfg!(target_os = "windows") {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(r"\\wsl.localhost") else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(MAX_FOUND)
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            // Docker's own helper distros are not places to browse.
            if name.is_empty() || name.len() > 128 || name.starts_with("docker-desktop") {
                return None;
            }
            Some(Extra {
                id: format!("wsl:{name}"),
                path: entry.path(),
                name,
                icon: Icon::Terminal,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_count_up_and_the_list_stays_capped() {
        let mut list = Vec::new();
        list = record_folder(&list, "C:\\a", 10);
        list = record_folder(&list, "C:\\b", 20);
        list = record_folder(&list, "C:\\a", 30);
        assert_eq!(frequent(&list, 5), ["C:\\a", "C:\\b"]);
        for n in 0..(MAX_FOLDERS * 2) {
            list = record_folder(&list, &format!("C:\\f{n}"), 100 + n as u64);
        }
        assert!(list.len() <= MAX_FOLDERS);
        // The twice-visited folder outlived the flood of single visits.
        assert_eq!(frequent(&list, 1), ["C:\\a"]);
        // A path no line can hold is refused.
        assert_eq!(record_folder(&list, &"x".repeat(5000), 1), list);
    }

    #[test]
    fn recent_files_are_newest_first_once_each_and_hostile_lines_are_dropped() {
        let mut list = Vec::new();
        for (n, path) in ["a.txt", "b.txt", "a.txt"].iter().enumerate() {
            list = record_file(&list, path, n as u64);
        }
        assert_eq!(recent(&list, 5), ["a.txt", "b.txt"]);
        let junk = vec![
            "".into(),
            "x|y|z".into(),
            "1|2".into(),
            "1|2|".into(),
            format!("1|2|{}", "p".repeat(5000)),
            "99999999999|1|C:\\ok".into(),
            "3|4|C:\\fine".into(),
        ];
        assert_eq!(frequent(&junk, 9), ["C:\\fine"]);
    }

    #[test]
    fn library_files_give_their_first_folder() {
        let known = |guid: &str| (guid == "{G}").then(|| PathBuf::from("C:\\Music"));
        let xml = "<a><simpleLocation><url> knownfolder:{G} </url></simpleLocation></a>";
        assert_eq!(
            library_target(xml, &known),
            Some(PathBuf::from("C:\\Music"))
        );
        let path = "<url>C:\\Tom &amp; Jerry</url><url>D:\\x</url>";
        let got = library_target(path, &known);
        assert_eq!(
            got.as_deref(),
            cfg!(windows).then_some(Path::new("C:\\Tom & Jerry"))
        );
        // No url, an unclosed one, a relative path, an unknown folder: nothing.
        for text in ["", "<url>", "<url>rel</url>", "<url>knownfolder:{X}</url>"] {
            assert_eq!(library_target(text, &known), None, "{text}");
        }
    }
}
