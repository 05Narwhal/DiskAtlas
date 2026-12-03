// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Julian A. Loy.

//! Deleting into a `$RECYCLE.BIN` (`y3-ntfs-write.md` section 7.5): the item is renamed to
//! `$R<token><ext>` in the user's folder, beside a `$I<token><ext>` that records where it was,
//! so that Windows lists and restores it. A missing bin is made as Windows makes one: on NTFS
//! with its permissions; on FAT, exFAT and UDF, which keep none, with the attributes only
//! (`y4-writers.md` section 2.3).

use std::collections::HashSet;
use std::io::Cursor;
use std::ops::ControlFlow;
use std::time::{SystemTime, UNIX_EPOCH};

use atlas_ntfs::recycle::{self, Info};
use atlas_ntfs::security::{Descriptor, Sid};

use super::bin::{BinKind, TrashTarget, Trashed, choose_sid_folder, is_folder, is_sid, list};
use crate::error::{Error, Result};
use crate::fs::{
    ApplySecurity, DirBatch, DirProgress, FileAttributes, FileSystem, FileSystemWrite, NewFile,
    NewTimes, NodeId, NodeKind, Stream,
};

/// Most entries of the top folder looked at for a user's folder.
const MAX_OWNERS_LOOKED_AT: usize = 256;
/// Most items of a binned folder counted for the size its record gives.
const MAX_SIZED: usize = 1 << 20;
/// Tries for a pair of names the bin does not have.
const MAX_TOKEN_TRIES: u64 = 64;
/// A `$I` record is this long at most (version 2 header and the longest path).
const MAX_RECORD_BYTES: u64 = 28 + 2 * 32_767;

/// The account that owns something in the volume's top folder (`S-1-5-21-…`), the one a new
/// bin folder is made for. System folders and the bin itself do not count.
fn first_account(fs: &dyn FileSystem) -> Option<Sid> {
    let mut entries = list(fs, fs.root());
    entries.sort_by(|a, b| a.1.cmp(&b.1));
    entries
        .iter()
        .filter(|(_, name, folder, _)| {
            *folder && !name.starts_with('$') && name != "System Volume Information"
        })
        .take(MAX_OWNERS_LOOKED_AT)
        .find_map(|(node, ..)| {
            let bytes = fs.security(*node).ok().flatten()?;
            let owner = Descriptor::parse(&bytes).ok()?.owner?;
            // Only an account has a bin folder (`None` for groups and system accounts).
            recycle::user_descriptor(&owner).ok().flatten()?;
            Some(owner)
        })
}

/// Where a delete on an NTFS volume goes: the user folder used last, else one to make for the
/// first account found.
pub(super) fn windows_target(fs: &dyn FileSystem) -> TrashTarget {
    let Ok(container) = fs.lookup(fs.root(), recycle::BIN_NAME) else {
        return TrashTarget::Unavailable("the volume's top folder could not be read".into());
    };
    if let Some(container) = container {
        if !is_folder(fs, container) {
            return TrashTarget::Unavailable(
                "the volume has a file called $RECYCLE.BIN where its bin folder should be".into(),
            );
        }
        if let Some((_, folder)) = choose_sid_folder(&list(fs, container)) {
            return TrashTarget::Existing {
                kind: BinKind::Windows,
                folder,
            };
        }
    }
    match first_account(fs) {
        Some(user) => TrashTarget::CreateWindows {
            container,
            user: user.to_string(),
        },
        None => TrashTarget::Unavailable(
            "this volume has no Recycle Bin, and no folder here belongs to a user it could \
             be made for"
                .into(),
        ),
    }
}

/// Where a delete from Windows goes on FAT, exFAT or UDF: the folder of the signed-in account
/// `sid`, there or to be made. Without a SID, the user folder used last; the volume itself
/// cannot say whose a new one would be.
pub(super) fn shared_target(fs: &dyn FileSystem, sid: Option<&str>) -> TrashTarget {
    let Ok(container) = fs.lookup(fs.root(), recycle::BIN_NAME) else {
        return TrashTarget::Unavailable("the volume's top folder could not be read".into());
    };
    if container.is_some_and(|node| !is_folder(fs, node)) {
        return TrashTarget::Unavailable(
            "the volume has a file called $RECYCLE.BIN where its bin folder should be".into(),
        );
    }
    let Some(sid) = sid.filter(|sid| is_sid(sid)) else {
        return match container.and_then(|node| choose_sid_folder(&list(fs, node))) {
            Some((_, folder)) => TrashTarget::Existing {
                kind: BinKind::Windows,
                folder,
            },
            None => TrashTarget::Unavailable(
                "this volume has no Recycle Bin yet, and your Windows account is not known".into(),
            ),
        };
    };
    let create = || TrashTarget::CreateWindows {
        container,
        user: sid.to_owned(),
    };
    let Some(inside) = container else {
        return create();
    };
    match fs.lookup(inside, sid) {
        Ok(Some(folder)) if is_folder(fs, folder) => TrashTarget::Existing {
            kind: BinKind::Windows,
            folder,
        },
        Ok(None) => create(),
        _ => TrashTarget::Unavailable(format!(
            "the volume has something in the way of its bin folder $RECYCLE.BIN\\{sid}"
        )),
    }
}

/// Makes the user folder of the bin, and `$RECYCLE.BIN` when `container` is `None`, with the
/// attributes and `desktop.ini` Windows gives them, and on NTFS its permissions.
pub(super) fn make_windows_bin(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    container: Option<NodeId>,
    user: &str,
) -> Result<NodeId> {
    // Only NTFS keeps permissions; the others take the folders as they are.
    let permissions = if fs.info().format == Some("NTFS") {
        let sid = Sid::parse_str(user).ok_or_else(|| Error::unsupported("not an account"))?;
        let (Some(shared), Some(own)) = (
            recycle::container_descriptor(&sid)?,
            recycle::user_descriptor(&sid)?,
        ) else {
            return Err(Error::unsupported("not an account"));
        };
        Some((shared, own))
    } else if is_sid(user) {
        None
    } else {
        return Err(Error::unsupported("not an account"));
    };
    let times = NewTimes::default();
    // The permissions go on a folder before anything is made inside it, which then inherits.
    let folder_of = |parent: NodeId, name: &str, own: bool| -> Result<NodeId> {
        let node = writer.create_dir(parent, name, &times)?;
        let attributes = writer.set_attributes(node, FileAttributes(recycle::FOLDER_ATTRIBUTES));
        let Some((shared, user_only)) = &permissions else {
            // A format without these flags still has a bin.
            return match attributes {
                Ok(()) | Err(Error::Unsupported(_)) => Ok(node),
                Err(other) => Err(other),
            };
        };
        attributes?;
        let descriptor = if own { user_only } else { shared };
        writer.set_security(node, descriptor, ApplySecurity::ThisItem)?;
        Ok(node)
    };
    let container = match container {
        Some(node) => node,
        None => folder_of(fs.root(), recycle::BIN_NAME, false)?,
    };
    let folder = folder_of(container, user, true)?;
    let spec = NewFile {
        len: recycle::DESKTOP_INI.len() as u64,
        times,
        attributes: Some(FileAttributes(recycle::DESKTOP_INI_ATTRIBUTES)),
        ..NewFile::default()
    };
    writer.create_file_with(
        folder,
        "desktop.ini",
        &mut Cursor::new(recycle::DESKTOP_INI),
        &spec,
        &mut |_| ControlFlow::Continue(()),
    )?;
    Ok(folder)
}

/// The drive letter this disk has on the PC that uses its bin: the one in the newest record of
/// the user folder, else `D`.
fn drive_of(fs: &dyn FileSystem, folder: NodeId) -> char {
    let mut records: Vec<_> = list(fs, folder)
        .into_iter()
        .filter(|(_, name, is_dir, _)| !*is_dir && name.starts_with("$I"))
        .collect();
    records.sort_by_key(|a| std::cmp::Reverse(a.3));
    records
        .iter()
        .take(8)
        .find_map(|(node, ..)| {
            let source = fs.open(*node, Stream::Data).ok()?;
            let len = usize::try_from(source.len().min(MAX_RECORD_BYTES)).ok()?;
            let mut bytes = vec![0u8; len];
            source.read_at(0, &mut bytes).ok()?;
            recycle::drive_letter(&Info::parse(&bytes).ok()?.path)
        })
        .unwrap_or('D')
}

/// The size a record gives: a file's data, or all the files below a folder (as far as
/// [`MAX_SIZED`] items; what cannot be read counts nothing).
fn size_of(fs: &dyn FileSystem, node: NodeId) -> u64 {
    let Ok(md) = fs.metadata(node) else {
        return 0;
    };
    if md.kind != NodeKind::Directory {
        return md.size.unwrap_or(0);
    }
    let (mut total, mut seen) = (0u64, 0usize);
    let mut folders = vec![node];
    let mut batch = DirBatch::new();
    while let Some(dir) = folders.pop() {
        let Ok(mut stream) = fs.read_dir(dir) else {
            continue;
        };
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, 1024);
            for entry in batch.iter() {
                seen = seen.saturating_add(1);
                if entry.kind == NodeKind::Directory {
                    folders.push(entry.node);
                } else {
                    total = total.saturating_add(entry.size.unwrap_or(0));
                }
            }
            if seen >= MAX_SIZED {
                return total;
            }
            if !matches!(progress, Ok(DirProgress::More)) || batch.iter().next().is_none() {
                break;
            }
        }
    }
    total
}

/// One item on its way into the bin.
struct Move {
    node: NodeId,
    info_name: String,
    data_name: String,
    record: Vec<u8>,
}

/// Moves `items` (node and name) of the folder `from_path` into the user folder `folder`: for
/// each a record and a rename, committed together where the volume batches. Stops at the first
/// error: what was committed stays moved and what the volume had not yet committed may not be
/// (see the writer's `batch`). A rename refused here takes its record with it.
pub(super) fn move_into(
    fs: &dyn FileSystem,
    writer: &dyn FileSystemWrite,
    folder: NodeId,
    from_path: &[String],
    items: &[(NodeId, String)],
) -> Result<Trashed> {
    if from_path
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case(recycle::BIN_NAME))
    {
        return Err(Error::unsupported(
            "these items are already in the bin: delete them for good instead",
        ));
    }
    let drive = drive_of(fs, folder);
    let parts: Vec<&str> = from_path.iter().map(String::as_str).collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let deleted = Info::filetime_of(now.as_secs());
    let mut seed = u64::try_from(now.as_nanos() & u128::from(u64::MAX)).unwrap_or(0);

    // Every name and record is made before the first change.
    let mut taken: HashSet<String> = HashSet::new();
    let mut moves = Vec::with_capacity(items.len());
    for (node, name) in items {
        let mut pair = None;
        for _ in 0..MAX_TOKEN_TRIES {
            seed = seed.wrapping_add(1);
            let (info_name, data_name) = recycle::pair_names(&recycle::token(seed), name);
            if taken.contains(&info_name.to_uppercase()) {
                continue;
            }
            let free = |name: &str| match writer.check_name(folder, name) {
                Ok(()) => Ok(true),
                Err(Error::AlreadyExists { .. }) => Ok(false),
                Err(other) => Err(other),
            };
            if free(&info_name)? && free(&data_name)? {
                pair = Some((info_name, data_name));
                break;
            }
        }
        let (info_name, data_name) =
            pair.ok_or_else(|| Error::unsupported("the bin has no free name for the item"))?;
        taken.insert(info_name.to_uppercase());
        let record = Info {
            size: size_of(fs, *node),
            deleted,
            path: recycle::original_path(drive, &parts, name),
        }
        .to_bytes()?;
        moves.push(Move {
            node: *node,
            info_name,
            data_name,
            record,
        });
    }

    writer.batch(&mut |w| {
        for item in &moves {
            // The record first: a crash may leave a record without an item (listed as such),
            // never an item that no list shows.
            let record = w.create_file(
                folder,
                &item.info_name,
                &mut Cursor::new(&item.record),
                item.record.len() as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )?;
            if let Err(error) = w.rename(item.node, folder, &item.data_name) {
                // Best effort: the rename's own error is what the person is told.
                let _ = w.remove(record);
                return Err(error);
            }
        }
        Ok(())
    })?;
    Ok(Trashed {
        folder,
        names: moves.into_iter().map(|item| item.data_name).collect(),
        put_back: false,
    })
}
