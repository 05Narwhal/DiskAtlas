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

//! Which folders of a volume belong to a category by where they are (design `y4-app.md` §12.2).
//!
//! The rules are plain values made from an [`Env`] (the user's folders, as the system names them),
//! so they are tested without a disk. Only the per-volume rules read the volume's root folder, once,
//! to find the files and folders that are named by pattern (`.Trash-1000`).

use std::fs;
use std::path::{Path, PathBuf};

use super::{Category, within};

/// A folder whose whole contents go to `category`, unless a deeper rule says otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub path: PathBuf,
    pub category: Category,
}

/// The folders the rules are made from.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub home: Option<PathBuf>,
    /// The temp folder of this user (`%TEMP%`, `$TMPDIR`).
    pub temp: Option<PathBuf>,
    /// `%SystemRoot%`.
    pub windows: Option<PathBuf>,
    /// `%ProgramFiles%` and `%ProgramFiles(x86)%`.
    pub program_files: Vec<PathBuf>,
    /// `%LOCALAPPDATA%`.
    pub local_data: Option<PathBuf>,
    /// `~/Library/Caches` or `$XDG_CACHE_HOME`.
    pub cache_home: Option<PathBuf>,
    /// The folders Disk Atlas keeps its own data in (the app passes them: this crate does not know
    /// the app's layout).
    pub own: Vec<PathBuf>,
}

impl Env {
    /// The folders of this process's user.
    pub fn current(own: Vec<PathBuf>) -> Self {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        Self {
            home: var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }),
            temp: Some(std::env::temp_dir()),
            windows: if cfg!(windows) {
                var("SystemRoot")
            } else {
                None
            },
            program_files: ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
                .iter()
                .filter(|_| cfg!(windows))
                .filter_map(|name| var(name))
                .collect(),
            local_data: if cfg!(windows) {
                var("LOCALAPPDATA")
            } else {
                None
            },
            cache_home: if cfg!(target_os = "macos") {
                var("HOME").map(|home| home.join("Library").join("Caches"))
            } else if cfg!(unix) {
                var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache")))
            } else {
                None
            },
            own,
        }
    }
}

/// The rules for the volume at `root`, from `env`; rules for folders on another volume are left
/// out. Windows rules apply on Windows, the others elsewhere (a Windows volume mounted on Linux
/// has no rules but the volume's own bin and Disk Atlas's).
pub fn rules_for(root: &Path, env: &Env) -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut push = |path: PathBuf, category: Category| {
        if within(&path, root) && !within(root, &path) {
            rules.push(Rule { path, category });
        }
    };
    let home = env.home.as_deref();
    if cfg!(windows) {
        let at = |name: &str| root.join(name);
        for name in ["Program Files", "Program Files (x86)"] {
            push(at(name), Category::Apps);
        }
        for dir in &env.program_files {
            push(dir.clone(), Category::Apps);
        }
        if let Some(local) = &env.local_data {
            push(local.join("Programs"), Category::Apps);
            push(local.join("Temp"), Category::TempCaches);
            push(
                local.join("Microsoft").join("Windows").join("INetCache"),
                Category::TempCaches,
            );
        }
        for name in ["Windows", "Recovery", "$WinREAgent", "$Windows.~BT"] {
            push(at(name), Category::System);
        }
        if let Some(windows) = &env.windows {
            push(windows.clone(), Category::System);
            push(windows.join("Temp"), Category::TempCaches);
        }
        push(at("$Recycle.Bin"), Category::RecycleBins);
    } else {
        for dir in [
            "/Applications",
            "/opt",
            "/snap",
            "/var/lib/flatpak",
            "/var/lib/snapd",
        ] {
            push(PathBuf::from(dir), Category::Apps);
        }
        if let Some(home) = home {
            push(home.join("Applications"), Category::Apps);
            push(
                home.join(".local").join("share").join("flatpak"),
                Category::Apps,
            );
            push(home.join("snap"), Category::Apps);
        }
        for dir in [
            "/System", "/Library", "/usr", "/var", "/bin", "/sbin", "/lib", "/lib64", "/etc",
            "/boot", "/private",
        ] {
            push(PathBuf::from(dir), Category::System);
        }
        for dir in ["/tmp", "/var/tmp", "/var/cache", "/private/var/folders"] {
            push(PathBuf::from(dir), Category::TempCaches);
        }
        if let Some(home) = home {
            push(home.join(".Trash"), Category::RecycleBins);
            push(
                home.join(".local").join("share").join("Trash"),
                Category::RecycleBins,
            );
        }
        // A volume's own bins: `.Trashes` (macOS) and `.Trash-<uid>` (freedesktop).
        push(root.join(".Trashes"), Category::RecycleBins);
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten().take(4096) {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with(".Trash-") {
                    push(entry.path(), Category::RecycleBins);
                }
            }
        }
    }
    if let Some(temp) = &env.temp {
        push(temp.clone(), Category::TempCaches);
    }
    if let Some(cache) = &env.cache_home {
        push(cache.clone(), Category::TempCaches);
    }
    for dir in &env.own {
        push(dir.clone(), Category::DiskAtlas);
    }
    rules
}

/// The single files of the volume's root that belong to System, with their sizes: the paging and
/// hibernation files. One directory read; sizes come from the entries, which Windows answers even
/// for a file the system holds open.
pub fn system_files(root: &Path) -> Vec<(Category, u64)> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .take(4096)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            matches!(
                name.as_str(),
                "pagefile.sys" | "hiberfil.sys" | "swapfile.sys"
            )
        })
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| (Category::System, meta.len()))
        .collect()
}
