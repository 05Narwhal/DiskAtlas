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

//! Host-side planning shared by the writers to phones and cameras (`wpd.rs` on Windows, `ios.rs`
//! everywhere): names a device accepts, free names, and the bounded walk of a host tree to copy.
//! Pure: nothing here talks to a device.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use disk_atlas_lib::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};

/// Longest name sent to a device, in UTF-16 units.
pub(crate) const MAX_DEVICE_NAME_UNITS: usize = 255;

/// Tries for a free "name (n)".
pub(crate) const MAX_NAME_TRIES: u32 = 1000;

pub(crate) fn limit_error(what: &'static str, limit: u64) -> Error {
    Corruption::new(
        "portable device",
        Location::Unspecified,
        CorruptKind::LimitExceeded { what, limit },
    )
    .into()
}

pub(crate) fn fold(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

/// Why `name` cannot be sent to a device as a file or folder name, or `Ok` when it can. Devices
/// are stricter than the host: no path characters, no wildcards, no control characters.
pub(crate) fn check_device_name(name: &str) -> std::result::Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("the name is empty");
    }
    if name == "." || name == ".." {
        return Err("the name is reserved");
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err("the name has a character a device does not take");
    }
    if name.encode_utf16().count() > MAX_DEVICE_NAME_UNITS {
        return Err("the name is too long");
    }
    Ok(())
}

/// `name`, or the first free "name (2)", "name (3)" and so on (the number goes before the last
/// dot of a file name, as `ops::unique_name` does). `taken` holds folded names. `None` after
/// [`MAX_NAME_TRIES`] tries. Every candidate passes [`check_device_name`].
pub(crate) fn free_name(taken: &HashSet<String>, name: &str) -> Option<String> {
    free_name_by(taken, name, fold)
}

/// [`free_name`] where `key` says which names a volume holds to be one; `taken` holds keys.
pub(crate) fn free_name_by(
    taken: &HashSet<String>,
    name: &str,
    key: fn(&str) -> String,
) -> Option<String> {
    if !taken.contains(&key(name)) {
        return Some(name.to_owned());
    }
    let (base, extension) = name.split_at(crate::ops::stem_len(name));
    (2..=MAX_NAME_TRIES)
        .map(|n| format!("{base} ({n}){extension}"))
        .find(|candidate| !taken.contains(&key(candidate)) && check_device_name(candidate).is_ok())
}

/// One thing to copy: a file or a folder, and the planned folder it goes in (`None`: the target).
#[derive(Debug)]
pub(crate) struct PlanItem {
    pub(crate) parent: Option<usize>,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) is_dir: bool,
    pub(crate) size: u64,
    /// Set for a symbolic link or junction that is made again (see [`plan_sources_with_links`]).
    pub(crate) link: Option<super::host_facts::HostLink>,
}

/// What a copy will do, worked out (and bounded) before anything is written. A folder comes
/// before what is in it.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub(crate) items: Vec<PlanItem>,
    pub(crate) bytes: u64,
    pub(crate) files: u64,
    pub(crate) folders: u64,
    pub(crate) skipped_links: u64,
    pub(crate) skipped_names: u64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PlanLimits {
    pub(crate) max_children: usize,
    pub(crate) max_total: usize,
    pub(crate) max_depth: usize,
}

/// True for a symlink or any other reparse point (junctions, OneDrive placeholders).
#[cfg(windows)]
pub(crate) fn is_link(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    md.file_type().is_symlink() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// True for a symlink.
#[cfg(not(windows))]
pub(crate) fn is_link(md: &std::fs::Metadata) -> bool {
    md.file_type().is_symlink()
}

pub(crate) fn host_error(op: &'static str, path: &Path, e: io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op,
            path: path.to_path_buf(),
        },
        e,
    )
}

impl Plan {
    pub(crate) fn add(&mut self, item: PlanItem, limits: PlanLimits) -> Result<usize> {
        if self.items.len() >= limits.max_total {
            return Err(limit_error("entries in one copy", limits.max_total as u64));
        }
        if item.is_dir {
            self.folders += 1;
        } else {
            self.files += 1;
            self.bytes = self
                .bytes
                .checked_add(item.size)
                .ok_or_else(|| limit_error("bytes in one copy", u64::MAX))?;
        }
        self.items.push(item);
        Ok(self.items.len() - 1)
    }
}

/// Walks `sources` on the host. Symlinks and reparse points are skipped and counted; so are
/// names a device would not take. The walk is bounded by `limits`, an error when one is passed.
pub(crate) fn plan_sources(sources: &[PathBuf], limits: PlanLimits) -> Result<Plan> {
    plan_sources_with_links(sources, limits, false)
}

/// As [`plan_sources`]; with `links` a symbolic link or junction becomes an item with `link` set
/// (a volume that can store links makes it again) instead of being skipped. Any other reparse
/// point is still skipped.
pub(crate) fn plan_sources_with_links(
    sources: &[PathBuf],
    limits: PlanLimits,
    links: bool,
) -> Result<Plan> {
    let host_link = |md: &std::fs::Metadata, path: &Path| {
        (links && is_link(md))
            .then(|| super::host_facts::link(path))
            .flatten()
    };
    let mut plan = Plan::default();
    // (folder on the host, its index in the plan, its depth): each folder is walked once.
    let mut stack: Vec<(PathBuf, usize, usize)> = Vec::new();
    for source in sources {
        let md = std::fs::symlink_metadata(source).map_err(|e| host_error("reading", source, e))?;
        let link = host_link(&md, source);
        if link.is_none() && (is_link(&md) || !(md.is_dir() || md.is_file())) {
            plan.skipped_links += 1;
            continue;
        }
        let Some(name) = source.file_name().and_then(|n| n.to_str()) else {
            plan.skipped_names += 1;
            continue;
        };
        if check_device_name(name).is_err() {
            plan.skipped_names += 1;
            continue;
        }
        let index = plan.add(
            PlanItem {
                parent: None,
                name: name.to_owned(),
                path: source.clone(),
                is_dir: md.is_dir(),
                size: if md.is_dir() || link.is_some() {
                    0
                } else {
                    md.len()
                },
                link,
            },
            limits,
        )?;
        if md.is_dir() {
            stack.push((source.clone(), index, 0));
        }
    }
    // Bounded: every folder is pushed once, and the plan stops at `max_total` entries.
    while let Some((dir, index, depth)) = stack.pop() {
        if depth > limits.max_depth {
            return Err(limit_error("folder depth", limits.max_depth as u64));
        }
        let mut children: Vec<(String, PathBuf, std::fs::Metadata)> = Vec::new();
        let mut seen = 0usize;
        for entry in std::fs::read_dir(&dir).map_err(|e| host_error("listing", &dir, e))? {
            seen += 1;
            if seen > limits.max_children {
                return Err(limit_error(
                    "entries in one folder",
                    limits.max_children as u64,
                ));
            }
            let entry = entry.map_err(|e| host_error("listing", &dir, e))?;
            let md = entry
                .metadata()
                .map_err(|e| host_error("reading", &entry.path(), e))?;
            match entry.file_name().into_string() {
                Ok(name) => {
                    let path = disk_atlas_lib::fs::native::exact_path(entry.path());
                    children.push((name, path, md));
                }
                Err(_) => plan.skipped_names += 1,
            }
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));
        let mut taken: HashSet<String> = HashSet::new();
        let mut subfolders = Vec::new();
        for (name, path, md) in children {
            let link = host_link(&md, &path);
            if link.is_none() && (is_link(&md) || !(md.is_dir() || md.is_file())) {
                plan.skipped_links += 1;
                continue;
            }
            if check_device_name(&name).is_err() || !taken.insert(fold(&name)) {
                plan.skipped_names += 1;
                continue;
            }
            let is_dir = md.is_dir() && link.is_none();
            let child = plan.add(
                PlanItem {
                    parent: Some(index),
                    name,
                    path: path.clone(),
                    is_dir,
                    size: if is_dir || link.is_some() {
                        0
                    } else {
                        md.len()
                    },
                    link,
                },
                limits,
            )?;
            if is_dir {
                subfolders.push((path, child, depth + 1));
            }
        }
        stack.extend(subfolders.into_iter().rev());
    }
    Ok(plan)
}

/// How a copy to a device is going, for the progress callback of [`WpdFs::copy_in`] and `IosFs::copy_in`.
pub(crate) struct CopyInProgress<'a> {
    /// Bytes of file data sent so far.
    pub bytes_done: u64,
    /// Bytes of file data in the whole copy.
    pub total_bytes: u64,
    /// Files finished.
    pub files_done: u64,
    /// The name being copied (as it is on the device).
    #[allow(dead_code)] // Not shown yet: the footer counts items and bytes.
    pub current: &'a str,
}

/// What [`WpdFs::copy_in`] and `IosFs::copy_in` did.
#[derive(Debug, Default)]
pub(crate) struct CopyInReport {
    /// The top-level names as created on the device.
    pub names: Vec<String>,
    /// Files copied.
    pub files: u64,
    /// Folders created.
    pub folders: u64,
    /// Bytes of file data copied.
    pub bytes: u64,
    /// Symlinks, reparse points and special files left out.
    pub skipped_links: u64,
    /// Items left out because a device cannot take their name.
    pub skipped_names: u64,
    /// Items copied without some of their extended attributes, named streams or resource fork
    /// (a copy from one volume to another).
    pub without_extras: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn make_link(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }

    #[cfg(unix)]
    fn make_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[test]
    fn device_names_are_checked() {
        assert!(check_device_name("IMG_0001.jpg").is_ok());
        assert!(check_device_name("Ferien 2026 (2)").is_ok());
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a:b",
            "a*",
            "a?",
            "a\"b",
            "<a>",
            "a|b",
            "tab\there",
            "nul\0",
            "bell\x07",
        ] {
            assert!(check_device_name(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(check_device_name(&"x".repeat(255)).is_ok());
        assert!(check_device_name(&"x".repeat(256)).is_err());
        // 128 astral characters are 256 UTF-16 units.
        assert!(check_device_name(&"\u{1F600}".repeat(128)).is_err());
        assert!(check_device_name(&"\u{1F600}".repeat(127)).is_ok());
    }

    #[test]
    fn free_names_count_up_before_the_extension() {
        let mut taken: HashSet<String> = HashSet::new();
        assert_eq!(free_name(&taken, "a.txt").as_deref(), Some("a.txt"));
        taken.insert(fold("a.txt"));
        assert_eq!(free_name(&taken, "A.TXT").as_deref(), Some("A (2).TXT"));
        taken.insert(fold("a (2).txt"));
        assert_eq!(free_name(&taken, "a.txt").as_deref(), Some("a (3).txt"));
        taken.insert(fold("folder"));
        assert_eq!(free_name(&taken, "folder").as_deref(), Some("folder (2)"));
        // A leading dot is not an extension.
        taken.insert(fold(".git"));
        assert_eq!(free_name(&taken, ".git").as_deref(), Some(".git (2)"));
        // Every try taken: no name.
        for n in 2..=MAX_NAME_TRIES {
            taken.insert(fold(&format!("full ({n})")));
        }
        taken.insert(fold("full"));
        assert_eq!(free_name(&taken, "full"), None);
    }

    #[test]
    fn host_walk_is_planned_and_bounded() {
        let root = std::env::temp_dir().join(format!("atlas-upload-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tree = root.join("top");
        std::fs::create_dir_all(tree.join("b").join("deep")).unwrap();
        std::fs::write(tree.join("b.txt"), b"12345").unwrap();
        std::fs::write(tree.join("a.txt"), b"123").unwrap();
        std::fs::write(tree.join("b").join("c.bin"), b"1234567").unwrap();
        // A link, when this process may make one without elevation.
        let linked = make_link(&tree.join("a.txt"), &tree.join("link.txt"));
        let loose = root.join("loose.txt");
        std::fs::write(&loose, b"ab").unwrap();
        let limits = PlanLimits {
            max_children: 100,
            max_total: 100,
            max_depth: 8,
        };
        let plan = plan_sources(&[tree.clone(), loose.clone()], limits).unwrap();
        let names: Vec<&str> = plan.items.iter().map(|i| i.name.as_str()).collect();
        // Folders come before their contents; siblings are sorted.
        assert_eq!(names[0], "top");
        let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(pos("top") < pos("a.txt") && pos("a.txt") < pos("b") && pos("b") < pos("c.bin"));
        assert!(pos("b") < pos("deep"));
        assert_eq!(plan.files, 4);
        assert_eq!(plan.folders, 3);
        assert_eq!(plan.bytes, 3 + 5 + 7 + 2);
        assert_eq!(plan.skipped_links, u64::from(linked));
        assert!(plan.items[pos("c.bin")].parent == Some(pos("b")));
        // Caps are errors, checked before anything is written.
        let few = PlanLimits {
            max_total: 3,
            ..limits
        };
        assert!(plan_sources(std::slice::from_ref(&tree), few).is_err());
        let narrow = PlanLimits {
            max_children: 2,
            ..limits
        };
        assert!(plan_sources(std::slice::from_ref(&tree), narrow).is_err());
        let shallow = PlanLimits {
            max_depth: 0,
            ..limits
        };
        assert!(plan_sources(std::slice::from_ref(&tree), shallow).is_err());
        // A missing source is an error, not a skip.
        assert!(plan_sources(&[root.join("missing")], limits).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
