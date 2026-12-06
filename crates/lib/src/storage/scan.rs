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

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::rules::{self, Env};
use super::{Breakdown, Measured, breakdown};
use crate::io::space::volume_space;
use crate::search::Index;
use crate::search::kind::KindClass;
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
        // While the tree grows, what it has not reached yet is unmeasured, not "Other": the
        // breakdown is made without a capacity (nothing fills the gap) and the capacity put back.
        let mut counted = breakdown(
            tree,
            root,
            &rules,
            &files,
            if done { capacity } else { 0 },
            free,
            partial,
        );
        counted.capacity = capacity;
        let progress = Progress {
            breakdown: counted,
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

/// The folders of a finished search index, answered from its entries: no disk is read.
struct IndexTree<'a> {
    index: &'a Index,
    root: &'a Path,
    /// Folder paths already found, so a rule folder below another one starts from its parent.
    found: RefCell<HashMap<PathBuf, Option<u32>>>,
}

impl IndexTree<'_> {
    /// The entry of the folder `dir` (a path under the volume's root).
    fn entry_of(&self, dir: &Path) -> Option<u32> {
        if let Some(known) = self.found.borrow().get(dir) {
            return *known;
        }
        let at = if super::within(self.root, dir) {
            Some(self.index.view_root())
        } else {
            let parent = self.entry_of(dir.parent()?)?;
            let name = dir.file_name()?.to_string_lossy();
            let below = self.index.subtree(parent);
            let ignore_case = cfg!(any(windows, target_os = "macos"));
            (below.start.saturating_add(1)..below.end).find(|&entry| {
                self.index.parent(entry) == Some(parent)
                    && self.index.is_folder(entry)
                    && if ignore_case {
                        self.index.name(entry).to_lowercase() == name.to_lowercase()
                    } else {
                        self.index.name(entry) == name
                    }
            })
        };
        self.found.borrow_mut().insert(dir.to_path_buf(), at);
        at
    }
}

impl Measured for IndexTree<'_> {
    fn classes_of(&self, dir: &Path) -> Option<ClassBytes> {
        let at = self.entry_of(dir)?;
        let totals = self.index.kind_totals(at);
        let mut classes = ClassBytes::default();
        for class in KindClass::ALL {
            if let Some(slot) = classes.by_class.get_mut(usize::from(class.bits())) {
                *slot = totals.get(class).0;
            }
        }
        Some(classes)
    }
}

/// The breakdown of the volume at `root` from its finished search index, in one pass over the
/// index: the answer a walk of the disk would take minutes to give. `index` must hold file sizes
/// (an index built in this process does; one from the index service has none). The result is
/// final (`done`), and not `partial`.
pub fn scan_index(index: &Index, root: &Path, env: &Env) -> Progress {
    let (capacity, free) = volume_space(root).unwrap_or((0, 0));
    let rules = rules::rules_for(root, env);
    let files = rules::system_files(root);
    let tree = IndexTree {
        index,
        root,
        found: RefCell::new(HashMap::new()),
    };
    let breakdown = breakdown(&tree, root, &rules, &files, capacity, free, false);
    Progress {
        breakdown,
        files: index.kind_totals(index.view_root()).total_files(),
        done: true,
    }
}

/// The biggest files and folders of one category on a volume: what a click on its row shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Biggest {
    /// Files, largest first, with the full path.
    pub files: Vec<(PathBuf, u64)>,
    /// Folders, largest first: the folders directly inside the category's location folders
    /// (Program Files, the temp folders, the bins), so a category by kind has none.
    pub folders: Vec<(PathBuf, u64)>,
}

/// Keeps the `limit` largest of what is pushed.
struct Top {
    limit: usize,
    heap: std::collections::BinaryHeap<std::cmp::Reverse<(u64, u32)>>,
}

impl Top {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            heap: std::collections::BinaryHeap::new(),
        }
    }

    fn push(&mut self, bytes: u64, entry: u32) {
        if self.limit == 0 {
            return;
        }
        if self.heap.len() < self.limit {
            self.heap.push(std::cmp::Reverse((bytes, entry)));
        } else if self.heap.peek().is_some_and(|small| small.0.0 < bytes) {
            self.heap.pop();
            self.heap.push(std::cmp::Reverse((bytes, entry)));
        }
    }

    /// Largest first.
    fn into_sorted(self) -> Vec<(u64, u32)> {
        let mut all: Vec<(u64, u32)> = self.heap.into_iter().map(|r| r.0).collect();
        all.sort_by_key(|&(bytes, entry)| (std::cmp::Reverse(bytes), entry));
        all
    }
}

/// The path of entry `i` of `index`, from the volume's `root`.
fn path_of(index: &Index, root: &Path, i: u32) -> PathBuf {
    let mut path = root.to_path_buf();
    for (_, name) in index.crumbs(i).into_iter().skip(1) {
        path.push(name);
    }
    path
}

/// The `limit` biggest files, and for a category that is a place the `limit` biggest folders
/// inside its location folders, of `category` on the volume at `root`, from its finished index. A
/// category by kind is the files of its kinds anywhere (a file inside a location folder of another
/// category is counted by both lists: the list is a guide to the big things, the bar is exact).
/// Linear in the index; call it off the UI thread.
pub fn biggest(
    index: &Index,
    root: &Path,
    env: &Env,
    category: super::Category,
    limit: usize,
) -> Biggest {
    let tree = IndexTree {
        index,
        root,
        found: RefCell::new(HashMap::new()),
    };
    let places: Vec<u32> = rules::rules_for(root, env)
        .iter()
        .filter(|rule| rule.category == category)
        .filter_map(|rule| tree.entry_of(&rule.path))
        .collect();
    let mut files = Top::new(limit);
    let mut folders = Top::new(limit);
    let mut take_files = |range: std::ops::Range<u32>, wanted: &dyn Fn(KindClass) -> bool| {
        for i in range {
            let Some(entry) = index.entry(i) else {
                continue;
            };
            if entry.kind != crate::fs::NodeKind::File {
                continue;
            }
            if let Some(bytes) = entry.size.filter(|_| wanted(index.kind_class(i))) {
                files.push(bytes, i);
            }
        }
    };
    if places.is_empty() {
        take_files(index.subtree(index.view_root()), &|class| {
            super::kind_category(class) == category
        });
    } else {
        for &place in &places {
            let range = index.subtree(place);
            take_files(range.clone(), &|_| true);
            for child in range.start.saturating_add(1)..range.end {
                if index.parent(child) == Some(place) && index.is_folder(child) {
                    folders.push(index.kind_totals(child).total_bytes(), child);
                }
            }
        }
    }
    let named = |top: Top| -> Vec<(PathBuf, u64)> {
        top.into_sorted()
            .into_iter()
            .filter(|&(bytes, _)| bytes > 0)
            .map(|(bytes, i)| (path_of(index, root, i), bytes))
            .collect()
    };
    Biggest {
        files: named(files),
        folders: named(folders),
    }
}
