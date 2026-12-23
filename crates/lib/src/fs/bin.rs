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

//! The foreign bin (Y2 H3, spec item 27): which folder on a writable volume takes what the person
//! deletes, and moving things into it. A delete on a volume's own bin is a rename inside the
//! volume (no copy), so the owner finds the item in their Recycle Bin or Trash.
//!
//! Which bin, by format (`y4-writers.md` section 2.3):
//! - HFS+, HFSX, APFS: `/.Trashes/<uid>`; classic HFS: a root `Trash` folder.
//! - NTFS: `\$RECYCLE.BIN\<SID>`.
//! - ext, XFS, Btrfs, F2FS: freedesktop's `.Trash-<uid>`.
//! - FAT, exFAT, UDF, which every system uses: the convention of the system deleting
//!   ([`BinContext::host`]), with that system's user.
//! - Anything else has no bin: a delete there is for good.
//!
//! Where the Mac and NTFS bins are (spec section 0.2): the folder that already exists on the
//! disk, the most recently modified one; when there is none, the disk's first user's, which the
//! writer then creates as macOS or Windows does.
//!
//! Choices made here, not in the spec (Changes during build, H3):
//! - `.Trashes` is made root:wheel `d-wx-wx-wt` (mode 1333); `<uid>` is `<uid>:staff` `drwx------`.
//! - Classic HFS has no `.Trashes`: its bin is a `Trash` folder in the root, when one exists.
//! - NTFS only chooses; a `$RECYCLE.BIN` is never made until the Y3 writer exists, and
//!   [`move_to_trash`] refuses a Windows bin until S3 writes the `$I` record beside the item.

use super::bin_linux;
use super::writable::local_utc_offset_secs;
use crate::error::{Error, Result};
use crate::fs::{
    DirBatch, DirProgress, FileSystem, FileSystemWrite, NewTimes, NodeId, NodeKind, Owner,
    Timestamp,
};

/// Most entries of the bin container looked at.
const MAX_LISTED: usize = 4096;
/// Names tried for a clash in the bin before giving up.
const MAX_NAME_TRIES: u32 = 1000;
/// Most UTF-16 units of an HFS+ name (the suffix is added after this cut).
const MAX_NAME_UNITS: usize = 255;
/// The user ID macOS gives the first account.
const FIRST_USER: u32 = 501;
/// The `staff` group on macOS.
const STAFF: u32 = 20;
/// The `wheel` group on macOS.
const WHEEL: u32 = 0;
/// ID macOS shows as "the current user" and our writer stamps (not a real account).
const UNKNOWN_ID: u32 = 99;

/// The user and group new items get on the Linux formats until Settings says otherwise.
pub const DEFAULT_LINUX_OWNER: (u32, u32) = (1000, 1000);

/// The system doing the deleting, and who its user is there. It decides the bin on the formats
/// every system uses (FAT, exFAT, UDF).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinHost {
    /// Windows, with the signed-in account's SID (`S-1-5-21-…`) when known. Without it only a
    /// Recycle Bin that already has a user's folder can be used.
    Windows {
        /// The account.
        sid: Option<String>,
    },
    /// Linux, with the user's IDs.
    Linux {
        /// The user.
        uid: u32,
        /// The group.
        gid: u32,
    },
    /// macOS, with the user's ID.
    MacOs {
        /// The user.
        uid: u32,
    },
}

/// What the bin rules need to know that a volume cannot say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinContext {
    /// The system and user deleting.
    pub host: BinHost,
    /// The owner of the trash on ext, XFS, Btrfs and F2FS: the setting "Owner for new files on
    /// Linux formats".
    pub linux_owner: (u32, u32),
    /// Seconds to add to UTC for local time, which a freedesktop record's date is in.
    pub utc_offset_secs: i32,
}

/// This build's system, with the identity it can give without asking the app: no SID on
/// Windows, a first account's ID elsewhere.
impl Default for BinContext {
    fn default() -> Self {
        let host = if cfg!(windows) {
            BinHost::Windows { sid: None }
        } else if cfg!(target_os = "macos") {
            BinHost::MacOs { uid: FIRST_USER }
        } else {
            BinHost::Linux {
                uid: DEFAULT_LINUX_OWNER.0,
                gid: DEFAULT_LINUX_OWNER.1,
            }
        };
        Self {
            host,
            linux_owner: DEFAULT_LINUX_OWNER,
            utc_offset_secs: local_utc_offset_secs(),
        }
    }
}

/// True for the formats whose trash is freedesktop's.
pub(super) fn is_linux_format(format: &str) -> bool {
    matches!(
        format,
        "ext" | "ext2" | "ext3" | "ext4" | "XFS" | "Btrfs" | "F2FS"
    )
}

/// True for the formats whose bin is the convention of the system deleting.
pub(super) fn is_shared_format(format: &str) -> bool {
    matches!(
        format,
        "FAT" | "FAT12" | "FAT16" | "FAT32" | "exFAT" | "UDF"
    )
}

/// What kind of bin a [`TrashTarget`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinKind {
    /// A Mac Trash: `/.Trashes/<uid>`, or the classic root `Trash`.
    Mac,
    /// A Windows Recycle Bin: `\$RECYCLE.BIN\<SID>`.
    Windows,
    /// A freedesktop trash: `.Trash-<uid>`.
    Linux,
}

/// One folder to make on the way to the bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinStep {
    /// Its name.
    pub name: String,
    /// Who owns it and its permissions.
    pub owner: Owner,
}

/// Where a delete goes on a volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashTarget {
    /// The bin folder exists.
    Existing {
        /// Which bin.
        kind: BinKind,
        /// The folder items move into.
        folder: NodeId,
    },
    /// The bin is not there yet: make `steps` in order, the first inside `parent`.
    Create {
        /// Which bin.
        kind: BinKind,
        /// The existing folder the first step goes in.
        parent: NodeId,
        /// Folders to make, outermost first.
        steps: Vec<BinStep>,
    },
    /// A freedesktop trash: its folder in the top folder, with `files` and `info` inside, each
    /// made when missing.
    Freedesktop {
        /// The folder, when the volume has it.
        folder: Option<NodeId>,
        /// Its name, `.Trash-<uid>`.
        name: String,
        /// Who owns what is made.
        owner: Owner,
    },
    /// A Windows bin that is not there yet, or has no folder for the user: it is made with
    /// Windows' attributes and, on NTFS, permissions.
    CreateWindows {
        /// `$RECYCLE.BIN`, when the volume has it.
        container: Option<NodeId>,
        /// The account the user folder is for (`S-1-5-21-…`).
        user: String,
    },
    /// This volume has no bin we can use (the reason is shown to the person).
    Unavailable(String),
}

/// What [`move_to_trash`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// The bin folder.
    pub folder: NodeId,
    /// The names the items have in the bin, in the order given.
    pub names: Vec<String>,
    /// Whether Finder's put-back records were written into the bin's `.DS_Store` (Mac bins,
    /// when the folder the items came from was given).
    pub put_back: bool,
}

/// One listed entry: node, name, whether it is a folder, modification time.
type Listed = (NodeId, String, bool, Option<Timestamp>);

/// Up to [`MAX_LISTED`] entries of `dir`. Errors give what was read.
pub(super) fn list(fs: &dyn FileSystem, dir: NodeId) -> Vec<Listed> {
    let Ok(mut stream) = fs.read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut batch = DirBatch::new();
    // A bounded number of steps: a listing that keeps saying "more" with nothing is cut off.
    for _ in 0..MAX_LISTED {
        batch.clear();
        let progress = stream.next_batch(&mut batch, 512);
        for entry in batch.iter() {
            out.push((
                entry.node,
                entry.name.to_owned(),
                matches!(entry.kind, NodeKind::Directory),
                entry.modified,
            ));
        }
        if out.len() >= MAX_LISTED || !matches!(progress, Ok(DirProgress::More)) {
            break;
        }
    }
    out.truncate(MAX_LISTED);
    out
}

/// The newest of `entries` (modified last), the lowest name winning a tie.
fn newest<'a>(entries: impl Iterator<Item = &'a Listed>) -> Option<&'a Listed> {
    entries.max_by(|a, b| a.3.cmp(&b.3).then_with(|| b.1.cmp(&a.1)))
}

/// A folder name that is a user ID: digits only, no sign, no leading zero, fits `u32`.
pub(super) fn uid_of(name: &str) -> Option<u32> {
    let uid: u32 = name.parse().ok()?;
    (uid.to_string() == name).then_some(uid)
}

/// The folder in `entries` that is the most recently modified existing user folder of a
/// `.Trashes`: its ID and node.
pub fn choose_uid_folder(
    entries: &[(NodeId, String, bool, Option<Timestamp>)],
) -> Option<(u32, NodeId)> {
    let folder = newest(
        entries
            .iter()
            .filter(|(_, name, folder, _)| *folder && uid_of(name).is_some()),
    )?;
    Some((uid_of(&folder.1)?, folder.0))
}

/// A Windows SID folder name: `S-1-` and then digits and dashes only.
pub(super) fn is_sid(name: &str) -> bool {
    name.strip_prefix("S-1-").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    })
}

/// The most recently used SID folder of a `$RECYCLE.BIN`. The rule the Y3 NTFS writer shares:
/// names that are not SIDs (`desktop.ini`) never count.
pub fn choose_sid_folder(
    entries: &[(NodeId, String, bool, Option<Timestamp>)],
) -> Option<(String, NodeId)> {
    let folder = newest(
        entries
            .iter()
            .filter(|(_, name, folder, _)| *folder && is_sid(name)),
    )?;
    Some((folder.1.clone(), folder.0))
}

/// The ID of the first account on a Mac volume: the owner of the first folder in `/Users` that
/// is not `Shared` and not hidden, skipping owners that are no account (0, 99).
fn first_user(fs: &dyn FileSystem) -> Option<u32> {
    let users = fs.lookup(fs.root(), "Users").ok().flatten()?;
    let mut homes: Vec<Listed> = list(fs, users)
        .into_iter()
        .filter(|(_, name, folder, _)| *folder && !name.starts_with('.') && name != "Shared")
        .collect();
    homes.sort_by(|a, b| a.1.cmp(&b.1));
    homes.iter().find_map(|(node, ..)| {
        let owner = fs.metadata(*node).ok()?.owner?;
        (owner.user != 0 && owner.user != UNKNOWN_ID).then_some(owner.user)
    })
}

fn mac_steps(uid: u32, with_container: bool) -> Vec<BinStep> {
    let mut steps = Vec::new();
    if with_container {
        steps.push(BinStep {
            name: ".Trashes".into(),
            owner: Owner {
                user: 0,
                group: WHEEL,
                mode: 0o1333,
            },
        });
    }
    steps.push(BinStep {
        name: uid.to_string(),
        owner: Owner {
            user: uid,
            group: STAFF,
            mode: 0o700,
        },
    });
    steps
}

pub(super) fn is_folder(fs: &dyn FileSystem, node: NodeId) -> bool {
    fs.metadata(node)
        .is_ok_and(|md| matches!(md.kind, NodeKind::Directory))
}

fn mac_target(fs: &dyn FileSystem) -> TrashTarget {
    let root = fs.root();
    let Ok(container) = fs.lookup(root, ".Trashes") else {
        return TrashTarget::Unavailable("the volume's top folder could not be read".into());
    };
    let Some(container) = container else {
        return TrashTarget::Create {
            kind: BinKind::Mac,
            parent: root,
            steps: mac_steps(first_user(fs).unwrap_or(FIRST_USER), true),
        };
    };
    if !is_folder(fs, container) {
        return TrashTarget::Unavailable(
            "the volume has a file called .Trashes where its bin folder should be".into(),
        );
    }
    if let Some((_, folder)) = choose_uid_folder(&list(fs, container)) {
        return TrashTarget::Existing {
            kind: BinKind::Mac,
            folder,
        };
    }
    mac_user_target(fs, container, first_user(fs).unwrap_or(FIRST_USER))
}

/// The bin of `uid` alone: what macOS uses on a disk shared with other systems.
fn mac_target_of(fs: &dyn FileSystem, uid: u32) -> TrashTarget {
    let root = fs.root();
    match fs.lookup(root, ".Trashes") {
        Ok(Some(container)) if is_folder(fs, container) => mac_user_target(fs, container, uid),
        Ok(Some(_)) => TrashTarget::Unavailable(
            "the volume has a file called .Trashes where its bin folder should be".into(),
        ),
        Ok(None) => TrashTarget::Create {
            kind: BinKind::Mac,
            parent: root,
            steps: mac_steps(uid, true),
        },
        Err(_) => TrashTarget::Unavailable("the volume's top folder could not be read".into()),
    }
}

/// The folder of `uid` in `container`, a volume's `.Trashes`.
fn mac_user_target(fs: &dyn FileSystem, container: NodeId, uid: u32) -> TrashTarget {
    match fs.lookup(container, &uid.to_string()) {
        Ok(Some(folder)) if is_folder(fs, folder) => TrashTarget::Existing {
            kind: BinKind::Mac,
            folder,
        },
        Ok(None) => TrashTarget::Create {
            kind: BinKind::Mac,
            parent: container,
            steps: mac_steps(uid, false),
        },
        _ => TrashTarget::Unavailable(format!(
            "the volume has something in the way of its bin folder .Trashes/{uid}"
        )),
    }
}

/// [`trash_dir_in`] with [`BinContext::default`].
pub fn trash_dir(fs: &dyn FileSystem) -> TrashTarget {
    trash_dir_in(fs, &BinContext::default())
}

/// Where a delete on `fs` goes. Reads the volume (a few lookups and one listing): blocking.
/// Make the answer when deleting, not at mount: the first delete may have to make the folder.
pub fn trash_dir_in(fs: &dyn FileSystem, context: &BinContext) -> TrashTarget {
    match fs.info().format {
        Some("HFS+" | "HFSX" | "APFS") => mac_target(fs),
        Some("HFS") => match fs.lookup(fs.root(), "Trash") {
            Ok(Some(folder)) if is_folder(fs, folder) => TrashTarget::Existing {
                kind: BinKind::Mac,
                folder,
            },
            _ => TrashTarget::Unavailable("this volume has no Trash folder".into()),
        },
        Some("NTFS") => super::bin_windows::windows_target(fs),
        Some(format) if is_linux_format(format) => {
            let (uid, gid) = context.linux_owner;
            bin_linux::target(fs, uid, gid)
        }
        Some(format) if is_shared_format(format) => match &context.host {
            BinHost::Windows { sid } => super::bin_windows::shared_target(fs, sid.as_deref()),
            BinHost::Linux { uid, gid } => bin_linux::target(fs, *uid, *gid),
            BinHost::MacOs { uid } => mac_target_of(fs, *uid),
        },
        _ => TrashTarget::Unavailable("this kind of volume has no bin".into()),
    }
}

/// `name` and a free-name candidate: "name 2", "name 3" (before the extension of a file, as
/// Finder does). The name is cut first so the suffix always fits.
pub(super) fn numbered(name: &str, n: u32, is_dir: bool) -> String {
    let (stem, ext) = if is_dir {
        (name, "")
    } else {
        match name.rfind('.') {
            Some(dot) if dot > 0 && dot.saturating_add(1) < name.len() => name.split_at(dot),
            _ => (name, ""),
        }
    };
    let tail = format!(" {n}{ext}");
    let room = MAX_NAME_UNITS.saturating_sub(tail.encode_utf16().count());
    let mut kept = String::new();
    let mut units = 0usize;
    for c in stem.chars() {
        units = units.saturating_add(c.len_utf16());
        if units > room {
            break;
        }
        kept.push(c);
    }
    format!("{kept}{tail}")
}

/// Makes the folders of `steps` under `parent` and returns the last. A folder that appeared
/// meanwhile (a concurrent make) is used.
fn make_steps(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    mut parent: NodeId,
    steps: &[BinStep],
) -> Result<NodeId> {
    for step in steps {
        parent = match writer.create_dir_as(parent, &step.name, &NewTimes::default(), step.owner) {
            Ok(node) => node,
            Err(Error::AlreadyExists { .. }) => fs
                .lookup(parent, &step.name)?
                .filter(|&node| is_folder(fs, node))
                .ok_or(Error::AlreadyExists {
                    name: step.name.clone(),
                })?,
            Err(other) => return Err(other),
        };
    }
    Ok(parent)
}

/// Renames or moves the item the person reached as `name` in `from` (its node
/// `node`) to `new_name` in `to`. Where a file has several names and they all
/// show as one node (HFS+ hard links), only that name moves
/// ([`FileSystemWrite::rename_name`]); elsewhere the node does.
pub fn rename_item(
    writer: &dyn FileSystemWrite,
    from: NodeId,
    name: &str,
    node: NodeId,
    to: NodeId,
    new_name: &str,
) -> Result<()> {
    let by_name = matches!(writer.write_support(node).links, crate::fs::Allowed::Yes);
    rename_one(writer, by_name, from, name, node, to, new_name)
}

/// [`rename_item`] once it is known whether the node allows acting on one name.
fn rename_one(
    writer: &dyn FileSystemWrite,
    by_name: bool,
    from: NodeId,
    name: &str,
    node: NodeId,
    to: NodeId,
    new_name: &str,
) -> Result<()> {
    if by_name {
        match writer.rename_name(from, name, to, new_name) {
            Err(Error::Unsupported(_)) => {}
            done => return done,
        }
    }
    writer.rename(node, to, new_name)
}

/// Moves `items` (node and name), which are in `from`, into the volume's bin: a rename each, no copy. A name the
/// bin has already gets " 2", " 3", ... like macOS. Makes the bin first when it is missing.
///
/// Refuses (with `Error::Unsupported`, the reason in words) a volume with no usable bin, and
/// when `from` is the bin itself or its `.Trashes`, where deleting means deleting for good.
/// Stops at the first error: what moved stays moved. `Error::ReadOnly` when the volume was not
/// mounted for writing. The caller holds whatever lock keeps other writes out.
pub fn move_to_trash(
    fs: &dyn FileSystem,
    from: NodeId,
    items: &[(NodeId, String)],
) -> Result<Trashed> {
    move_to_trash_from(fs, from, None, items)
}

/// [`move_to_trash_in`] with [`BinContext::default`].
pub fn move_to_trash_from(
    fs: &dyn FileSystem,
    from: NodeId,
    from_path: Option<&[String]>,
    items: &[(NodeId, String)],
) -> Result<Trashed> {
    move_to_trash_in(fs, &BinContext::default(), from, from_path, items)
}

/// [`move_to_trash`] for the system and user of `context`, which also records where each item
/// was when `from_path` (the folder names from the volume's top folder to `from`) is given. A
/// Windows bin and a freedesktop trash need it. A Mac bin gets Finder's put-back records in its
/// `.DS_Store`, one rewrite after the last rename; a store that exists and does not parse is
/// left alone (the items then restore to the top folder), and failing to write the records does
/// not undo the moves: [`Trashed::put_back`] says.
pub fn move_to_trash_in(
    fs: &dyn FileSystem,
    context: &BinContext,
    from: NodeId,
    from_path: Option<&[String]>,
    items: &[(NodeId, String)],
) -> Result<Trashed> {
    let writer = fs.writer().ok_or_else(|| Error::ReadOnly {
        reason: "the volume is not open for writing".into(),
    })?;
    let root = fs.root();
    let target = trash_dir_in(fs, context);
    let (kind, existing) = match &target {
        TrashTarget::Existing { kind, folder } => (*kind, Some(*folder)),
        TrashTarget::Create { kind, .. } => (*kind, None),
        TrashTarget::CreateWindows { .. } => (BinKind::Windows, None),
        TrashTarget::Freedesktop { .. } => (BinKind::Linux, None),
        TrashTarget::Unavailable(reason) => return Err(Error::unsupported(reason.clone())),
    };
    // A Windows and a freedesktop record say where the item was: without that there is nothing
    // to write.
    if kind != BinKind::Mac && from_path.is_none() {
        return Err(Error::unsupported(
            "where these items are is not known: delete them for good instead",
        ));
    }
    let container = match kind {
        BinKind::Mac => fs.lookup(root, ".Trashes").ok().flatten(),
        BinKind::Windows => fs.lookup(root, "$RECYCLE.BIN").ok().flatten(),
        BinKind::Linux => match &target {
            TrashTarget::Freedesktop { folder, .. } => *folder,
            _ => None,
        },
    };
    if Some(from) == existing || Some(from) == container {
        return Err(Error::unsupported(
            "these items are already in the bin: delete them for good instead",
        ));
    }
    // Nothing that is the bin, its container, or the root goes into it.
    if items
        .iter()
        .any(|&(node, _)| node == root || Some(node) == existing || Some(node) == container)
    {
        return Err(Error::unsupported(
            "the top folder and the bin itself cannot be deleted into the bin",
        ));
    }
    // Also which files may have other names, asked before the first rename for the same reason.
    let mut by_name = Vec::with_capacity(items.len());
    for &(node, _) in items {
        let support = writer.write_support(node);
        match support.remove {
            crate::fs::Allowed::Yes => {}
            crate::fs::Allowed::No(reason) => return Err(Error::ReadOnly { reason }),
        }
        by_name.push(matches!(support.links, crate::fs::Allowed::Yes));
    }
    let folder = match target {
        TrashTarget::Existing { folder, .. } => folder,
        TrashTarget::Create { parent, steps, .. } => make_steps(fs, writer, parent, &steps)?,
        TrashTarget::CreateWindows { container, user } => {
            super::bin_windows::make_windows_bin(fs, writer, container, &user)?
        }
        TrashTarget::Freedesktop { name, owner, .. } => {
            return bin_linux::move_into(
                fs,
                writer,
                &name,
                owner,
                from_path.unwrap_or_default(),
                items,
                context.utc_offset_secs,
            );
        }
        TrashTarget::Unavailable(reason) => return Err(Error::unsupported(reason)),
    };
    if let (BinKind::Windows, Some(path)) = (kind, from_path) {
        return super::bin_windows::move_into(fs, writer, folder, path, items);
    }
    // Every name is chosen before the first rename: a volume that commits before every read
    // (APFS) would otherwise commit once per item. `chosen` stands in for the renames that
    // have not happened yet.
    let mut names = Vec::with_capacity(items.len());
    let mut chosen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (node, name) in items {
        let md = fs.metadata(*node)?;
        let is_dir = matches!(md.kind, NodeKind::Directory);
        let mut candidate = name.clone();
        let mut tries = 1u32;
        loop {
            let taken = chosen.contains(&candidate.to_lowercase());
            match writer.check_name(folder, &candidate) {
                Ok(()) if !taken => break,
                Ok(()) | Err(Error::AlreadyExists { .. }) => {
                    tries = tries.saturating_add(1);
                    if tries > MAX_NAME_TRIES {
                        return Err(Error::unsupported(
                            "the bin has too many items of that name",
                        ));
                    }
                    candidate = numbered(name, tries, is_dir);
                }
                Err(other) => return Err(other),
            }
        }
        chosen.insert(candidate.to_lowercase());
        names.push(candidate);
    }
    for (((node, name), candidate), by_name) in items.iter().zip(&names).zip(by_name) {
        rename_one(writer, by_name, from, name, *node, folder, candidate)?;
    }
    let mut put_back = false;
    if let (BinKind::Mac, Some(path)) = (kind, from_path) {
        let place = path.join("/");
        let add: Vec<(&str, String, &str)> = names
            .iter()
            .zip(items)
            .map(|(bin_name, (_, original))| (bin_name.as_str(), place.clone(), original.as_str()))
            .collect();
        put_back =
            super::bin_items::rewrite_put_backs(fs, writer, folder, &[], &add).unwrap_or(false);
    }
    Ok(Trashed {
        folder,
        names,
        put_back,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::ops::ControlFlow;
    use std::sync::Arc;

    use super::*;
    use crate::fs::hfsplus::test_blank::{Blank, blank};
    use crate::fs::probe::Content;
    use crate::fs::writable::mount_writable;
    use crate::io::block::{BlockTarget, MemTarget};

    fn at(secs: i64) -> Option<Timestamp> {
        Some(Timestamp::from_unix(secs, 0))
    }

    fn listed(name: &str, folder: bool, secs: Option<i64>) -> Listed {
        (NodeId(1), name.into(), folder, secs.and_then(at))
    }

    fn mount(blank_volume: &Blank, content: Content) -> Arc<dyn FileSystem> {
        let target: Arc<dyn BlockTarget> = Arc::new(MemTarget::new(blank(blank_volume)));
        mount_writable(target, content, 0).unwrap()
    }

    fn dir(fs: &dyn FileSystem, parent: NodeId, name: &str) -> NodeId {
        fs.writer()
            .unwrap()
            .create_dir(parent, name, &NewTimes::default())
            .unwrap()
    }

    fn file(fs: &dyn FileSystem, parent: NodeId, name: &str, data: &[u8]) -> NodeId {
        fs.writer()
            .unwrap()
            .create_file(
                parent,
                name,
                &mut Cursor::new(data.to_vec()),
                data.len() as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap()
    }

    fn names(fs: &dyn FileSystem, dir: NodeId) -> Vec<String> {
        let mut out: Vec<String> = list(fs, dir).into_iter().map(|e| e.1).collect();
        out.sort();
        out
    }

    #[test]
    fn the_newest_user_folder_wins_and_junk_never_counts() {
        let entries = [
            listed("501", true, Some(100)),
            listed("502", true, Some(300)),
            listed("503", true, Some(200)),
            // A file, a name that is not a plain number, a leading zero, a sign, too big.
            listed("504", false, Some(900)),
            listed("0501", true, Some(900)),
            listed("+505", true, Some(900)),
            listed("4294967296", true, Some(900)),
            listed(".DS_Store", false, Some(900)),
        ];
        assert_eq!(choose_uid_folder(&entries).map(|(uid, _)| uid), Some(502));
        // Equal times: the lower name, always the same answer.
        let tie = [listed("600", true, Some(5)), listed("501", true, Some(5))];
        assert_eq!(choose_uid_folder(&tie).map(|(uid, _)| uid), Some(501));
        // No dates at all: still one answer.
        let none = [listed("502", true, None), listed("501", true, None)];
        assert_eq!(choose_uid_folder(&none).map(|(uid, _)| uid), Some(501));
        assert_eq!(choose_uid_folder(&[]), None);
    }

    #[test]
    fn the_newest_sid_folder_of_a_recycle_bin_wins() {
        let entries = [
            listed("S-1-5-18", true, Some(10)),
            listed("S-1-5-21-111-222-333-1001", true, Some(500)),
            listed("S-1-5-21-111-222-333-1002", true, Some(400)),
            listed("desktop.ini", false, Some(900)),
            // Folders that are not SIDs never count, however new.
            listed("S-1-", true, Some(900)),
            listed("S-1-5-x", true, Some(900)),
            listed("$I12345", true, Some(900)),
            listed("S-1-5-21-9", false, Some(900)),
        ];
        assert_eq!(
            choose_sid_folder(&entries).map(|(sid, _)| sid).as_deref(),
            Some("S-1-5-21-111-222-333-1001")
        );
        assert_eq!(
            choose_sid_folder(&[listed("desktop.ini", false, None)]),
            None
        );
    }

    #[test]
    fn a_clash_gets_a_number_before_the_extension_and_always_fits() {
        assert_eq!(numbered("report.txt", 2, false), "report 2.txt");
        assert_eq!(numbered("report.tar.gz", 3, false), "report.tar 3.gz");
        assert_eq!(numbered("Folder.app", 2, true), "Folder.app 2");
        assert_eq!(numbered(".hidden", 2, false), ".hidden 2");
        assert_eq!(numbered("trailing.", 2, false), "trailing. 2");
        // A name at the limit is cut so the suffix fits, in UTF-16 units.
        let long = "\u{e9}".repeat(255);
        let out = numbered(&long, 12, false);
        assert_eq!(out.encode_utf16().count(), 255);
        assert!(out.ends_with(" 12"));
        let astral = "\u{1F600}".repeat(200);
        assert!(numbered(&astral, 2, false).encode_utf16().count() <= 255);
    }

    #[test]
    fn an_apfs_volume_gets_the_mac_bin_rule() {
        use crate::fs::VolumeState;
        use crate::fs::apfs::test_container::{ContainerBuilder, VolumeSpec};
        use crate::fs::probe::Mount;
        use crate::io::block::{BlockSource, MemSource};
        let image = ContainerBuilder::new()
            .volumes(vec![VolumeSpec::new("Data")])
            .build()
            .image;
        let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
        let Some(Mount::Container(mut volumes)) =
            crate::fs::probe::mount(source, Content::Apfs).unwrap()
        else {
            panic!("expected a container");
        };
        let VolumeState::Ready(fs) = volumes.remove(0).state else {
            panic!("the volume does not mount");
        };
        assert_eq!(fs.info().format, Some("APFS"));
        let TrashTarget::Create {
            kind,
            parent,
            steps,
        } = trash_dir(fs.as_ref())
        else {
            panic!("expected a bin to be made");
        };
        assert_eq!(kind, BinKind::Mac);
        assert_eq!(parent, fs.root());
        assert_eq!(steps[0].name, ".Trashes");
    }

    #[test]
    fn a_volume_with_no_bin_says_where_one_will_go() {
        let fs = mount(&Blank::default(), Content::HfsPlus);
        let root = fs.root();
        let TrashTarget::Create { parent, steps, .. } = trash_dir(fs.as_ref()) else {
            panic!("expected a bin to be made");
        };
        assert_eq!(parent, root);
        let shown: Vec<_> = steps.iter().map(|s| (s.name.as_str(), s.owner)).collect();
        let trashes = Owner {
            user: 0,
            group: 0,
            mode: 0o1333,
        };
        let user = Owner {
            user: 501,
            group: 20,
            mode: 0o700,
        };
        assert_eq!(shown, [(".Trashes", trashes), ("501", user)]);
        // The writer stamps owner 99 (the current user): that is no account, so 501 stays.
        let users = dir(fs.as_ref(), root, "Users");
        dir(fs.as_ref(), users, "Shared");
        dir(fs.as_ref(), users, "ann");
        let TrashTarget::Create { steps, .. } = trash_dir(fs.as_ref()) else {
            panic!("expected a bin to be made");
        };
        assert_eq!(steps[1].name, "501");
    }

    #[test]
    fn hostile_bin_layouts_are_unavailable_not_a_panic() {
        // .Trashes is a file.
        let fs = mount(&Blank::default(), Content::HfsPlus);
        file(fs.as_ref(), fs.root(), ".Trashes", b"x");
        assert!(matches!(
            trash_dir(fs.as_ref()),
            TrashTarget::Unavailable(_)
        ));
        let moved = move_to_trash(fs.as_ref(), fs.root(), &[(NodeId(99), "a".into())]);
        assert!(matches!(moved, Err(Error::Unsupported(_))));
        // The user folder is a file.
        let fs = mount(&Blank::default(), Content::HfsPlus);
        let trashes = dir(fs.as_ref(), fs.root(), ".Trashes");
        file(fs.as_ref(), trashes, "501", b"x");
        assert!(matches!(
            trash_dir(fs.as_ref()),
            TrashTarget::Unavailable(_)
        ));
    }

    #[test]
    fn deleting_on_hfs_plus_and_hfsx_lands_in_the_users_bin() {
        for (blank_volume, content) in [
            (Blank::default(), Content::HfsPlus),
            (
                Blank {
                    hfsx: Some(0xCF),
                    ..Blank::default()
                },
                Content::Hfsx,
            ),
        ] {
            let fs = mount(&blank_volume, content);
            let fs = fs.as_ref();
            let root = fs.root();
            let docs = dir(fs, root, "Docs");
            let a = file(fs, docs, "a.txt", b"first");
            let folder = dir(fs, docs, "Stuff");
            file(fs, folder, "inner.txt", b"inner");

            let moved =
                move_to_trash(fs, docs, &[(a, "a.txt".into()), (folder, "Stuff".into())]).unwrap();
            assert_eq!(moved.names, ["a.txt", "Stuff"]);
            let trashes = fs.lookup(root, ".Trashes").unwrap().unwrap();
            let bin = fs.lookup(trashes, "501").unwrap().unwrap();
            assert_eq!(moved.folder, bin);
            assert_eq!(names(fs, bin), ["Stuff", "a.txt"]);
            assert!(names(fs, docs).is_empty());
            // The folders are made as macOS makes them.
            let owner = |node| fs.metadata(node).unwrap().owner.unwrap();
            assert_eq!((owner(trashes).user, owner(trashes).mode), (0, 0o041_333));
            assert_eq!(
                (owner(bin).user, owner(bin).group, owner(bin).mode),
                (501, 20, 0o040_700)
            );
            // What moved keeps its content.
            let inner = fs.lookup(folder, "inner.txt").unwrap().unwrap();
            assert_eq!(fs.metadata(inner).unwrap().size, Some(5));

            // The same names again: a number before the extension, in the same folder.
            let a2 = file(fs, docs, "a.txt", b"second");
            let f2 = dir(fs, docs, "Stuff");
            let again =
                move_to_trash(fs, docs, &[(a2, "a.txt".into()), (f2, "Stuff".into())]).unwrap();
            assert_eq!(again.folder, bin);
            assert_eq!(again.names, ["a 2.txt", "Stuff 2"]);
            let a3 = file(fs, docs, "a.txt", b"third");
            let third = move_to_trash(fs, docs, &[(a3, "a.txt".into())]).unwrap();
            assert_eq!(third.names, ["a 3.txt"]);
            assert_eq!(names(fs, bin).len(), 5);

            // Deleting from the bin itself, or its container, is not a trash move.
            let from_bin = move_to_trash(fs, bin, &[(a, "a.txt".into())]);
            assert!(matches!(from_bin, Err(Error::Unsupported(_))));
            let from_trashes = move_to_trash(fs, trashes, &[(bin, "501".into())]);
            assert!(matches!(from_trashes, Err(Error::Unsupported(_))));
            // The bin, its container and the root are never moved into the bin.
            for node in [bin, trashes, root] {
                let refused = move_to_trash(fs, docs, &[(node, "x".into())]);
                assert!(matches!(refused, Err(Error::Unsupported(_))));
            }
            assert!(matches!(
                trash_dir(fs),
                TrashTarget::Existing { folder, .. } if folder == bin
            ));
            fs.writer().unwrap().close().unwrap();
        }
    }

    #[test]
    fn an_existing_user_folder_is_the_bin_and_no_other_is_made() {
        let fs = mount(&Blank::default(), Content::HfsPlus);
        let fs = fs.as_ref();
        let trashes = dir(fs, fs.root(), ".Trashes");
        dir(fs, trashes, "502");
        let docs = dir(fs, fs.root(), "Docs");
        let a = file(fs, docs, "a.txt", b"x");
        let moved = move_to_trash(fs, docs, &[(a, "a.txt".into())]).unwrap();
        assert_eq!(moved.folder, fs.lookup(trashes, "502").unwrap().unwrap());
        assert!(fs.lookup(trashes, "501").unwrap().is_none());
    }

    #[test]
    fn a_volume_without_a_bin_kind_is_unavailable() {
        // The host filesystem names no format.
        let native = crate::fs::native::NativeFs::new(std::env::temp_dir(), "temp").unwrap();
        assert!(matches!(trash_dir(&native), TrashTarget::Unavailable(_)));
    }

    /// Writes images after deletes into the bin for `fsck.hfsplus -fn` (WSL, hfsprogs):
    /// `DISK_ATLAS_FSCK_DIR=... cargo test -p disk-atlas-lib --lib write_bin_fsck_images -- --ignored`.
    #[test]
    #[ignore = "writes files; run with a checker"]
    fn write_bin_fsck_images() {
        let Some(dir_var) = std::env::var_os("DISK_ATLAS_FSCK_DIR") else {
            return;
        };
        let out = std::path::PathBuf::from(dir_var);
        std::fs::create_dir_all(&out).unwrap();
        for (name, spec, content) in [
            ("bin-plain.img", Blank::default(), Content::HfsPlus),
            (
                "bin-hfsx.img",
                Blank {
                    hfsx: Some(0xCF),
                    ..Blank::default()
                },
                Content::Hfsx,
            ),
        ] {
            let target = Arc::new(MemTarget::new(blank(&spec)));
            let as_target: Arc<dyn BlockTarget> = target.clone();
            let fs = mount_writable(as_target, content, 0).unwrap();
            let fs = fs.as_ref();
            let docs = dir(fs, fs.root(), "Docs");
            for round in 0..3 {
                let mut items = Vec::new();
                for i in 0..20 {
                    let name = format!("file {i}.txt");
                    items.push((file(fs, docs, &name, &[round; 3000]), name));
                }
                let folder = dir(fs, docs, "Stuff");
                file(fs, folder, "inner.txt", b"inner");
                items.push((folder, "Stuff".into()));
                move_to_trash(fs, docs, &items).unwrap();
            }
            fs.writer().unwrap().close().unwrap();
            std::fs::write(out.join(name), target.snapshot()).unwrap();
        }
    }
}
