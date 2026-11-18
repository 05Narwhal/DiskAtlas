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

//! The installed themes: the two built-ins and the folders of `<config>/themes/` (`x2` 2.1).
//!
//! The folder is read at startup and then polled once a second on a background thread; a change
//! (a new, edited or removed theme) is re-validated off the UI thread and handed over whole. No
//! file-watcher dependency, and a theme being saved half-way only shows its last whole state.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use gpui::{App, Global};

use super::{
    Appearance,
    data::{
        DAY_ID, MAX_THEME_FILE, NIGHT_ID, ThemeData, ThemeSource, read_capped, resolve, valid_id,
    },
};

/// How often the themes folder is checked.
pub const POLL: Duration = Duration::from_secs(1);
/// Most user themes read; the rest are ignored.
pub const MAX_THEMES: usize = 64;

/// The folder of the user's themes: `<config>/themes`. `None` when there is no config folder.
pub fn themes_dir() -> Option<PathBuf> {
    crate::state::settings::config_dir(crate::state::settings::Os::current(), |name| {
        std::env::var_os(name)
    })
    .map(|dir| dir.join("themes"))
}

/// Reads `<dir>/<id>/theme.toml`.
pub struct FsSource {
    pub dir: PathBuf,
}

impl ThemeSource for FsSource {
    fn read(&self, id: &str) -> Option<(String, Option<PathBuf>)> {
        if !valid_id(id) {
            return None;
        }
        let folder = self.dir.join(id);
        let bytes = read_capped(&folder.join("theme.toml"), MAX_THEME_FILE).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        Some((text, Some(folder)))
    }
}

/// The installed themes, a GPUI global.
#[derive(Clone)]
pub struct Library {
    /// The built-ins first (`day`, `night`), then the user's by name.
    pub themes: Vec<Arc<ThemeData>>,
    /// Theme folders that could not be loaded, with why: (folder name, reason).
    pub errors: Vec<(String, String)>,
    /// Changes whenever the folder's contents do.
    pub signature: u64,
}

impl Global for Library {}

impl Library {
    /// Just the two built-ins.
    pub fn builtins() -> Self {
        Self {
            themes: vec![
                Arc::new(ThemeData::builtin(Appearance::Day)),
                Arc::new(ThemeData::builtin(Appearance::Night)),
            ],
            errors: Vec::new(),
            signature: 0,
        }
    }

    /// The theme `id`, if installed.
    pub fn get(&self, id: &str) -> Option<&Arc<ThemeData>> {
        self.themes.iter().find(|theme| theme.meta.id == id)
    }

    /// The themes that can fill `slot`, built-ins first.
    pub fn for_slot(&self, slot: Appearance) -> impl Iterator<Item = &Arc<ThemeData>> {
        self.themes
            .iter()
            .filter(move |theme| theme.meta.appearance == slot)
    }

    /// Reads every theme folder of `dir`. Blocking: run it off the UI thread, or at startup.
    pub fn scan(dir: &Path) -> Self {
        let mut library = Self::builtins();
        let source = FsSource {
            dir: dir.to_owned(),
        };
        let mut ids: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        ids.sort();
        let mut user = Vec::new();
        for id in ids.into_iter().take(MAX_THEMES) {
            if id == DAY_ID || id == NIGHT_ID {
                library
                    .errors
                    .push((id, "that name belongs to a built-in theme".to_owned()));
                continue;
            }
            if !valid_id(&id) {
                library.errors.push((
                    id,
                    "folder names use letters, digits, - and _ only".to_owned(),
                ));
                continue;
            }
            // A folder without a theme file is not a theme (a scratch folder, a store download in progress).
            if !dir.join(&id).join("theme.toml").is_file() {
                continue;
            }
            match resolve(&id, &source) {
                Ok(data) => user.push(Arc::new(data)),
                Err(why) => library.errors.push((id, why)),
            }
        }
        user.sort_by_key(|theme| theme.meta.name.to_lowercase());
        library.themes.extend(user);
        library.signature = signature(dir);
        library
    }
}

/// A hash of every file name, size and modification time that can change a theme: the folder
/// itself, each theme's `theme.toml`, and its `fonts/` and `icons/` files.
pub fn signature(dir: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    let stamp = |path: &Path, hasher: &mut DefaultHasher| {
        path.hash(hasher);
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            meta.len().hash(hasher);
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .hash(hasher);
        }
    };
    stamp(dir, &mut hasher);
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    folders.sort();
    for folder in folders.into_iter().take(MAX_THEMES * 2) {
        stamp(&folder, &mut hasher);
        stamp(&folder.join("theme.toml"), &mut hasher);
        for sub in ["fonts", "icons"] {
            let sub = folder.join(sub);
            stamp(&sub, &mut hasher);
            let mut files: Vec<PathBuf> = std::fs::read_dir(&sub)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            files.sort();
            for file in files.into_iter().take(128) {
                stamp(&file, &mut hasher);
            }
        }
    }
    hasher.finish()
}

/// Starts the once-a-second check of the themes folder. A change installs the new library and
/// re-applies the theme.
pub fn watch(cx: &mut App) {
    let Some(dir) = themes_dir() else { return };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            let known = cx.update(|cx| cx.try_global::<Library>().map(|l| l.signature));
            let known = known.ok().flatten().unwrap_or(0);
            let folder = dir.clone();
            let fresh = cx
                .background_executor()
                .spawn(async move { (signature(&folder) != known).then(|| Library::scan(&folder)) })
                .await;
            if let Some(library) = fresh {
                let done = cx.update(|cx| super::install_library(library, cx));
                if done.is_err() {
                    return;
                }
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("disk-atlas-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_finds_themes_and_reports_broken_ones() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("good")).unwrap();
        std::fs::write(
            dir.join("good/theme.toml"),
            "schema = 1\nname = \"Good\"\nextends = \"night\"\n[colors]\nmark = \"#336699\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("broken")).unwrap();
        std::fs::write(dir.join("broken/theme.toml"), "schema = [").unwrap();
        std::fs::create_dir_all(dir.join("night")).unwrap();
        std::fs::write(dir.join("night/theme.toml"), "schema = 1").unwrap();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::create_dir_all(dir.join("bad name")).unwrap();
        // A file where a folder is expected, and a huge theme file, are ignored or refused.
        std::fs::write(dir.join("stray.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join("huge")).unwrap();
        std::fs::write(dir.join("huge/theme.toml"), vec![b'#'; 70 * 1024]).unwrap();

        let library = Library::scan(&dir);
        let names: Vec<&str> = library.themes.iter().map(|t| t.meta.id.as_str()).collect();
        assert_eq!(names, ["day", "night", "good"]);
        let bad: Vec<&str> = library.errors.iter().map(|(id, _)| id.as_str()).collect();
        for id in ["broken", "night", "bad name", "huge"] {
            assert!(bad.contains(&id), "{id} in {bad:?}");
        }
        assert!(!bad.contains(&"empty"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_signature_follows_edits() {
        let dir = temp_dir("sig");
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/theme.toml"), "schema = 1").unwrap();
        let before = signature(&dir);
        assert_eq!(before, signature(&dir));
        std::fs::write(
            dir.join("a/theme.toml"),
            "schema = 1\nname = \"A longer file\"",
        )
        .unwrap();
        assert_ne!(before, signature(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn icons_and_fonts_load_with_their_checks() {
        let dir = temp_dir("assets");
        let theme = dir.join("art");
        std::fs::create_dir_all(theme.join("icons")).unwrap();
        std::fs::create_dir_all(theme.join("fonts")).unwrap();
        std::fs::write(theme.join("theme.toml"), "schema = 1\n").unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M0 0h16v16H0z"/></svg>"#;
        std::fs::write(theme.join("icons/folder.svg"), svg).unwrap();
        std::fs::write(theme.join("icons/not-an-icon.svg"), svg).unwrap();
        std::fs::write(theme.join("icons/back.svg"), "<svg").unwrap();
        std::fs::write(theme.join("icons/close.svg"), vec![b' '; 300 * 1024]).unwrap();
        std::fs::write(theme.join("fonts/fake.ttf"), b"this is not a font").unwrap();

        let library = Library::scan(&dir);
        let data = library.get("art").expect("loads");
        assert_eq!(
            data.icons.overrides.keys().collect::<Vec<_>>(),
            ["icons/folder.svg"]
        );
        assert!(data.fonts.files.is_empty());
        assert_eq!(data.warnings.len(), 4, "{:?}", data.warnings);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
