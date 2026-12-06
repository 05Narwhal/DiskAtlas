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

//! Driving a host volume's folder-size tree to the end and reporting the breakdown as it grows.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::rules::{self, Env};
use super::{Breakdown, Measured, breakdown};
use crate::io::space::volume_space;
use crate::sizes::{ClassBytes, HostSizes, Priority, SizeState};

/// How often the breakdown is worked out again while the tree grows.
pub const TICK: Duration = Duration::from_millis(150);

impl Measured for HostSizes {
    fn classes_of(&self, dir: &Path) -> Option<ClassBytes> {
        self.knows(dir).then(|| self.classes(dir))
    }
}

/// How far a scan has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub breakdown: Breakdown,
    /// Files seen so far.
    pub files: u64,
    /// The tree reached every folder: `breakdown` is final.
    pub done: bool,
}

/// A finished scan.
pub type Scanned = Progress;

/// Measures the volume at `root` with `tree` (a tree for `root`: the app's, already measured, or a
/// private one) and calls `on_progress` every [`TICK`] with the breakdown so far, and once with the
/// final one. Returns `None` when `cancel` was set.
///
/// A tree that already holds the volume answers at once. Rule folders are queued first so the
/// parts that are known by place fill in early. Blocking.
pub fn scan_host(
    tree: &HostSizes,
    root: &Path,
    env: &Env,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&Progress),
) -> Option<Scanned> {
    let (capacity, free) = volume_space(root).unwrap_or((0, 0));
    let rules = rules::rules_for(root, env);
    let files = rules::system_files(root);
    tree.request(root, Priority::Background);
    for rule in &rules {
        if std::fs::metadata(&rule.path).is_ok_and(|m| m.is_dir()) {
            tree.request(&rule.path, Priority::Listed);
        }
    }
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let (totals, done, partial) = match tree.state(root) {
            SizeState::Unknown => (Default::default(), false, false),
            SizeState::Running(t) => (t, false, false),
            SizeState::Exact(t) => (t, true, false),
            SizeState::AtLeast(t) => (t, true, true),
        };
        let progress = Progress {
            breakdown: breakdown(tree, root, &rules, &files, capacity, free, partial),
            files: totals.files,
            done,
        };
        on_progress(&progress);
        if done {
            return Some(progress);
        }
        std::thread::sleep(TICK);
    }
}
