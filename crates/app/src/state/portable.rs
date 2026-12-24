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
//! keeps for its writes, and the words and rules around them. WPD exists only on Windows; the
//! iPhone backend (AFC, 3.7) everywhere. The rest of the app needs no `cfg`.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;

use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::bin_items::{BinEntry, Clash, Restored};
use disk_atlas_lib::fs::ntfs::security::below::{Below, BelowReport};
use disk_atlas_lib::fs::{FileSystem, NodeId};

use super::hfs_writer::HfsWriter;
use crate::platform::ios::IosFs;
use crate::platform::upload::CopyInProgress;

/// What a copy to a device did, for the transfer queue.
#[derive(Debug, Default, Clone, Copy)]
pub struct CopiedIn {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub skipped_links: u64,
    pub skipped_names: u64,
    /// Items copied without some attributes, named streams or a resource fork.
    pub without_extras: u64,
}

/// How a copy to a device is going, after every chunk sent.
#[derive(Debug, Clone, Copy)]
pub struct CopyingIn {
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub files_done: u64,
}

/// The write side of one storage of a phone or camera: a WPD storage (Windows) or an iPhone's
/// Media or Apps volume over AFC (every platform, `x2-look-reach-preview.md` 3.7).
#[derive(Clone)]
pub struct PortableWriter {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    #[cfg(windows)]
    Wpd(Arc<crate::platform::wpd::WpdFs>),
    Ios(Arc<IosFs>),
    /// A volume of a disk or image mounted for writing: HFS, HFS+ or HFSX
    /// (`x9-hfs-write.md` section 9).
    Hfs(Arc<HfsWriter>),
}

impl std::fmt::Debug for PortableWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PortableWriter")
    }
}

impl PartialEq for PortableWriter {
    fn eq(&self, other: &Self) -> bool {
        match (&self.backend, &other.backend) {
            #[cfg(windows)]
            (Backend::Wpd(a), Backend::Wpd(b)) => Arc::ptr_eq(a, b),
            (Backend::Ios(a), Backend::Ios(b)) => Arc::ptr_eq(a, b),
            (Backend::Hfs(a), Backend::Hfs(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for PortableWriter {}

/// Calls the same method on whichever backend the writer holds (both have the same API).
macro_rules! each {
    ($self:expr, $fs:ident => $call:expr) => {
        match &$self.backend {
            #[cfg(windows)]
            Backend::Wpd($fs) => $call,
            Backend::Ios($fs) => $call,
            Backend::Hfs($fs) => $call,
        }
    };
}

impl PortableWriter {
    /// The writer of an opened WPD storage.
    #[cfg(windows)]
    pub fn new(fs: Arc<crate::platform::wpd::WpdFs>) -> Self {
        Self {
            backend: Backend::Wpd(fs),
        }
    }

    /// The writer of an opened iPhone or iPad volume.
    pub fn ios(fs: Arc<IosFs>) -> Self {
        Self {
            backend: Backend::Ios(fs),
        }
    }

    /// The writer of a volume mounted for writing; `None` when `fs` has no write side.
    pub fn hfs(fs: Arc<dyn FileSystem>) -> Option<Self> {
        HfsWriter::new(fs).map(|writer| Self {
            backend: Backend::Hfs(Arc::new(writer)),
        })
    }

    /// The filesystem of a volume's writer; `None` for a phone or camera.
    pub fn volume_fs(&self) -> Option<&Arc<dyn FileSystem>> {
        match &self.backend {
            Backend::Hfs(writer) => Some(writer.fs()),
            _ => None,
        }
    }

    /// True for a volume of a disk or image (as opposed to a phone or camera storage).
    pub fn is_volume(&self) -> bool {
        matches!(self.backend, Backend::Hfs(_))
    }

    /// Items can be renamed (a phone or camera has no rename).
    pub fn can_rename(&self) -> bool {
        self.is_volume()
    }

    /// Renames `node`, called `old` in `parent`, to `name` there. Blocking.
    pub fn rename(&self, node: NodeId, parent: NodeId, old: &str, name: &str) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.rename_item(parent, old, node, parent, name),
            _ => Err(Error::unsupported("renaming on this storage")),
        }
    }

    /// Checks `name` as a name in `parent` without writing. Only a volume checks; a phone or
    /// camera takes any name until it is sent.
    pub fn check_name(&self, parent: NodeId, name: &str) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.check_name(parent, name),
            _ => Ok(()),
        }
    }

    /// [`HfsWriter::check_rename`]: [`Self::check_name`], where a change of case is no clash.
    pub fn check_rename(&self, parent: NodeId, old: &str, name: &str) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.check_rename(parent, old, name),
            _ => Ok(()),
        }
    }

    /// Writes everything out and marks a volume cleanly unmounted (nothing to do for a phone or
    /// camera). Blocking: never from the UI thread.
    pub fn close(&self) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.close(),
            _ => Ok(()),
        }
    }

    /// [`HfsWriter::close_if_idle`] for a volume; nothing for a phone or camera. Blocking.
    pub fn close_if_idle(&self, idle: std::time::Duration) -> Result<bool, Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.close_if_idle(idle),
            _ => Ok(false),
        }
    }

    /// The storage takes new files and folders.
    pub fn writable(&self) -> bool {
        each!(self, fs => fs.writable())
    }

    /// The storage lets objects be deleted.
    pub fn can_delete(&self) -> bool {
        each!(self, fs => fs.can_delete())
    }

    /// Makes the folder `name` in `dir`. Blocking.
    pub fn create_folder(&self, dir: NodeId, name: &str) -> Result<NodeId, Error> {
        each!(self, fs => fs.create_folder(dir, name))
    }

    /// Sets who is deleting and the owner of the Linux formats' trash for the next
    /// [`PortableWriter::trash`]. Only a mounted volume has a bin.
    pub fn set_bin_context(&self, context: disk_atlas_lib::fs::bin::BinContext) {
        if let Backend::Hfs(fs) = &self.backend {
            fs.set_bin_context(context);
        }
    }

    /// The volume has no bin (a disc's change list): Delete removes.
    pub fn set_binless(&self) {
        if let Backend::Hfs(fs) = &self.backend {
            fs.set_binless();
        }
    }

    /// Items can go to the volume's own bin (a phone or camera has none).
    pub fn can_trash(&self) -> bool {
        match &self.backend {
            Backend::Hfs(fs) => fs.can_trash(),
            _ => false,
        }
    }

    /// Moves `items` (node and name) of the folder `from` into the volume's own bin. Blocking.
    /// `from_path` (the folder names from the top folder down to `from`) lets a Mac volume write
    /// Finder's put-back records.
    pub fn trash(
        &self,
        from: NodeId,
        from_path: Option<&[String]>,
        items: &[(NodeId, String)],
    ) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.trash(from, from_path, items),
            _ => Err(Error::unsupported("a bin on this storage")),
        }
    }

    /// Puts bin `entries` back. Blocking; see `HfsWriter::restore_from_bin`.
    pub fn restore_from_bin(
        &self,
        entries: &[BinEntry],
        on_clash: &mut dyn FnMut(&BinEntry, &str) -> Clash,
        progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
    ) -> Result<Vec<Restored>, Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.restore_from_bin(entries, on_clash, progress),
            _ => Err(Error::unsupported("a bin on this storage")),
        }
    }

    /// Removes bin `entries` for good. Blocking; see `HfsWriter::empty_bin`.
    pub fn empty_bin(
        &self,
        entries: &[BinEntry],
        progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
    ) -> Result<usize, Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.empty_bin(entries, progress),
            _ => Err(Error::unsupported("a bin on this storage")),
        }
    }

    /// Deletes `items` (node and name) of the folder `parent` for good. A volume that has hard
    /// links removes the name picked; the others delete by node. Blocking.
    pub fn delete_in(&self, parent: NodeId, items: &[(NodeId, String)]) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.delete_in(parent, items),
            _ => {
                let nodes: Vec<NodeId> = items.iter().map(|(node, _)| *node).collect();
                self.delete(&nodes)
            }
        }
    }

    /// [`HfsWriter::set_security`]: only a volume keeps permissions. Blocking.
    pub fn set_security(&self, node: NodeId, descriptor: &[u8]) -> Result<(), Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.set_security(node, descriptor),
            _ => Err(Error::unsupported("permissions on this storage")),
        }
    }

    /// [`HfsWriter::set_security_below`]. Blocking.
    pub fn set_security_below(
        &self,
        folder: NodeId,
        descriptor: &[u8],
        mode: Below,
        progress: &mut dyn FnMut(&BelowReport) -> ControlFlow<()>,
    ) -> Result<BelowReport, Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.set_security_below(folder, descriptor, mode, progress),
            _ => Err(Error::unsupported("permissions on this storage")),
        }
    }

    /// Deletes `nodes` for good. Blocking.
    pub fn delete(&self, nodes: &[NodeId]) -> Result<(), Error> {
        each!(self, fs => fs.delete(nodes))
    }

    /// Rows of this volume can be copied to a folder of the same volume by sharing their
    /// blocks (APFS clones). Never waits on the volume.
    pub fn can_copy_within(&self) -> bool {
        match &self.backend {
            Backend::Hfs(fs) => fs.can_copy_within(),
            _ => false,
        }
    }

    /// Copies rows of the volume (node and name) into the folder `dir` of the same volume:
    /// files by cloning where the volume can. `progress` returns false to cancel. Blocking.
    pub fn copy_within(
        &self,
        dir: NodeId,
        items: &[(NodeId, String)],
        progress: &dyn Fn(CopyingIn) -> bool,
    ) -> Result<CopiedIn, Error> {
        let Backend::Hfs(fs) = &self.backend else {
            return Err(Error::unsupported("copying within a phone or camera"));
        };
        let progress = |p: CopyInProgress<'_>| {
            progress(CopyingIn {
                bytes_done: p.bytes_done,
                total_bytes: p.total_bytes,
                files_done: p.files_done,
            })
        };
        let report = fs.copy_within(dir, items, &progress)?;
        Ok(CopiedIn {
            files: report.files,
            folders: report.folders,
            bytes: report.bytes,
            skipped_links: report.skipped_links,
            skipped_names: report.skipped_names,
            without_extras: report.without_extras,
        })
    }

    /// Copies rows (node and name) of the other open volume `from` into the folder `dir` of this
    /// one, with no host folder in between. `progress` returns false to cancel. Blocking.
    pub fn copy_between(
        &self,
        from: &Arc<dyn FileSystem>,
        dir: NodeId,
        items: &[(NodeId, String)],
        progress: &dyn Fn(CopyingIn) -> bool,
    ) -> Result<CopiedIn, Error> {
        let Backend::Hfs(fs) = &self.backend else {
            return Err(Error::unsupported(
                "copying from a volume onto a phone or camera",
            ));
        };
        let progress = |p: CopyInProgress<'_>| {
            progress(CopyingIn {
                bytes_done: p.bytes_done,
                total_bytes: p.total_bytes,
                files_done: p.files_done,
            })
        };
        let report = fs.copy_between(from, dir, items, &progress)?;
        Ok(CopiedIn {
            files: report.files,
            folders: report.folders,
            bytes: report.bytes,
            skipped_links: report.skipped_links,
            skipped_names: report.skipped_names,
            without_extras: report.without_extras,
        })
    }

    /// The names of `sources` the volume cannot hold, with a name that fits where one can be
    /// made. Empty for a phone or camera (it takes any name until it is sent). Blocking.
    pub fn refused_names(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
    ) -> Result<Vec<super::hfs_writer::RefusedName>, Error> {
        match &self.backend {
            Backend::Hfs(fs) => fs.refused_names(dir, sources),
            _ => Ok(Vec::new()),
        }
    }

    /// As [`copy_in`](Self::copy_in), the host items in `renames` (by path) under the name
    /// given. A phone or camera ignores the renames (it never refuses a name here).
    pub fn copy_in_renamed(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        renames: &std::collections::HashMap<PathBuf, String>,
        progress: &dyn Fn(CopyingIn) -> bool,
    ) -> Result<CopiedIn, Error> {
        let Backend::Hfs(fs) = &self.backend else {
            return self.copy_in(dir, sources, progress);
        };
        let progress = |p: CopyInProgress<'_>| {
            progress(CopyingIn {
                bytes_done: p.bytes_done,
                total_bytes: p.total_bytes,
                files_done: p.files_done,
            })
        };
        let report = fs.copy_in_renamed(dir, sources, renames, &progress)?;
        Ok(CopiedIn {
            files: report.files,
            folders: report.folders,
            bytes: report.bytes,
            skipped_links: report.skipped_links,
            skipped_names: report.skipped_names,
            without_extras: report.without_extras,
        })
    }

    /// Copies host files and folders into `dir`; `progress` returns false to cancel. Blocking.
    pub fn copy_in(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        progress: &dyn Fn(CopyingIn) -> bool,
    ) -> Result<CopiedIn, Error> {
        let progress = |p: CopyInProgress<'_>| {
            progress(CopyingIn {
                bytes_done: p.bytes_done,
                total_bytes: p.total_bytes,
                files_done: p.files_done,
            })
        };
        let report = each!(self, fs => fs.copy_in(dir, sources, &progress))?;
        Ok(CopiedIn {
            files: report.files,
            folders: report.folders,
            bytes: report.bytes,
            skipped_links: report.skipped_links,
            skipped_names: report.skipped_names,
            without_extras: report.without_extras,
        })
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
/// is no Recycle Bin and no undo there. On a disc (`on_disc`) the delete is only recorded: the
/// disc is changed at Burn, Discard takes it back before that, and what was burned earlier stays
/// on the disc.
pub fn delete_prompt(names: &[String], storage: &str, on_disc: bool) -> (String, &'static str) {
    let what = match names {
        [one] => format!("\u{201c}{one}\u{201d}"),
        many => format!("{} items", many.len()),
    };
    let detail = if on_disc {
        "It leaves the disc\u{2019}s listing when you burn. Discard brings it back until then; \
         what was burned before stays on the disc."
    } else {
        "This cannot be undone."
    };
    (format!("Delete {what} from {storage}?"), detail)
}

/// The question for names a volume cannot hold (Y5 Q4): the title, the detail (the first few
/// names with why, and what each would become) and whether any can be renamed.
pub fn names_prompt(
    refused: &[super::hfs_writer::RefusedName],
    storage: &str,
) -> (String, String, bool) {
    const SHOWN: usize = 4;
    let title = match refused {
        [one] => format!("\u{201c}{}\u{201d} cannot be stored on {storage}", one.name),
        many => format!("{} names cannot be stored on {storage}", many.len()),
    };
    let mut detail = String::new();
    for r in refused.iter().take(SHOWN) {
        detail.push_str(&r.reason);
        if let Some(name) = &r.suggestion {
            detail.push_str(&format!(" It can be \u{201c}{name}\u{201d}."));
        }
        detail.push('\n');
    }
    if refused.len() > SHOWN {
        detail.push_str(&format!("And {} more.\n", refused.len() - SHOWN));
    }
    detail.push_str("Rename uses the new names; Skip leaves these items out.");
    let can_rename = refused.iter().any(|r| r.suggestion.is_some());
    (title, detail, can_rename)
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
        let one = delete_prompt(&["DCIM".into()], "Internal storage", false);
        assert_eq!(one.0, "Delete \u{201c}DCIM\u{201d} from Internal storage?");
        assert_eq!(one.1, "This cannot be undone.");
        let many = delete_prompt(&["a".into(), "b".into(), "c".into()], "SD card", false);
        assert_eq!(many.0, "Delete 3 items from SD card?");
        // On a disc the removal is recorded and Discard takes it back: it must not say it
        // cannot be undone.
        let disc = delete_prompt(&["readme.txt".into()], "Backup", true);
        assert!(!disc.1.contains("cannot be undone"));
        assert!(disc.1.contains("Discard"));
    }
}
