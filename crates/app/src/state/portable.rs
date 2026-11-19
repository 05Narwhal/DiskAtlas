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

//! Writing to a phone or camera (`x2-look-reach-preview.md` 3.6): the handle a portable source
//! keeps for its writes, and the words and rules around them. Only Windows has the WPD backend;
//! elsewhere the handle cannot exist, so the rest of the app needs no `cfg`.

use std::path::PathBuf;
#[cfg(windows)]
use std::sync::Arc;

use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::NodeId;

/// What a copy to a device did, for the transfer queue.
#[derive(Debug, Default, Clone, Copy)]
pub struct CopiedIn {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub skipped_links: u64,
    pub skipped_names: u64,
}

/// How a copy to a device is going, after every chunk sent.
#[derive(Debug, Clone, Copy)]
pub struct CopyingIn {
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub files_done: u64,
}

/// The write side of one storage of a phone or camera.
#[derive(Clone)]
pub struct PortableWriter {
    #[cfg(windows)]
    fs: Arc<crate::platform::wpd::WpdFs>,
    #[cfg(not(windows))]
    never: std::convert::Infallible,
}

impl std::fmt::Debug for PortableWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PortableWriter")
    }
}

impl PartialEq for PortableWriter {
    #[cfg(windows)]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.fs, &other.fs)
    }

    #[cfg(not(windows))]
    fn eq(&self, _: &Self) -> bool {
        match self.never {}
    }
}

impl Eq for PortableWriter {}

#[cfg(windows)]
impl PortableWriter {
    /// The writer of an opened storage.
    pub fn new(fs: Arc<crate::platform::wpd::WpdFs>) -> Self {
        Self { fs }
    }
}

impl PortableWriter {
    /// The storage takes new files and folders.
    pub fn writable(&self) -> bool {
        #[cfg(windows)]
        {
            self.fs.writable()
        }
        #[cfg(not(windows))]
        match self.never {}
    }

    /// The storage lets objects be deleted.
    pub fn can_delete(&self) -> bool {
        #[cfg(windows)]
        {
            self.fs.can_delete()
        }
        #[cfg(not(windows))]
        match self.never {}
    }

    /// Makes the folder `name` in `dir`. Blocking.
    pub fn create_folder(&self, dir: NodeId, name: &str) -> Result<NodeId, Error> {
        #[cfg(windows)]
        {
            self.fs.create_folder(dir, name)
        }
        #[cfg(not(windows))]
        {
            let _ = (dir, name);
            match self.never {}
        }
    }

    /// Deletes `nodes` for good. Blocking.
    pub fn delete(&self, nodes: &[NodeId]) -> Result<(), Error> {
        #[cfg(windows)]
        {
            self.fs.delete(nodes)
        }
        #[cfg(not(windows))]
        {
            let _ = nodes;
            match self.never {}
        }
    }

    /// Copies host files and folders into `dir`; `progress` returns false to cancel. Blocking.
    pub fn copy_in(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        progress: &dyn Fn(CopyingIn) -> bool,
    ) -> Result<CopiedIn, Error> {
        #[cfg(windows)]
        {
            self.fs
                .copy_in(dir, sources, &|p| {
                    progress(CopyingIn {
                        bytes_done: p.bytes_done,
                        total_bytes: p.total_bytes,
                        files_done: p.files_done,
                    })
                })
                .map(|report| CopiedIn {
                    files: report.files,
                    folders: report.folders,
                    bytes: report.bytes,
                    skipped_links: report.skipped_links,
                    skipped_names: report.skipped_names,
                })
        }
        #[cfg(not(windows))]
        {
            let _ = (dir, sources, progress);
            match self.never {}
        }
    }
}

/// Why a read-only storage greys New folder and Paste.
pub const READ_ONLY_WRITE: &str = "This storage is read-only";
/// Why a storage that does not allow deleting greys Delete.
pub const READ_ONLY_DELETE: &str = "This storage does not allow deleting";

/// The first of `base`, `base (2)`, `base (3)`... that `taken` does not claim.
pub fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_owned();
    }
    (2u32..)
        .map(|n| format!("{base} ({n})"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| base.to_owned())
}

/// The question and the detail of the alert before a delete on a device. It always asks: there
/// is no Recycle Bin and no undo there.
pub fn delete_prompt(names: &[String], storage: &str) -> (String, &'static str) {
    let what = match names {
        [one] => format!("\u{201c}{one}\u{201d}"),
        many => format!("{} items", many.len()),
    };
    (
        format!("Delete {what} from {storage}?"),
        "This cannot be undone.",
    )
}

/// The footer line of a finished delete or a refusal that names the storage.
pub fn read_only_notice(storage: &str) -> String {
    format!("{storage} is read-only: nothing can be added to it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_folder_takes_the_first_free_name() {
        let taken = |name: &str| matches!(name, "New folder" | "New folder (2)");
        assert_eq!(free_name("New folder", taken), "New folder (3)");
        assert_eq!(free_name("New folder", |_| false), "New folder");
    }

    #[test]
    fn the_delete_question_names_the_item_or_counts_and_the_storage() {
        let one = delete_prompt(&["DCIM".into()], "Internal storage");
        assert_eq!(one.0, "Delete \u{201c}DCIM\u{201d} from Internal storage?");
        assert_eq!(one.1, "This cannot be undone.");
        let many = delete_prompt(&["a".into(), "b".into(), "c".into()], "SD card");
        assert_eq!(many.0, "Delete 3 items from SD card?");
    }
}
