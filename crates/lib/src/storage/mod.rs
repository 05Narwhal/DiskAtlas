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

//! Where a volume's space goes (Y4 U6, design `y4-app.md` §12.1 to §12.3), for Settings, Storage.
//!
//! The numbers come from what exists: the folder-size tree of a host volume
//! ([`HostSizes`](crate::sizes::HostSizes), which streams, never follows links and keeps bytes per
//! kind) answers "how many bytes of each kind are inside this folder". Nothing here walks a disk of
//! its own. A [`Breakdown`] is category algebra over those subtree totals:
//!
//! - [`rules`] says which folders belong to a category by where they are (Apps, System, Temp and
//!   caches, Recycle Bins, Disk Atlas);
//! - the bytes of a rule folder go to its category, less those of the rule folders nested inside it
//!   (the most specific rule wins, each byte is counted once);
//! - what no rule folder holds goes to a category by its kind ([`kind_category`]);
//! - Free is the volume's free space, and Other takes what neither a rule nor a kind explains
//!   (unreadable folders, file system metadata, slack), so the parts add up to the volume.
//!
//! [`scan`] drives a tree to the end and reports the breakdown as it grows. Blocking; call it from a
//! background task.

// The numbers here are byte counts from our own folder tree, added with saturating arithmetic, and
// the arrays are indexed by `Category::index` (13 slots) or by positions found in the same vector;
// no on-disk length or offset is used. The one file format, `saved`, is checked by hand.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod rules;
pub mod saved;
pub mod scan;

use std::path::Path;

use crate::search::kind::KindClass;
use crate::sizes::ClassBytes;

pub use rules::{Env, Rule, rules_for};
pub use saved::Saved;
pub use scan::{Biggest, Progress, Scanned, biggest, scan_host, scan_index};

/// One part of the Storage bar.
///
/// The discriminants are stored in saved results: never renumber them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Category {
    Apps = 0,
    Documents = 1,
    Pictures = 2,
    Movies = 3,
    Music = 4,
    Archives = 5,
    DiskImages = 6,
    System = 7,
    TempCaches = 8,
    RecycleBins = 9,
    DiskAtlas = 10,
    Other = 11,
    Free = 12,
}

impl Category {
    /// Every category, in discriminant order (the order of [`Breakdown::bytes`]).
    pub const ALL: [Category; 13] = [
        Category::Apps,
        Category::Documents,
        Category::Pictures,
        Category::Movies,
        Category::Music,
        Category::Archives,
        Category::DiskImages,
        Category::System,
        Category::TempCaches,
        Category::RecycleBins,
        Category::DiskAtlas,
        Category::Other,
        Category::Free,
    ];

    pub const fn index(self) -> usize {
        self as u8 as usize
    }

    /// The category of a stored discriminant.
    pub fn from_index(index: usize) -> Option<Category> {
        Self::ALL.get(index).copied()
    }

    pub const fn label(self) -> &'static str {
        match self {
            Category::Apps => "Apps",
            Category::Documents => "Documents",
            Category::Pictures => "Pictures",
            Category::Movies => "Movies",
            Category::Music => "Music",
            Category::Archives => "Archives",
            Category::DiskImages => "Disk images",
            Category::System => "System",
            Category::TempCaches => "Temp and caches",
            Category::RecycleBins => "Recycle Bins",
            Category::DiskAtlas => "Disk Atlas",
            Category::Other => "Other",
            Category::Free => "Free",
        }
    }
}

/// The category a file of kind `class` goes to when no location rule claims it: Documents (text,
/// office, PDF and code), Pictures, Movies, Music, Archives and Disk images by kind, anywhere.
/// An application outside an Apps location (a portable program, an installer in Downloads), a
/// font and a 3D model are Other.
pub const fn kind_category(class: KindClass) -> Category {
    match class {
        KindClass::Document | KindClass::Code => Category::Documents,
        KindClass::Image => Category::Pictures,
        KindClass::Video => Category::Movies,
        KindClass::Audio => Category::Music,
        KindClass::Archive => Category::Archives,
        KindClass::DiskImage => Category::DiskImages,
        KindClass::Other
        | KindClass::Folder
        | KindClass::Application
        | KindClass::Font
        | KindClass::Model => Category::Other,
    }
}

/// Where one volume's space goes. Plain numbers, `Copy`, saved as they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Breakdown {
    /// Bytes per [`Category`], at [`Category::index`]. Free is the volume's free space; the other
    /// parts add up to `capacity - free`, unless `over` is not 0.
    pub bytes: [u64; 13],
    /// The volume's size in bytes (0 when the system could not tell).
    pub capacity: u64,
    /// Bytes counted beyond what the volume says it uses: one file reached through several hard
    /// links (Windows' component store) counts once per name. 0 when the parts fit.
    pub over: u64,
    /// The tree did not cover every folder (a folder past its limit, one that could not be read).
    pub partial: bool,
}

impl Breakdown {
    /// The bytes of `category`.
    pub fn of(&self, category: Category) -> u64 {
        self.bytes.get(category.index()).copied().unwrap_or(0)
    }

    /// The breakdown with the parts shrunk to what the system calls used, when they counted more
    /// (`over` is not 0): every part but Free times `used / (used + over)`, rounded down, `over`
    /// then 0. A breakdown that fits is returned as it is. Shown as "about" by the page, since the
    /// split between categories is then proportional, not exact.
    pub fn scaled(&self) -> Breakdown {
        if self.over == 0 || self.capacity == 0 {
            return *self;
        }
        let used = u128::from(self.capacity.saturating_sub(self.of(Category::Free)));
        let counted = used.saturating_add(u128::from(self.over));
        let mut out = *self;
        for category in Category::ALL.into_iter().filter(|&c| c != Category::Free) {
            let part = u128::from(self.of(category));
            let scaled = part.saturating_mul(used).checked_div(counted).unwrap_or(0);
            out.bytes[category.index()] = u64::try_from(scaled).unwrap_or(u64::MAX);
        }
        out.over = 0;
        out
    }

    /// Everything but Free: what the volume uses.
    pub fn used(&self) -> u64 {
        Category::ALL
            .iter()
            .filter(|&&c| c != Category::Free)
            .fold(0u64, |sum, &c| sum.saturating_add(self.of(c)))
    }
}

/// The sizes of the folders of one volume: what a [`Breakdown`] is computed from. Implemented by
/// the host tree; a test makes one from numbers.
pub trait Measured {
    /// Bytes per kind inside `dir`, everything below it included, or `None` when `dir` is not in
    /// the tree (never reached, gone).
    fn classes_of(&self, dir: &Path) -> Option<ClassBytes>;
}

fn sub(a: &ClassBytes, b: &ClassBytes) -> ClassBytes {
    let mut out = *a;
    for (x, y) in out.by_class.iter_mut().zip(b.by_class.iter()) {
        *x = x.saturating_sub(*y);
    }
    out.system = out.system.saturating_sub(b.system);
    out
}

fn add(a: &mut ClassBytes, b: &ClassBytes) {
    for (x, y) in a.by_class.iter_mut().zip(b.by_class.iter()) {
        *x = x.saturating_add(*y);
    }
    a.system = a.system.saturating_add(b.system);
}

/// Components of `path`, for "is inside" and depth.
fn depth(path: &Path) -> usize {
    path.components().count()
}

/// Whether `inner` is `outer` or below it (case-insensitive on Windows and macOS, as their file
/// systems are).
pub(crate) fn within(inner: &Path, outer: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        let mut a = inner.components();
        for o in outer.components() {
            match a.next() {
                Some(i)
                    if i.as_os_str().to_string_lossy().to_lowercase()
                        == o.as_os_str().to_string_lossy().to_lowercase() => {}
                _ => return false,
            }
        }
        true
    } else {
        inner.starts_with(outer)
    }
}

/// The breakdown of the volume at `root`, from its tree.
///
/// `rules` are the folders that go to a category by where they are (see [`rules_for`]); a rule
/// folder the tree does not hold is skipped. `files` are single files that belong to a category
/// (`pagefile.sys` is System) as `(category, bytes)`; they are taken out of the kind they would have counted as.
/// `capacity` and `free` are the volume's (0 when unknown). `partial` is carried into the result.
pub fn breakdown(
    tree: &dyn Measured,
    root: &Path,
    rules: &[Rule],
    files: &[(Category, u64)],
    capacity: u64,
    free: u64,
    partial: bool,
) -> Breakdown {
    let mut remainder = tree.classes_of(root).unwrap_or_default();
    let mut bytes = [0u64; 13];
    // Rule folders in the tree, shallowest first; the same path twice keeps the first.
    let mut found: Vec<(&Rule, ClassBytes)> = rules
        .iter()
        .filter(|rule| within(&rule.path, root) && !within(root, &rule.path))
        .filter_map(|rule| tree.classes_of(&rule.path).map(|c| (rule, c)))
        .collect();
    found.sort_by_key(|(rule, _)| depth(&rule.path));
    found.dedup_by(|b, a| within(&a.0.path, &b.0.path) && within(&b.0.path, &a.0.path));
    // The nearest rule folder above each one: `found` is shallowest first, so the nearest is the
    // last earlier one that holds it.
    let parents: Vec<Option<usize>> = (0..found.len())
        .map(|i| {
            (0..i)
                .rev()
                .find(|&j| within(&found[i].0.path, &found[j].0.path))
        })
        .collect();
    let mut effective: Vec<ClassBytes> = found.iter().map(|(_, c)| *c).collect();
    let mut top = ClassBytes::default();
    for (i, parent) in parents.iter().enumerate() {
        match parent {
            Some(p) => {
                let child = found[i].1;
                if let Some(slot) = effective.get_mut(*p) {
                    *slot = sub(slot, &child);
                }
            }
            None => add(&mut top, &found[i].1),
        }
    }
    for ((rule, _), own) in found.iter().zip(&effective) {
        let slot = &mut bytes[rule.category.index()];
        *slot = slot.saturating_add(own.total());
    }
    remainder = sub(&remainder, &top);
    // Single files: out of the Other kind, into their category.
    for &(category, len) in files {
        let other = &mut remainder.by_class[usize::from(KindClass::Other.bits())];
        let take = len.min(*other);
        *other -= take;
        let slot = &mut bytes[category.index()];
        *slot = slot.saturating_add(take);
    }
    for class in KindClass::ALL {
        let slot = &mut bytes[kind_category(class).index()];
        *slot = slot.saturating_add(remainder.of(class));
    }
    bytes[Category::System.index()] =
        bytes[Category::System.index()].saturating_add(remainder.system);
    // Other takes what nothing explains; Free is the volume's.
    let counted = bytes.iter().fold(0u64, |sum, b| sum.saturating_add(*b));
    let used = capacity.saturating_sub(free);
    let mut over = 0;
    if capacity > 0 {
        if counted <= used {
            let slot = &mut bytes[Category::Other.index()];
            *slot = slot.saturating_add(used - counted);
        } else {
            over = counted - used;
        }
    }
    bytes[Category::Free.index()] = free;
    Breakdown {
        bytes,
        capacity,
        over,
        partial,
    }
}

#[cfg(test)]
mod tests;
