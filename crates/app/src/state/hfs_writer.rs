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

//! Writing to an HFS, HFS+ or HFSX volume the app has mounted writable (X9 C6b,
//! `x9-hfs-write.md` section 9): the third backend of [`PortableWriter`](super::portable), next to
//! WPD and AFC. The volume's own `FileSystem` is both what the list reads and what writes go
//! through, so a listing after an operation shows it.
//!
//! Every method blocks on the volume. None may run on the UI thread; the callers (the explorer's
//! `run_op` and the transfer queue) already run them on the background executor.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use disk_atlas_lib::error::{Error, Result};
use disk_atlas_lib::fs::bin::BinContext;
use disk_atlas_lib::fs::bin_items::{BinEntry, Clash, Restored};
use disk_atlas_lib::fs::hfsplus::unicode;
use disk_atlas_lib::fs::name_rules;
use disk_atlas_lib::fs::ntfs::security::Descriptor as NtfsDescriptor;
use disk_atlas_lib::fs::ntfs::security::below::{Below, BelowReport, apply_below};
use disk_atlas_lib::fs::ntfs::security::inherit::{inherit, reinherit};
use disk_atlas_lib::fs::pending::with_source;
use disk_atlas_lib::fs::rebuild::Source;
use disk_atlas_lib::fs::verify::{self, Fingerprint, Fingerprinter, Tee};
use disk_atlas_lib::fs::{
    Allowed, ApplySecurity, DirBatch, DirProgress, EntryFlags, FileAttributes, FileSystem,
    FileSystemWrite, LinkKind, NewFile, NewTimes, NodeId, NodeKind, Owner, SetTimes, Timestamp,
    UnixMeta, WriteSupport,
};

use crate::platform::host_facts::{self, SkipHoles};
use crate::platform::upload::{
    CopyInProgress, CopyInReport, MAX_NAME_TRIES, Plan, PlanLimits, fold, free_name_by, host_error,
    limit_error, plan_sources_with_links,
};

/// Most entries of one folder the walk reads.
const MAX_CHILDREN: usize = 1_000_000;
/// Most entries one delete or one copy handles.
const MAX_ENTRIES: usize = 2_000_000;
/// Deepest host folder a copy walks.
const MAX_DEPTH: usize = 128;
/// Empty batches in a row that end a listing as stuck.
const MAX_EMPTY_BATCHES: u32 = 1_000;
/// Entries asked of a folder stream at a time.
const BATCH: usize = 1024;

/// How many refused names the question lists at most; the rest are counted by the copy.
pub const MAX_REFUSED_LISTED: usize = 1000;

/// A name a volume cannot hold, found before a copy starts (Y5 Q4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedName {
    /// The host item.
    pub path: PathBuf,
    /// Its name.
    pub name: String,
    /// Why the volume cannot hold it, in a sentence.
    pub reason: String,
    /// A name that fits and is free, when one can be made.
    pub suggestion: Option<String>,
}

/// One volume a running copy reads from: the mount it was given, and the volume's id, which a
/// volume mounted again (writing turned on) still has.
type Reading = (usize, Option<[u8; 16]>);

/// The volumes running copies read from, each under its hold's number. See [`ReadHold`].
static READING: Mutex<Vec<(u64, Reading)>> = Mutex::new(Vec::new());

/// The number the next hold gets.
static NEXT_HOLD: AtomicU64 = AtomicU64::new(0);

fn reading_key(fs: &Arc<dyn FileSystem>) -> Reading {
    (
        Arc::as_ptr(fs).cast::<()>() as usize,
        fs.identity().map(|identity| identity.id),
    )
}

/// Held by a job for as long as it reads rows of `fs`. A delete on that volume meanwhile would
/// free blocks the copy has not read yet and let the next write reuse them: the copy would take
/// another file's bytes and its check would still pass. So [`HfsWriter`] refuses to delete, and
/// writing is not turned on for a volume a job reads from.
pub struct ReadHold(u64);

impl ReadHold {
    pub fn new(fs: &Arc<dyn FileSystem>) -> Self {
        let hold = NEXT_HOLD.fetch_add(1, Ordering::Relaxed);
        READING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((hold, reading_key(fs)));
        Self(hold)
    }

    /// True while a job reads from `fs`, or from its volume mounted before.
    pub(crate) fn held(fs: &Arc<dyn FileSystem>) -> bool {
        let (mount, id) = reading_key(fs);
        READING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|&(_, (other, other_id))| other == mount || (id.is_some() && other_id == id))
    }

    /// Moves the holds on `old` to `new`, when a row's volume is mounted again. A job that
    /// started on the old mount still counts, also on a format whose mounts have no id.
    pub(crate) fn carry(old: &Arc<dyn FileSystem>, new: &Arc<dyn FileSystem>) {
        let (from, _) = reading_key(old);
        let to = reading_key(new);
        for (_, key) in READING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter_mut()
        {
            if key.0 == from {
                *key = (to.0, to.1.or(key.1));
            }
        }
    }
}

impl Drop for ReadHold {
    fn drop(&mut self) {
        let mut reading = READING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = reading.iter().position(|(hold, _)| *hold == self.0) {
            reading.swap_remove(at);
        }
    }
}

/// The write side of one mounted HFS family volume.
pub struct HfsWriter {
    fs: Arc<dyn FileSystem>,
    /// Set by every operation that may have written, cleared by [`HfsWriter::close`]: the last
    /// line of defence in `Drop` closes only a volume that was written to.
    dirty: AtomicBool,
    /// Held shared by every operation for its whole run and exclusively by
    /// [`HfsWriter::close`], so a close waits for the operations already running and none
    /// starts after it. The engine's `close` is not final (a later operation would mark the
    /// volume dirty again behind the read-only mount that replaces this one).
    gate: RwLock<()>,
    /// Set once the volume closed cleanly; every operation after that is refused. Read without
    /// the gate, so the menus never wait on a running copy.
    closed: AtomicBool,
    /// When the last operation ended, for [`HfsWriter::close_if_idle`].
    quiet_since: Mutex<Instant>,
    /// Who is deleting and which owner the Linux formats' trash gets (the app's settings and the
    /// signed-in account), for [`HfsWriter::trash`].
    bin: RwLock<BinContext>,
    /// Set for a change list that is burned later (a disc): a delete there is recorded as a
    /// removal, never as a move into a bin folder (the folder would be burned, for good on a
    /// write-once disc).
    binless: AtomicBool,
}

/// The gate held shared for one operation; its end starts the quiet time again.
struct Held<'a> {
    _gate: RwLockReadGuard<'a, ()>,
    quiet_since: &'a Mutex<Instant>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // Runs before `_gate` is let go: nobody sees the gate free with a stale time.
        *self
            .quiet_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }
}

impl HfsWriter {
    /// The writer of `fs`, or `None` when it was not mounted for writing.
    pub fn new(fs: Arc<dyn FileSystem>) -> Option<Self> {
        fs.writer()?;
        Some(Self {
            fs,
            dirty: AtomicBool::new(false),
            gate: RwLock::new(()),
            closed: AtomicBool::new(false),
            quiet_since: Mutex::new(Instant::now()),
            bin: RwLock::new(BinContext::default()),
            binless: AtomicBool::new(false),
        })
    }

    /// The volume this writes, as the lists read it.
    pub fn fs(&self) -> &Arc<dyn FileSystem> {
        &self.fs
    }

    /// Marks the volume as one that has no bin: [`HfsWriter::can_trash`] says no, so Delete
    /// removes.
    pub fn set_binless(&self) {
        self.binless.store(true, Ordering::Release);
    }

    /// Sets who is deleting and the owner of the Linux formats' trash: what the next
    /// [`HfsWriter::trash`] uses.
    pub fn set_bin_context(&self, context: BinContext) {
        *self.bin.write().unwrap_or_else(PoisonError::into_inner) = context;
    }

    /// True when what this writer writes is read back (verify after write, Y5 A2): the policy
    /// asks for it for this volume's format, and the writer writes the volume itself (a change
    /// list for a rebuilt image or a disc reads back from its own sources, which proves
    /// nothing; those are checked when the image is rebuilt or burned: `rebuild_squashfs` and
    /// `rebuild_cramfs` read the new image back, Y5 A6).
    fn verifies(&self) -> bool {
        let format = self.fs.info().format;
        // SquashFS and cramfs are only ever written through the pending overlay, which holds the
        // changes until Apply; the rebuilt image is read back there (`rebuild_squashfs`).
        let rebuilt = format
            .is_some_and(|f| disk_atlas_lib::fs::rebuild::RebuildFormat::from_name(f).is_some());
        !self.binless.load(Ordering::Acquire) && !rebuilt && verify::required(format)
    }

    /// Reads back each file of `written` (node, name, what was written) from the committed
    /// volume. The first difference is `Error::VerifyFailed`, which names the file; the file is
    /// left where it is. `progress` is told which file is being read (a cancel is not honoured:
    /// the data is already on the volume).
    ///
    /// `after_failure` is true when the batch itself failed: a format may then have dropped the
    /// work it had not committed (NTFS says so, `FileSystemWrite::batch`), so a file that is no
    /// longer there is skipped and the batch's own error is what the caller sees; a file that is
    /// there and differs still outranks it.
    fn verify_written(
        &self,
        written: &[(NodeId, String, Expected)],
        after_failure: bool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<()> {
        for (node, name, expected) in written {
            if after_failure
                && self
                    .fs
                    .open(*node, disk_atlas_lib::fs::Stream::Data)
                    .is_err()
            {
                continue;
            }
            progress(name);
            let expected = match expected {
                Expected::Tee(print) => *print,
                // A file written around its holes: what it should hold is the host file itself.
                Expected::Host(path) => {
                    let file = File::open(path).map_err(|e| host_error("opening", path, e))?;
                    let mut prints = Fingerprinter::new();
                    std::io::copy(
                        &mut Tee::new(&mut BufReader::with_capacity(256 * 1024, file), &mut prints),
                        &mut std::io::sink(),
                    )
                    .map_err(|e| host_error("reading", path, e))?;
                    prints.finish()
                }
                Expected::Source(source) => {
                    let mut reader = BlockReader {
                        source: Arc::clone(source),
                        pos: 0,
                    };
                    let mut prints = Fingerprinter::new();
                    std::io::copy(
                        &mut Tee::new(&mut reader, &mut prints),
                        &mut std::io::sink(),
                    )
                    .map_err(|e| {
                        let len = source.len();
                        Error::io(disk_atlas_lib::error::IoContext::Read { offset: 0, len }, e)
                    })?;
                    prints.finish()
                }
            };
            expected.check(&verify::read_back(self.fs.as_ref(), *node, name)?, name)?;
        }
        Ok(())
    }

    /// The volume's write side, with the gate held shared for as long as the guard lives.
    /// Refused once the volume has closed.
    fn write(&self) -> Result<(Held<'_>, &dyn FileSystemWrite)> {
        let guard = self.gate.read().unwrap_or_else(PoisonError::into_inner);
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::ReadOnly {
                reason: "writing was turned off for this volume".into(),
            });
        }
        let writer = self.fs.writer().ok_or_else(|| Error::ReadOnly {
            reason: "the volume is not open for writing".into(),
        })?;
        let held = Held {
            _gate: guard,
            quiet_since: &self.quiet_since,
        };
        Ok((held, writer))
    }

    /// New folders and files are taken. Never waits on the volume.
    pub fn writable(&self) -> bool {
        !self.closed.load(Ordering::Acquire) && self.fs.writer().is_some()
    }

    /// Items can be deleted.
    pub fn can_delete(&self) -> bool {
        self.writable()
    }

    /// `Err(ReadOnly)` with the volume's reason when `pick` of what is allowed at `node` is
    /// refused (a hard link, a private folder, a locked file). May read the volume.
    fn allowed(
        writer: &dyn FileSystemWrite,
        node: NodeId,
        pick: impl Fn(&WriteSupport) -> &Allowed,
    ) -> Result<()> {
        match pick(&writer.write_support(node)) {
            Allowed::Yes => Ok(()),
            Allowed::No(reason) => Err(Error::ReadOnly {
                reason: reason.clone(),
            }),
        }
    }

    /// Checks `name` as a new name in `parent` without writing.
    pub fn check_name(&self, parent: NodeId, name: &str) -> Result<()> {
        let (_gate, writer) = self.write()?;
        match writer.check_name(parent, name) {
            // The writer's refusal, in the words of the format's name rule when it has one.
            Err(Error::InvalidName { reason }) => {
                let said = self
                    .fs
                    .info()
                    .format
                    .and_then(name_rules::rule_for)
                    .and_then(|r| name_rules::check(r, name).err().map(|p| p.message(r)));
                Err(Error::InvalidName {
                    reason: said.map_or(reason, Into::into),
                })
            }
            other => other,
        }
    }

    /// [`Self::check_name`] for the rename of `old` to `name` in `parent`. A change of case
    /// only is not a clash: where the volume ignores case the "taken" name is the item itself
    /// (the rename still refuses a second item that holds it).
    pub fn check_rename(&self, parent: NodeId, old: &str, name: &str) -> Result<()> {
        match self.check_name(parent, name) {
            Err(Error::AlreadyExists { .. }) if old.to_lowercase() == name.to_lowercase() => Ok(()),
            other => other,
        }
    }

    /// Makes the folder `name` in `dir`.
    pub fn create_folder(&self, dir: NodeId, name: &str) -> Result<NodeId> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, dir, |support| &support.create)?;
        self.dirty.store(true, Ordering::Release);
        writer.create_dir(dir, name, &NewTimes::default())
    }

    /// Renames `node` to `name` inside `new_parent` (a move when it is another folder).
    #[cfg(test)]
    pub fn rename(&self, node: NodeId, new_parent: NodeId, name: &str) -> Result<()> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, node, |support| &support.rename)?;
        self.dirty.store(true, Ordering::Release);
        writer.rename(node, new_parent, name)
    }

    /// Renames or moves the item the person reached as `old` in `from`: where
    /// one file has several names, only that one moves.
    pub fn rename_item(
        &self,
        from: NodeId,
        old: &str,
        node: NodeId,
        new_parent: NodeId,
        name: &str,
    ) -> Result<()> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, node, |support| &support.rename)?;
        self.dirty.store(true, Ordering::Release);
        disk_atlas_lib::fs::bin::rename_item(writer, from, old, node, new_parent, name)
    }

    /// Deletes `nodes` and what is in them, children first. The walk is bounded; nothing is
    /// removed when the tree is too large. Stops at the first refusal: what was removed stays
    /// removed. The items have no known folder or name here, so they go by `remove`;
    /// [`HfsWriter::delete_in`] can remove one name of a file that has several.
    pub fn delete(&self, nodes: &[NodeId]) -> Result<()> {
        let tops: Vec<Top> = nodes.iter().map(|&node| Top { node, name: None }).collect();
        self.delete_tops(&tops)
    }

    /// Gives `node` alone the permissions `descriptor`, an NTFS security descriptor
    /// (`y3-ntfs-write.md` 7.4). A volume that keeps no such descriptors refuses.
    pub fn set_security(&self, node: NodeId, descriptor: &[u8]) -> Result<()> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, node, |support| &support.security)?;
        self.dirty.store(true, Ordering::Release);
        writer.set_security(node, descriptor, ApplySecurity::ThisItem)
    }

    /// Gives `folder` the permissions `descriptor` and everything below it what follows from
    /// them ([`apply_below`]). The volume stays held for the whole walk, so the idle close and
    /// "Turn writing off" wait for it. `progress` may stop it: what was written stays.
    pub fn set_security_below(
        &self,
        folder: NodeId,
        descriptor: &[u8],
        mode: Below,
        progress: &mut dyn FnMut(&BelowReport) -> ControlFlow<()>,
    ) -> Result<BelowReport> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, folder, |support| &support.security)?;
        self.dirty.store(true, Ordering::Release);
        apply_below(self.fs.as_ref(), writer, folder, descriptor, mode, progress)
    }

    /// Deletes `items` (node and name), which are in `parent`, and what is in them, as
    /// [`HfsWriter::delete`] does. On a volume whose files can have several names
    /// (`WriteSupport::links`) a file goes by `remove_name(parent, name)`, so that only the name
    /// the person picked goes: the trait's default `remove_name` cannot count names.
    pub fn delete_in(&self, parent: NodeId, items: &[(NodeId, String)]) -> Result<()> {
        let tops: Vec<Top> = items
            .iter()
            .map(|(node, name)| Top {
                node: *node,
                name: Some((parent, name.clone())),
            })
            .collect();
        self.delete_tops(&tops)
    }

    fn delete_tops(&self, tops: &[Top]) -> Result<()> {
        if tops.is_empty() {
            return Ok(());
        }
        let (_gate, writer) = self.write()?;
        self.delete_locked(writer, tops)
    }

    /// [`HfsWriter::delete_tops`] with the gate already held by the caller (a run that deletes
    /// as a step of its own: emptying a bin, putting an item back over a name).
    fn delete_locked(&self, writer: &dyn FileSystemWrite, tops: &[Top]) -> Result<()> {
        let root = self.fs.root();
        if tops.iter().any(|top| top.node == root) {
            return Err(Error::ReadOnly {
                reason: "the top folder of the volume cannot be deleted".into(),
            });
        }
        if ReadHold::held(&self.fs) {
            return Err(Error::ReadOnly {
                reason: "a copy is reading from this volume. Delete when it has finished, or \
                         cancel it"
                    .into(),
            });
        }
        // Every item picked is checked before the first is removed, so a refusal for the last
        // one does not come after the others are gone.
        for top in tops {
            Self::allowed(writer, top.node, |support| &support.remove)?;
        }
        // Names are collected (an allocation each) only on a volume that has hard links.
        let linked = matches!(writer.write_support(root).links, Allowed::Yes);
        let order = delete_order(self.fs.as_ref(), tops, linked)?;
        self.dirty.store(true, Ordering::Release);
        // Discovery order has every folder before what is in it: backwards removes the contents
        // first.
        // What each item allows is read before the first removal: a volume that commits before
        // every read (APFS) would otherwise commit once per item.
        let by_name: Vec<bool> = order
            .iter()
            .map(|item| {
                item.name.is_some()
                    && !item.dir
                    && matches!(writer.write_support(item.node).links, Allowed::Yes)
            })
            .collect();
        for (item, by_name) in order.iter().zip(by_name).rev() {
            match &item.name {
                Some((parent, name)) if by_name => writer.remove_name(*parent, name)?,
                _ => writer.remove(item.node)?,
            }
        }
        Ok(())
    }

    /// Items can be moved to the volume's own bin (H3).
    pub fn can_trash(&self) -> bool {
        self.writable() && !self.binless.load(Ordering::Acquire)
    }

    /// Moves `items` (node and name), which are in `from`, into the volume's own bin: a rename
    /// each, no copy (`disk_atlas_lib::fs::bin`). Makes the bin folder when the disk has none.
    ///
    /// `from_path` is the names of the folders from the volume's top folder down to `from`: with
    /// it a Mac volume's bin gets Finder's put-back record of each item, so that Finder and
    /// Disk Atlas both put the item back where it was.
    pub fn trash(
        &self,
        from: NodeId,
        from_path: Option<&[String]>,
        items: &[(NodeId, String)],
    ) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let (_gate, _writer) = self.write()?;
        self.dirty.store(true, Ordering::Release);
        let context = self
            .bin
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        disk_atlas_lib::fs::bin::move_to_trash_in(
            self.fs.as_ref(),
            &context,
            from,
            from_path,
            items,
        )
        .map(|_| ())
    }

    /// Puts `entries` of the volume's bin back (`disk_atlas_lib::fs::bin_items`): `on_clash`
    /// answers for a name that is taken, `progress` gets the index of the entry about to go.
    pub fn restore_from_bin(
        &self,
        entries: &[BinEntry],
        on_clash: &mut dyn FnMut(&BinEntry, &str) -> Clash,
        progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
    ) -> Result<Vec<Restored>> {
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let (_gate, writer) = self.write()?;
        self.dirty.store(true, Ordering::Release);
        let remove = |parent: NodeId, items: &[(NodeId, String)]| {
            let tops: Vec<Top> = items
                .iter()
                .map(|(node, name)| Top {
                    node: *node,
                    name: Some((parent, name.clone())),
                })
                .collect();
            self.delete_locked(writer, &tops)
        };
        disk_atlas_lib::fs::bin_items::restore_from_bin(
            self.fs.as_ref(),
            entries,
            on_clash,
            &remove,
            progress,
        )
    }

    /// Removes `entries` of the volume's bin for good. How many went.
    pub fn empty_bin(
        &self,
        entries: &[BinEntry],
        progress: &mut dyn FnMut(usize) -> ControlFlow<()>,
    ) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }
        let (_gate, writer) = self.write()?;
        self.dirty.store(true, Ordering::Release);
        let remove = |parent: NodeId, items: &[(NodeId, String)]| {
            let tops: Vec<Top> = items
                .iter()
                .map(|(node, name)| Top {
                    node: *node,
                    name: Some((parent, name.clone())),
                })
                .collect();
            self.delete_locked(writer, &tops)
        };
        disk_atlas_lib::fs::bin_items::empty_bin(self.fs.as_ref(), entries, &remove, progress)
    }

    /// Copies host files and folders into `dir`; `progress` returns false to cancel (the file
    /// being written is removed again, finished items stay, the result is `Error::Cancelled`).
    /// A top-level name already in `dir` gets a free "name (2)"; a name the volume cannot store
    /// is left out with its contents and counted.
    pub fn copy_in(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        self.copy_in_renamed(dir, sources, &HashMap::new(), progress)
    }

    /// The names a copy of `sources` into `dir` cannot use on this volume, with why and a name
    /// that would fit (Y5 Q4). Walks the sources as the copy does, bounded the same way, and
    /// asks the writer itself (`check_name`), so what the writer would skip is what is listed.
    /// Names the host walk already leaves out (not UTF-8, device-reserved) are not listed.
    pub fn refused_names(&self, dir: NodeId, sources: &[PathBuf]) -> Result<Vec<RefusedName>> {
        let (_gate, writer) = self.write()?;
        let plan = plan_sources_with_links(
            sources,
            PlanLimits {
                max_children: MAX_CHILDREN,
                max_total: MAX_ENTRIES,
                max_depth: MAX_DEPTH,
            },
            false,
        )?;
        let rule = self.fs.info().format.and_then(name_rules::rule_for);
        let mut inside: Vec<bool> = Vec::with_capacity(plan.items.len());
        // Names taken in each planned folder (None: the target), folded, so suggestions differ.
        let mut taken: HashMap<Option<usize>, HashSet<String>> = HashMap::new();
        let mut out = Vec::new();
        for item in &plan.items {
            let hidden = item
                .parent
                .is_some_and(|p| inside.get(p).copied().unwrap_or(true));
            inside.push(hidden);
            if hidden {
                continue;
            }
            let invalid = match writer.check_name(dir, &item.name) {
                Err(Error::InvalidName { reason }) => Some(reason.to_string()),
                Err(Error::AlreadyExists { .. }) | Ok(()) => None,
                Err(other) => return Err(other),
            };
            let Some(writers_reason) = invalid else {
                taken
                    .entry(item.parent)
                    .or_default()
                    .insert(fold(&item.name));
                continue;
            };
            inside.pop();
            inside.push(true);
            let reason = rule
                .and_then(|r| name_rules::check(r, &item.name).err().map(|p| p.message(r)))
                .unwrap_or(writers_reason);
            let used = taken.entry(item.parent).or_default();
            let suggestion = rule
                .and_then(|r| name_rules::suggest(r, &item.name))
                .and_then(|base| {
                    let mut candidate = base.clone();
                    for n in 2..=MAX_NAME_TRIES {
                        if !used.contains(&fold(&candidate)) {
                            break;
                        }
                        let (stem, ext) = base.split_at(crate::ops::stem_len(&base));
                        candidate = format!("{stem} ({n}){ext}");
                    }
                    let fits = writer.check_name(dir, &candidate);
                    (!used.contains(&fold(&candidate))
                        && matches!(fits, Ok(()) | Err(Error::AlreadyExists { .. })))
                    .then_some(candidate)
                });
            if let Some(name) = &suggestion {
                used.insert(fold(name));
            }
            out.push(RefusedName {
                path: item.path.clone(),
                name: item.name.clone(),
                reason,
                suggestion,
            });
            if out.len() >= MAX_REFUSED_LISTED {
                break;
            }
        }
        Ok(out)
    }

    /// [`copy_in`](Self::copy_in) where the host items in `renames` (by their path) get the
    /// name given instead of their own: what the user chose when asked about names the volume
    /// cannot hold.
    pub fn copy_in_renamed(
        &self,
        dir: NodeId,
        sources: &[PathBuf],
        renames: &HashMap<PathBuf, String>,
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, dir, |support| &support.create)?;
        // An NTFS volume also keeps the four dates, the attributes, the compression and the holes
        // of a sparse file, the named streams, the links and the hard-linked sets
        // (`y3-ntfs-write.md` section 11). The other formats take what they took before.
        let ntfs = self.fs.info().format == Some("NTFS");
        // FAT and exFAT keep the read-only, hidden, system and archive flags of a Windows source
        // (Y4 F4); they have no dates or streams to carry beyond what they took before.
        let fat = matches!(
            self.fs.info().format,
            Some("FAT12" | "FAT16" | "FAT32" | "exFAT")
        );
        let mut plan = plan_sources_with_links(
            sources,
            PlanLimits {
                max_children: MAX_CHILDREN,
                max_total: MAX_ENTRIES,
                max_depth: MAX_DEPTH,
            },
            ntfs,
        )?;
        for item in &mut plan.items {
            if let Some(name) = renames.get(&item.path) {
                item.name.clone_from(name);
            }
        }
        let mut taken = folded_names(self.fs.as_ref(), dir)?;
        let format = self.fs.info().format;
        let names = final_names(&plan, &mut taken, name_key(format), keeps_case(format))?;
        let skipped = unusable(&plan, &names, |name| {
            match writer.check_name(dir, name) {
                // A clash is for the top level to resolve (it did); below it the folder is new.
                Ok(()) | Err(Error::AlreadyExists { .. }) => Ok(false),
                Err(Error::InvalidName { .. }) => Ok(true),
                Err(other) => Err(other),
            }
        })?;
        let mut report = CopyInReport {
            skipped_links: plan.skipped_links,
            skipped_names: plan.skipped_names,
            ..CopyInReport::default()
        };
        self.dirty.store(true, Ordering::Release);
        let mut made: Vec<Option<NodeId>> = Vec::with_capacity(plan.items.len());
        let mut done = 0u64;
        // The files of this copy that have more than one host name, by host identity, so that a
        // hard-linked set stays one file with several names.
        let mut linked: HashMap<(u64, u64), NodeId> = HashMap::new();
        // One commit for many files, not one per file (`FileSystemWrite::batch`): what is
        // finished when a cancel or an error ends the loop is committed too.
        // Verify after write (Y5 A2): the files written, to read back once the batch committed.
        let mut written: Option<Vec<(NodeId, String, Expected)>> = self.verifies().then(Vec::new);
        // The permissions of the host items carry over (Y5 N2b item 7): the descriptor each new
        // item ends with, by plan index, for the items made below it. The target folder's own is
        // the start. Only on an NTFS volume, and only where the host can say (Windows).
        let dir_security = if ntfs {
            self.ntfs_descriptor(dir)
        } else {
            None
        };
        let mut inherited: HashMap<usize, NtfsDescriptor> = HashMap::new();
        let batched = writer.batch(&mut |w| {
            let verifying = written.is_some();
            // Set once a folder is filled: a compressed folder's flag is inherited, and every
            // item made inside a folder changes its dates.
            let mut folder_attributes: Vec<(NodeId, u32)> = Vec::new();
            let mut folder_times: Vec<(NodeId, SetTimes)> = Vec::new();
            for (index, item) in plan.items.iter().enumerate() {
                let name = names.get(index).map_or("", String::as_str);
                let parent = match item.parent {
                    None => Some(dir),
                    Some(p) => made.get(p).copied().flatten(),
                };
                let Some(parent) = parent.filter(|_| !skipped.get(index).copied().unwrap_or(true))
                else {
                    report.skipped_names = report.skipped_names.saturating_add(1);
                    made.push(None);
                    continue;
                };
                let report_progress = |bytes: u64, files: u64| {
                    progress(CopyInProgress {
                        bytes_done: bytes,
                        total_bytes: plan.bytes,
                        files_done: files,
                        current: name,
                    })
                };
                if !report_progress(done, report.files) {
                    return Err(Error::Cancelled);
                }
                if let Some(link) = &item.link {
                    let times = std::fs::symlink_metadata(&item.path)
                        .ok()
                        .as_ref()
                        .map(host_times)
                        .unwrap_or_default();
                    let kind = if link.junction {
                        LinkKind::Junction
                    } else {
                        LinkKind::Symlink {
                            directory: link.directory,
                        }
                    };
                    match w.create_link(parent, name, &link.target, kind, &times) {
                        Ok(node) => {
                            report.files = report.files.saturating_add(1);
                            if item.parent.is_none() {
                                report.names.push(name.to_owned());
                            }
                            made.push(Some(node));
                        }
                        // Refused before anything is staged (a target the volume cannot store).
                        Err(error) if refused(&error) => {
                            tracing::warn!(%error, "a link was left out of the copy");
                            report.skipped_links = report.skipped_links.saturating_add(1);
                            made.push(None);
                        }
                        Err(error) => return Err(error),
                    }
                    continue;
                }
                let node = if item.is_dir {
                    let host = (ntfs || fat)
                        .then(|| std::fs::metadata(&item.path).ok())
                        .flatten();
                    let times = host.as_ref().map(host_times).unwrap_or_default();
                    let dates = ntfs
                        .then(|| host_facts::open_folder(&item.path).ok())
                        .flatten()
                        .map(|folder| host_facts::times(&folder));
                    let node = w.create_dir(parent, name, &times)?;
                    if ntfs {
                        copy_streams(w, node, &item.path)?;
                        let above = item.parent.map_or(dir_security.as_ref(), |p| {
                            inherited.get(&p).or(dir_security.as_ref())
                        });
                        let carried = self.carried_security(
                            host_facts::security(&item.path).as_deref(),
                            above,
                            true,
                        );
                        Self::apply_carried(w, node, carried.as_ref());
                        // Where the host could not say, the folder has what creating it gave:
                        // what the one above passes on, or that one's own when it passes nothing.
                        let effective = carried.or_else(|| {
                            above.map(|a| inherit(a, true).unwrap_or_else(|| a.clone()))
                        });
                        if let Some(effective) = effective {
                            inherited.insert(index, effective);
                        }
                    }
                    if let Some(dates) = dates {
                        folder_times.push((node, dates));
                    }
                    // A folder without one of these keeps what the volume gave it.
                    if let Some(bits) = host.as_ref().and_then(host_attributes)
                        && bits & !FileAttributes::ARCHIVE != 0
                    {
                        folder_attributes.push((node, bits));
                    }
                    report.folders = report.folders.saturating_add(1);
                    node
                } else {
                    let file =
                        File::open(&item.path).map_err(|e| host_error("opening", &item.path, e))?;
                    // A file already copied under another name of its set gets this one too.
                    let identity = ntfs
                        .then(|| host_facts::file_id(&file))
                        .flatten()
                        .filter(|f| f.links > 1);
                    if let Some(id) = identity
                        && let Some(&first) = linked.get(&id.id)
                    {
                        match w.link(first, parent, name) {
                            Ok(()) => {
                                done = done.saturating_add(item.size);
                                report.files = report.files.saturating_add(1);
                                if item.parent.is_none() {
                                    report.names.push(name.to_owned());
                                }
                                made.push(Some(first));
                                continue;
                            }
                            // Copied on its own below.
                            Err(error) if refused(&error) => {
                                tracing::warn!(%error, "a hard link was copied as a file");
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    let host = file.metadata().ok();
                    let mut times = host.as_ref().map(host_times).unwrap_or_default();
                    if !ntfs {
                        times.created = None;
                    }
                    // Asked before the file is read, which may move its access date.
                    let dates = ntfs.then(|| host_facts::times(&file));
                    let holes = match &host {
                        Some(md) if ntfs => host_facts::holes(&file, md, item.size),
                        _ => Vec::new(),
                    };
                    let mut reader = BufReader::with_capacity(256 * 1024, file);
                    let mut prints = Fingerprinter::new();
                    let (base, files) = (done, report.files);
                    let mut sent_progress = |sent: u64| {
                        if report_progress(base.saturating_add(sent), files) {
                            ControlFlow::Continue(())
                        } else {
                            ControlFlow::Break(())
                        }
                    };
                    let node = if let Some(dates) = dates {
                        let attributes = host.as_ref().and_then(host_attributes);
                        let compressed =
                            attributes.is_some_and(|a| a & FileAttributes::COMPRESSED != 0);
                        let spec = NewFile {
                            len: item.size,
                            times,
                            attributes: attributes.map(FileAttributes),
                            compress: compressed.then_some(true),
                            holes,
                            ..NewFile::default()
                        };
                        let node = if spec.holes.is_empty() {
                            let mut tee;
                            let data: &mut dyn std::io::Read = if verifying {
                                tee = Tee::new(&mut reader, &mut prints);
                                &mut tee
                            } else {
                                &mut reader
                            };
                            let node =
                                w.create_file_with(parent, name, data, &spec, &mut sent_progress)?;
                            if let Some(written) = written.as_mut() {
                                written.push((
                                    node,
                                    name.to_owned(),
                                    Expected::Tee(prints.finish()),
                                ));
                            }
                            node
                        } else {
                            let mut data = SkipHoles::new(reader, spec.len, &spec.holes);
                            let node = w.create_file_with(
                                parent,
                                name,
                                &mut data,
                                &spec,
                                &mut sent_progress,
                            )?;
                            if let Some(written) = written.as_mut() {
                                written.push((
                                    node,
                                    name.to_owned(),
                                    Expected::Host(item.path.clone()),
                                ));
                            }
                            node
                        };
                        copy_streams(w, node, &item.path)?;
                        let above = item.parent.map_or(dir_security.as_ref(), |p| {
                            inherited.get(&p).or(dir_security.as_ref())
                        });
                        let carried = self.carried_security(
                            host_facts::security(&item.path).as_deref(),
                            above,
                            false,
                        );
                        Self::apply_carried(w, node, carried.as_ref());
                        set_dates(w, node, &dates)?;
                        if let Some(id) = identity {
                            linked.insert(id.id, node);
                        }
                        node
                    } else {
                        let len = item.size;
                        // A SquashFS or cramfs image records the file until Apply and reads it
                        // again from here then (`pending::with_source`); other volumes ignore it.
                        let source = Source::Host(item.path.clone());
                        let mut tee;
                        let data: &mut dyn std::io::Read = if verifying {
                            tee = Tee::new(&mut reader, &mut prints);
                            &mut tee
                        } else {
                            &mut reader
                        };
                        let node = with_source(source, || {
                            w.create_file(parent, name, data, len, &times, &mut sent_progress)
                        })?;
                        if let Some(written) = written.as_mut() {
                            written.push((node, name.to_owned(), Expected::Tee(prints.finish())));
                        }
                        if fat {
                            carry_fat_attributes(w, node, host.as_ref());
                        }
                        node
                    };
                    done = done.saturating_add(item.size);
                    report.files = report.files.saturating_add(1);
                    node
                };
                if item.parent.is_none() {
                    report.names.push(name.to_owned());
                }
                made.push(Some(node));
            }
            for (node, bits) in folder_attributes {
                if let Err(error) = w.set_attributes(node, FileAttributes(bits)) {
                    tracing::warn!(%error, "a copied folder kept its default attributes");
                }
            }
            // Last, the deeper folders first: nothing after this changes them.
            for (node, dates) in folder_times.iter().rev() {
                set_dates(w, *node, dates)?;
            }
            Ok(())
        });
        // After the commit, and also for the files finished before a cancel or an error: the
        // difference between what was written and what reads back outranks both.
        if let Some(written) = written.as_deref() {
            let files = report.files;
            self.verify_written(written, batched.is_err(), &mut |name| {
                let _ = progress(CopyInProgress {
                    bytes_done: plan.bytes,
                    total_bytes: plan.bytes,
                    files_done: files,
                    current: name,
                });
            })?;
        }
        batched?;
        report.bytes = done;
        Ok(report)
    }

    /// The volume can copy rows to a folder of its own without reading them out: it shares the
    /// blocks of a file (`clone_file`). Never waits on the volume's data.
    pub fn can_copy_within(&self) -> bool {
        // Cloning is a property of a file (`write_support(file).clone`); a volume offers the copy
        // where its files share blocks: APFS. HFS+ would lose forks in a plain copy. ext shares
        // nothing but its copy keeps what a paste through the host would lose: mode, owner,
        // extended attributes and ACLs, read and written inside the one session.
        //
        // NTFS (Y5 N2): the copy keeps the permissions. The owner and the explicit entries of
        // a descriptor stay, the entries inherited from the old parent go, and the new parent's
        // inheritable ones come in, as `robocopy /SEC` does; a paste through the host would give
        // the copy the destination's permissions alone.
        self.writable() && matches!(self.fs.info().format, Some("APFS" | "ext" | "NTFS"))
    }

    /// The descriptor a copy of an item with `source`'s permissions gets below a parent with
    /// `parent`'s: `None` outside NTFS and where either is missing or unreadable (the copy then
    /// keeps what creating it gave, the parent's inheritable entries).
    fn carried_security(
        &self,
        source: Option<&[u8]>,
        parent: Option<&NtfsDescriptor>,
        is_folder: bool,
    ) -> Option<NtfsDescriptor> {
        if self.fs.info().format != Some("NTFS") {
            return None;
        }
        let source = NtfsDescriptor::parse(source?).ok()?;
        Some(reinherit(&source, parent?, is_folder))
    }

    /// The raw descriptor of `node` of the NTFS volume `fs`; `None` elsewhere or when unreadable.
    fn ntfs_security_bytes(fs: &dyn FileSystem, node: NodeId) -> Option<Vec<u8>> {
        if fs.info().format != Some("NTFS") {
            return None;
        }
        fs.security(node).ok().flatten().map(|raw| raw.to_vec())
    }

    /// The descriptor of `node` on an NTFS volume, parsed; `None` elsewhere or when unreadable.
    fn ntfs_descriptor(&self, node: NodeId) -> Option<NtfsDescriptor> {
        if self.fs.info().format != Some("NTFS") {
            return None;
        }
        let raw = self.fs.security(node).ok().flatten()?;
        NtfsDescriptor::parse(&raw).ok()
    }

    /// Gives the new `made` the carried descriptor, best effort: a copy that keeps the
    /// permissions it was created with is still a copy of the data.
    fn apply_carried(w: &dyn FileSystemWrite, made: NodeId, carried: Option<&NtfsDescriptor>) {
        let Some(descriptor) = carried else { return };
        let Ok(bytes) = descriptor.to_bytes() else {
            return;
        };
        if let Err(error) = w.set_security(made, &bytes, ApplySecurity::ThisItem) {
            tracing::debug!(%error, "the permissions were not carried to the copy");
        }
    }

    /// Copies `items` (node and name, rows of this volume) into the folder `dir` of the same
    /// volume (`y3-apfs-write.md` section 10): a file shares its blocks with the original
    /// (`clone_file`, instant) and is read and written through only when the volume cannot
    /// share it; a folder is made and walked; a link or special file is left out and counted.
    /// Extended attributes go with a file and a folder. A name that is taken becomes "name (2)".
    /// `progress` returns false to cancel (finished items stay, the result is
    /// `Error::Cancelled`). The copies are committed when this returns.
    pub fn copy_within(
        &self,
        dir: NodeId,
        items: &[(NodeId, String)],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        self.copy_rows(None, dir, items, progress)
    }

    /// Copies rows (node and name) of the other open volume `from` into the folder `dir` of this
    /// one, read straight from it, with no host folder in between. Owner, extended attributes and
    /// named streams go with an item where both volumes are of one format, NTFS permissions
    /// between NTFS volumes, a resource fork to APFS and NTFS (as `AFP_Resource`). What cannot go
    /// is counted (`without_extras`). A name this volume cannot hold is left out and counted
    /// before the first write; names that meet in a volume that ignores case become "name (2)";
    /// an EFS file is left out (it is never decrypted onto another volume).
    pub fn copy_between(
        &self,
        from: &Arc<dyn FileSystem>,
        dir: NodeId,
        items: &[(NodeId, String)],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        let other = (!Arc::ptr_eq(from, &self.fs)).then_some(from.as_ref());
        self.copy_rows(other, dir, items, progress)
    }

    /// [`copy_within`](Self::copy_within) when `from` is `None`, else
    /// [`copy_between`](Self::copy_between).
    fn copy_rows(
        &self,
        from: Option<&dyn FileSystem>,
        dir: NodeId,
        items: &[(NodeId, String)],
        progress: &dyn Fn(CopyInProgress<'_>) -> bool,
    ) -> Result<CopyInReport> {
        let (_gate, writer) = self.write()?;
        Self::allowed(writer, dir, |support| &support.create)?;
        let format = self.fs.info().format;
        let source = Side {
            fs: from.unwrap_or(self.fs.as_ref()),
            across: from.is_some(),
            same_format: from.is_none_or(|from| from.info().format == format),
        };
        let mut fit = source.across.then_some(Fit {
            writer,
            dir,
            keeps_case: keeps_case(format),
            key: name_key(format),
            refused: 0,
        });
        let key = name_key(format);
        let mut taken = folded_names(self.fs.as_ref(), dir)?;
        // Everything is read before the first write (see `plan_rows`).
        let mut entries = 0usize;
        let mut plans = Vec::with_capacity(items.len());
        for (node, name) in items {
            let free = free_name_by(&taken, name, key);
            let name = match fit.as_mut() {
                // The name the volume must store is the one with the number.
                Some(fit) => match free {
                    Some(free) if fit.stores(&free)? => free,
                    _ => {
                        fit.refused = fit.refused.saturating_add(1);
                        continue;
                    }
                },
                None => free.ok_or_else(|| {
                    limit_error("tries for a free name", u64::from(MAX_NAME_TRIES))
                })?,
            };
            taken.insert(key(&name));
            plans.push(self.plan_rows(&source, *node, &name, 0, &mut entries, fit.as_mut())?);
        }
        let mut walk = Within {
            report: CopyInReport {
                skipped_names: fit.map_or(0, |fit| fit.refused),
                ..CopyInReport::default()
            },
            total: plans.iter().map(WithinPlan::bytes).sum(),
            progress,
            copies: std::collections::HashMap::new(),
            written: self.verifies().then(Vec::new),
            source,
        };
        let dir_security = self.ntfs_descriptor(dir);
        self.dirty.store(true, Ordering::Release);
        let batched = writer.batch(&mut |w| {
            for plan in &plans {
                self.apply_rows(w, plan, dir, dir_security.as_ref(), &mut walk)?;
                walk.report.names.push(plan.name.clone());
            }
            Ok(())
        });
        if let Some(written) = walk.written.take() {
            let (total, files) = (walk.total, walk.report.files);
            self.verify_written(&written, batched.is_err(), &mut |name| {
                let _ = (walk.progress)(CopyInProgress {
                    bytes_done: total,
                    total_bytes: total,
                    files_done: files,
                    current: name,
                });
            })?;
        }
        batched?;
        Ok(walk.report)
    }

    /// Reads what a copy of `node` needs (kind, size, dates, flags, link target, a folder's
    /// attributes and children, recursively) before the first write: a volume that commits
    /// before every read (APFS) then commits once for the job, not once per item. `fit` is for a
    /// copy from another volume.
    fn plan_rows(
        &self,
        source: &Side<'_>,
        node: NodeId,
        name: &str,
        depth: usize,
        entries: &mut usize,
        mut fit: Option<&mut Fit<'_>>,
    ) -> Result<WithinPlan> {
        if depth > MAX_DEPTH {
            return Err(limit_error("folder depth in one copy", MAX_DEPTH as u64));
        }
        *entries += 1;
        if *entries > MAX_ENTRIES {
            return Err(limit_error("items in one copy", MAX_ENTRIES as u64));
        }
        let md = source.fs.metadata(node)?;
        let mut plan = WithinPlan {
            node,
            name: name.to_owned(),
            kind: md.kind,
            size: md.size.unwrap_or(0),
            times: NewTimes {
                created: md.created,
                modified: md.modified,
            },
            hidden: md.flags.contains(EntryFlags::HIDDEN),
            attributes: source.fs.file_attributes(node).ok().flatten(),
            holes: match md.kind {
                NodeKind::File => source.fs.holes(node).unwrap_or_default(),
                _ => Vec::new(),
            },
            link_target: md.link_target,
            to_folder: md.flags.contains(EntryFlags::LINKS_TO_DIRECTORY),
            owner: md.owner.filter(|_| source.same_format),
            encrypted: md.flags.contains(EntryFlags::ENCRYPTED),
            security: Self::ntfs_security_bytes(source.fs, node),
            xattrs: Vec::new(),
            attributes_lost: false,
            children: Vec::new(),
        };
        if md.kind == NodeKind::Directory {
            if source.same_format {
                let (xattrs, all) = Self::read_xattrs(source.fs, node);
                plan.xattrs = xattrs;
                plan.attributes_lost = !all;
            } else {
                plan.attributes_lost = Self::has_xattrs(source.fs, node);
            }
            let mut taken = HashSet::new();
            for (child, child_name) in Self::children(source.fs, node)? {
                let child_name = match fit.as_deref_mut() {
                    Some(fit) => match fit.child(&mut taken, child_name)? {
                        Some(name) => name,
                        None => continue,
                    },
                    None => child_name,
                };
                plan.children.push(self.plan_rows(
                    source,
                    child,
                    &child_name,
                    depth + 1,
                    entries,
                    fit.as_deref_mut(),
                )?);
            }
        }
        Ok(plan)
    }

    /// Writes the copy of the planned item under `parent`. Only writes, except a file that is
    /// read and written through: from another volume, or one this volume cannot share.
    fn apply_rows(
        &self,
        w: &dyn FileSystemWrite,
        item: &WithinPlan,
        parent: NodeId,
        parent_security: Option<&NtfsDescriptor>,
        walk: &mut Within<'_>,
    ) -> Result<()> {
        match item.kind {
            NodeKind::Directory => {
                let made = match item.owner {
                    Some(owner) => w.create_dir_as(parent, &item.name, &item.times, owner)?,
                    None => w.create_dir(parent, &item.name, &item.times)?,
                };
                walk.report.folders = walk.report.folders.saturating_add(1);
                let carried =
                    self.carried_security(item.security.as_deref(), parent_security, true);
                Self::apply_carried(w, made, carried.as_ref());
                let mut whole = Self::write_xattrs(w, made, &item.xattrs) && !item.attributes_lost;
                for child in &item.children {
                    self.apply_rows(w, child, made, carried.as_ref().or(parent_security), walk)?;
                }
                // Last: a compressed folder passes the flag on, and every child made moves the
                // folder's dates.
                whole &= self.carry_attributes(w, made, item);
                if !whole {
                    walk.report.without_extras = walk.report.without_extras.saturating_add(1);
                }
                set_dates(
                    w,
                    made,
                    &SetTimes {
                        created: item.times.created,
                        modified: item.times.modified,
                        ..SetTimes::default()
                    },
                )
            }
            NodeKind::File => {
                if item.encrypted {
                    walk.report.skipped_names = walk.report.skipped_names.saturating_add(1);
                    return Ok(());
                }
                if !(walk.progress)(CopyInProgress {
                    bytes_done: walk.report.bytes,
                    total_bytes: walk.total,
                    files_done: walk.report.files,
                    current: &item.name,
                }) {
                    return Err(Error::Cancelled);
                }
                if let Some(&copy) = walk.copies.get(&item.node)
                    && w.link(copy, parent, &item.name).is_ok()
                {
                    // A further name of a hard-linked file: one more name for the copy.
                    walk.report.files = walk.report.files.saturating_add(1);
                    return Ok(());
                }
                // Blocks are shared inside one volume only; a node of another volume means
                // nothing here.
                let cloned = if walk.source.across {
                    None
                } else {
                    match w.clone_file(item.node, parent, &item.name) {
                        Ok(copy) => Some(copy),
                        // The volume cannot share this file (too many pieces): its bytes are
                        // read and written, with its attributes.
                        Err(Error::Unsupported(_)) => None,
                        Err(other) => return Err(other),
                    }
                };
                let (made, len) = match cloned {
                    Some(copy) => (copy, item.size),
                    None => self.write_through(w, item, parent, parent_security, walk)?,
                };
                walk.copies.insert(item.node, made);
                walk.report.files = walk.report.files.saturating_add(1);
                walk.report.bytes = walk.report.bytes.saturating_add(len);
                Ok(())
            }
            NodeKind::Symlink => {
                let made = item.link_target.as_deref().map(|target| {
                    w.create_link(
                        parent,
                        &item.name,
                        target,
                        LinkKind::Symlink {
                            directory: item.to_folder,
                        },
                        &item.times,
                    )
                });
                match made {
                    Some(Ok(link)) => {
                        walk.report.files = walk.report.files.saturating_add(1);
                        // The link's owner is kept where the volume has owners (best effort).
                        if let Some(owner) = item.owner {
                            let _ = w.set_owner(link, owner.user, owner.group);
                        }
                    }
                    Some(Err(Error::Unsupported(_))) | None => {
                        walk.report.skipped_links = walk.report.skipped_links.saturating_add(1);
                    }
                    Some(Err(other)) => return Err(other),
                }
                Ok(())
            }
            _ => {
                walk.report.skipped_links = walk.report.skipped_links.saturating_add(1);
                Ok(())
            }
        }
    }

    /// The attributes of the planned item onto its copy `made`, as far as this volume keeps
    /// them. `false` when read-only, system or compressed stayed behind (hidden goes across
    /// every format; archive is only a backup mark and is not counted).
    fn carry_attributes(&self, w: &dyn FileSystemWrite, made: NodeId, item: &WithinPlan) -> bool {
        let format = self.fs.info().format;
        let bits = item.attributes.map_or(0, |a| a.0);
        let (kept, value) = match format {
            Some("NTFS") => {
                let hidden =
                    u32::from(item.hidden && item.attributes.is_none()) * FileAttributes::HIDDEN;
                (bits, bits | hidden)
            }
            Some("FAT12" | "FAT16" | "FAT32" | "exFAT") => {
                let kept = bits
                    & (FileAttributes::READ_ONLY | FileAttributes::HIDDEN | FileAttributes::SYSTEM);
                let hidden = u32::from(item.hidden) * FileAttributes::HIDDEN;
                (kept, kept | hidden | (bits & FileAttributes::ARCHIVE))
            }
            _ => (0, u32::from(item.hidden) * FileAttributes::HIDDEN),
        };
        // A file on NTFS was made with its bits; a folder gets them here.
        let made_with =
            format == Some("NTFS") && item.kind == NodeKind::File && item.attributes.is_some();
        let applied = if value == 0 || made_with {
            true
        } else {
            w.set_attributes(made, FileAttributes(value)).is_ok()
        };
        let counted =
            FileAttributes::READ_ONLY | FileAttributes::SYSTEM | FileAttributes::COMPRESSED;
        bits & counted & !kept == 0 && (applied || kept & counted == 0)
    }

    /// Reads the bytes of the planned file and writes them as a new file under `parent`, then
    /// what goes with them: hidden, extended attributes, a resource fork and the permissions.
    fn write_through(
        &self,
        w: &dyn FileSystemWrite,
        item: &WithinPlan,
        parent: NodeId,
        parent_security: Option<&NtfsDescriptor>,
        walk: &mut Within<'_>,
    ) -> Result<(NodeId, u64)> {
        let source = walk
            .source
            .fs
            .open(item.node, disk_atlas_lib::fs::Stream::Data)?;
        // The stream's own length: a source that reports no size must not make an empty copy.
        let len = source.len();
        let ntfs = self.fs.info().format == Some("NTFS");
        // Holes are kept where the volume written has sparse files; elsewhere they are zeros.
        let holes: &[std::ops::Range<u64>] = match self.fs.info().format {
            Some("NTFS" | "APFS") if item.holes.iter().all(|h| h.end <= len) => &item.holes,
            _ => &[],
        };
        let whole_source = (!holes.is_empty()).then(|| Arc::clone(&source));
        let mut reader = BlockReader { source, pos: 0 };
        let mut prints = Fingerprinter::new();
        let mut tee;
        let mut skipping;
        let data: &mut dyn std::io::Read = if !holes.is_empty() {
            // Read back against the source itself: what is sent leaves the holes out.
            skipping = SkipHoles::new(reader, len, holes);
            &mut skipping
        } else if walk.written.is_some() {
            tee = Tee::new(&mut reader, &mut prints);
            &mut tee
        } else {
            &mut reader
        };
        let (base, total, files, progress) = (
            walk.report.bytes,
            walk.total,
            walk.report.files,
            walk.progress,
        );
        let mut sent = |sent: u64| {
            if progress(CopyInProgress {
                bytes_done: base.saturating_add(sent),
                total_bytes: total,
                files_done: files,
                current: &item.name,
            }) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        };
        let spec = NewFile {
            len,
            times: item.times,
            unix: item.owner.map(UnixMeta::from),
            attributes: item.attributes.filter(|_| ntfs),
            compress: (ntfs
                && item
                    .attributes
                    .is_some_and(|a| a.has(FileAttributes::COMPRESSED)))
            .then_some(true),
            holes: holes.to_vec(),
        };
        let made = w.create_file_with(parent, &item.name, data, &spec, &mut sent)?;
        if let Some(written) = walk.written.as_mut() {
            let expected = match whole_source {
                Some(source) => Expected::Source(source),
                None => Expected::Tee(prints.finish()),
            };
            written.push((made, item.name.clone(), expected));
        }
        let mut whole = if walk.source.same_format {
            let (xattrs, all) = Self::read_xattrs(walk.source.fs, item.node);
            Self::write_xattrs(w, made, &xattrs) && all
        } else {
            !Self::has_xattrs(walk.source.fs, item.node)
        };
        whole &= self.copy_fork(w, made, item, walk)?;
        whole &= self.carry_attributes(w, made, item);
        if !whole {
            walk.report.without_extras = walk.report.without_extras.saturating_add(1);
        }
        let carried = self.carried_security(item.security.as_deref(), parent_security, false);
        Self::apply_carried(w, made, carried.as_ref());
        // Writing a stream may have moved the dates.
        set_dates(
            w,
            made,
            &SetTimes {
                created: item.times.created,
                modified: item.times.modified,
                ..SetTimes::default()
            },
        )?;
        Ok((made, len))
    }

    /// The resource fork of the planned file onto its copy `made`: APFS keeps it as the fork,
    /// NTFS as the stream `AFP_Resource`. `false` when the file has one that did not go.
    fn copy_fork(
        &self,
        w: &dyn FileSystemWrite,
        made: NodeId,
        item: &WithinPlan,
        walk: &Within<'_>,
    ) -> Result<bool> {
        if !walk.source.fs.info().resource_forks {
            return Ok(true);
        }
        let fork = match walk
            .source
            .fs
            .open(item.node, disk_atlas_lib::fs::Stream::Resource)
        {
            Ok(fork) => fork,
            Err(Error::NoSuchStream { .. }) => return Ok(true),
            Err(error) => {
                tracing::warn!(%error, "a resource fork could not be read");
                return Ok(false);
            }
        };
        let len = fork.len();
        if len == 0 {
            return Ok(true);
        }
        if !matches!(self.fs.info().format, Some("APFS" | "NTFS")) {
            return Ok(false);
        }
        let mut reader = BlockReader {
            source: fork,
            pos: 0,
        };
        let (total, files, progress) = (walk.total, walk.report.files, walk.progress);
        let base = walk.report.bytes.saturating_add(item.size);
        let written = w.write_xattr(made, "AFP_Resource", &mut reader, len, &mut |_| {
            // The fork is not in the total: the bar rests while it goes.
            if progress(CopyInProgress {
                bytes_done: base,
                total_bytes: total,
                files_done: files,
                current: &item.name,
            }) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        match written {
            Ok(()) => Ok(true),
            Err(error) if refused(&error) => {
                tracing::warn!(%error, "a resource fork was left out of the copy");
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// The entries of the folder `dir`, as (node, name). Bounded by [`MAX_CHILDREN`].
    fn children(fs: &dyn FileSystem, dir: NodeId) -> Result<Vec<(NodeId, String)>> {
        let mut out = Vec::new();
        let mut stream = fs.read_dir(dir)?;
        let mut batch = DirBatch::new();
        let mut empty = 0u32;
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, BATCH)?;
            if batch.is_empty() && progress == DirProgress::More {
                empty += 1;
                if empty > MAX_EMPTY_BATCHES {
                    return Err(limit_error(
                        "empty batches in one folder",
                        u64::from(MAX_EMPTY_BATCHES),
                    ));
                }
            } else {
                empty = 0;
            }
            for entry in batch.iter() {
                if out.len() >= MAX_CHILDREN {
                    return Err(limit_error("entries in one folder", MAX_CHILDREN as u64));
                }
                out.push((entry.node, entry.name.to_owned()));
            }
            if progress == DirProgress::Done {
                return Ok(out);
            }
        }
    }

    /// The extended attributes of `node` (name and value), best effort: a copy without one is
    /// still a copy of the data. The flag is `false` when one could not be read.
    fn read_xattrs(fs: &dyn FileSystem, node: NodeId) -> (Vec<(String, Vec<u8>)>, bool) {
        const MAX_VALUE: usize = 16 << 20;
        let Ok(names) = fs.xattrs(node) else {
            return (Vec::new(), false);
        };
        let mut all = true;
        let values = names
            .into_iter()
            .filter_map(|info| match fs.read_xattr(node, &info.name, MAX_VALUE) {
                Ok(Some(value)) => Some((info.name, value)),
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(%error, name = %info.name, "an attribute could not be read");
                    all = false;
                    None
                }
            })
            .collect();
        (values, all)
    }

    /// Whether `node` has extended attributes or named streams a copy would leave behind.
    fn has_xattrs(fs: &dyn FileSystem, node: NodeId) -> bool {
        fs.xattrs(node).map_or(true, |names| !names.is_empty())
    }

    /// Writes `attributes` to `to`, best effort (a volume that stores none says `Unsupported`).
    /// `false` when one did not go.
    fn write_xattrs(w: &dyn FileSystemWrite, to: NodeId, attributes: &[(String, Vec<u8>)]) -> bool {
        let mut all = true;
        for (name, value) in attributes {
            if let Err(error) = w.write_xattr(
                to,
                name,
                &mut value.as_slice(),
                value.len() as u64,
                &mut |_| ControlFlow::Continue(()),
            ) {
                tracing::debug!(%error, name = %name, "an attribute was not copied");
                all = false;
            }
        }
        all
    }

    /// Writes everything out and marks the volume cleanly unmounted, after the operations
    /// already running end. From then on every operation is refused. A failed close leaves
    /// writing on. Closing twice is a no-op.
    pub fn close(&self) -> Result<()> {
        let _gate = self.gate.write().unwrap_or_else(PoisonError::into_inner);
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        let writer = self.fs.writer().ok_or_else(|| Error::ReadOnly {
            reason: "the volume is not open for writing".into(),
        })?;
        writer.close()?;
        self.dirty.store(false, Ordering::Release);
        self.closed.store(true, Ordering::Release);
        Ok(())
    }

    /// Marks the volume cleanly unmounted when it was written to and no operation has run for
    /// `idle` (NTFS design 4.2). Writing stays on: the next operation marks it dirty again.
    /// Never waits for a running operation. True when the volume was closed. A failure is
    /// reported once; turning writing off closes again.
    pub fn close_if_idle(&self, idle: Duration) -> Result<bool> {
        let Ok(_gate) = self.gate.try_write() else {
            return Ok(false);
        };
        let quiet = self
            .quiet_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();
        if self.closed.load(Ordering::Acquire) || quiet < idle {
            return Ok(false);
        }
        let Some(writer) = self.fs.writer() else {
            return Ok(false);
        };
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(false);
        }
        writer.close()?;
        Ok(true)
    }
}

impl Drop for HfsWriter {
    /// The last line of defence: a volume that was written to and never closed is closed here.
    /// The app closes explicitly, on the background executor, before this runs.
    fn drop(&mut self) {
        if self.dirty.swap(false, Ordering::AcqRel)
            && let Some(writer) = self.fs.writer()
            && let Err(error) = writer.close()
        {
            tracing::warn!(%error, "closing a written volume on drop failed");
        }
    }
}

/// An error said before anything was staged: the volume does not take this one item, and the
/// rest of the copy goes on.
fn refused(error: &Error) -> bool {
    matches!(
        error,
        Error::Unsupported(_) | Error::InvalidName { .. } | Error::ReadOnly { .. }
    )
}

/// Gives the new file `node` the named streams of the host file at `path` (alternate data
/// streams, or a Mac file's Finder info and resource fork as `AFP_AfpInfo` and `AFP_Resource`).
/// A stream the volume refuses, or that cannot be opened, is left out with a warning.
fn copy_streams(w: &dyn FileSystemWrite, node: NodeId, path: &std::path::Path) -> Result<()> {
    for stream in host_facts::streams(path) {
        let mut data = match stream.open() {
            Ok(data) => data,
            Err(error) => {
                tracing::warn!(%error, stream = %stream.name, "a stream could not be read");
                continue;
            }
        };
        let mut go = |_: u64| ControlFlow::Continue(());
        match w.write_xattr(node, &stream.name, &mut data, stream.len, &mut go) {
            Ok(()) => {}
            Err(error) if refused(&error) => {
                tracing::warn!(%error, stream = %stream.name, "a stream was left out of the copy");
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Gives a copied item its dates. An item the volume refuses to date keeps those of the copy.
/// Any other failure ends the copy: in a batch it may have dropped what was not yet committed.
fn set_dates(w: &dyn FileSystemWrite, node: NodeId, dates: &SetTimes) -> Result<()> {
    match w.set_times(node, dates) {
        // Both are said before anything is staged.
        Err(error @ (Error::Unsupported(_) | Error::ReadOnly { .. })) => {
            tracing::warn!(%error, "a copied item kept the dates of the copy");
            Ok(())
        }
        other => other,
    }
}

/// The dates of a host file or folder that a copy can give the new item.
fn host_times(md: &std::fs::Metadata) -> NewTimes {
    NewTimes {
        created: md.created().ok().map(Timestamp::from_system_time),
        modified: md.modified().ok().map(Timestamp::from_system_time),
    }
}

/// The attributes of a host item that a copy into NTFS carries: read-only, hidden, system,
/// archive and compressed. `None` where the host has no such attributes.
/// Gives the new FAT or exFAT file `node` the read-only, hidden and system flags of its Windows source
/// (the archive flag is the volume's own default). A volume that refuses leaves the file as made.
fn carry_fat_attributes(w: &dyn FileSystemWrite, node: NodeId, host: Option<&std::fs::Metadata>) {
    let carried = FileAttributes::READ_ONLY | FileAttributes::HIDDEN | FileAttributes::SYSTEM;
    let Some(bits) = host.and_then(host_attributes).map(|bits| bits & carried) else {
        return;
    };
    if bits != 0
        && let Err(error) = w.set_attributes(node, FileAttributes(bits | FileAttributes::ARCHIVE))
    {
        tracing::warn!(%error, "a copied file kept its default attributes");
    }
}

#[cfg(windows)]
fn host_attributes(md: &std::fs::Metadata) -> Option<u32> {
    use std::os::windows::fs::MetadataExt;
    let carried = FileAttributes::READ_ONLY
        | FileAttributes::HIDDEN
        | FileAttributes::SYSTEM
        | FileAttributes::ARCHIVE
        | FileAttributes::COMPRESSED;
    Some(md.file_attributes() & carried)
}

#[cfg(not(windows))]
fn host_attributes(_: &std::fs::Metadata) -> Option<u32> {
    None
}

/// What a written file must read back as.
enum Expected {
    /// The fingerprint of the bytes as they were handed to the volume.
    Tee(Fingerprint),
    /// The host file at this path, read again (a file written around its holes).
    Host(PathBuf),
    /// The stream copied from, read again (likewise, between volumes).
    Source(Arc<dyn disk_atlas_lib::io::block::BlockSource>),
}

/// What a copy within one volume carries from item to item.
struct Within<'a> {
    report: CopyInReport,
    /// Bytes of the files in the plan, for the progress.
    total: u64,
    progress: &'a dyn Fn(CopyInProgress<'_>) -> bool,
    /// The copy made of each source file so far: a second name for the same source node (a
    /// hard link) becomes a second name for the copy, where the volume has hard links.
    copies: std::collections::HashMap<NodeId, NodeId>,
    /// Verify after write: the files this copy read and wrote, to read back once committed
    /// (`None` when the policy does not ask for it).
    written: Option<Vec<(NodeId, String, Expected)>>,
    source: Side<'a>,
}

/// The volume a copy of rows reads.
struct Side<'a> {
    fs: &'a dyn FileSystem,
    /// Another volume than the one written: its blocks cannot be shared.
    across: bool,
    /// Owners, extended attributes and named streams mean the same on both.
    same_format: bool,
}

/// What a copy from another volume needs to know about the one written, to name each item
/// before the first write.
struct Fit<'a> {
    writer: &'a dyn FileSystemWrite,
    dir: NodeId,
    /// The volume tells "a" from "A".
    keeps_case: bool,
    /// Which names the volume holds to be one ([`name_key`]).
    key: fn(&str) -> String,
    /// Items left out because the volume cannot hold their name.
    refused: u64,
}

impl Fit<'_> {
    /// Whether the volume can store `name` (asked of the folder pasted into: the folders made
    /// below it do not exist yet).
    fn stores(&self, name: &str) -> Result<bool> {
        match self.writer.check_name(self.dir, name) {
            Ok(()) | Err(Error::AlreadyExists { .. }) => Ok(true),
            Err(Error::InvalidName { .. }) => Ok(false),
            Err(other) => Err(other),
        }
    }

    /// The name of an item inside a copied folder whose names so far are `taken`; `None` when it
    /// is left out (counted).
    fn child(&mut self, taken: &mut HashSet<String>, name: String) -> Result<Option<String>> {
        let name = if self.keeps_case {
            Some(name)
        } else {
            free_name_by(taken, &name, self.key)
        };
        match name {
            Some(name) if self.stores(&name)? => {
                if !self.keeps_case {
                    taken.insert((self.key)(&name));
                }
                Ok(Some(name))
            }
            _ => {
                self.refused = self.refused.saturating_add(1);
                Ok(None)
            }
        }
    }
}

/// One item of a copy of rows, read before anything is written.
struct WithinPlan {
    node: NodeId,
    name: String,
    kind: NodeKind,
    size: u64,
    times: NewTimes,
    hidden: bool,
    /// The Windows attributes where the source records them (NTFS).
    attributes: Option<FileAttributes>,
    /// The holes of a sparse file, kept where the volume written has them.
    holes: Vec<std::ops::Range<u64>>,
    link_target: Option<String>,
    /// A symbolic link to a folder, which NTFS records on the link.
    to_folder: bool,
    /// Mode and owner as the volume records them (ext, HFS+, APFS), kept by a copy that reads
    /// and writes the bytes.
    owner: Option<Owner>,
    /// An EFS file: its content cannot be read without the owner's key, so a copy leaves it out.
    encrypted: bool,
    /// The NTFS security descriptor of the source, carried to the copy.
    security: Option<Vec<u8>>,
    xattrs: Vec<(String, Vec<u8>)>,
    /// A folder's attributes that will not go (a file's are read when it is written).
    attributes_lost: bool,
    children: Vec<WithinPlan>,
}

impl WithinPlan {
    fn bytes(&self) -> u64 {
        let own = if self.kind == NodeKind::File {
            self.size
        } else {
            0
        };
        own.saturating_add(self.children.iter().map(Self::bytes).sum())
    }
}

/// A file of the volume as a reader, straight from its blocks.
struct BlockReader {
    source: Arc<dyn disk_atlas_lib::io::block::BlockSource>,
    pos: u64,
}

impl std::io::Read for BlockReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let left = self.source.len().saturating_sub(self.pos);
        let n = usize::try_from(left).unwrap_or(usize::MAX).min(out.len());
        let Some(buf) = out.get_mut(..n) else {
            return Ok(0);
        };
        if n == 0 {
            return Ok(0);
        }
        self.source
            .read_bulk(self.pos, buf)
            .map_err(std::io::Error::other)?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}

/// Only forward and from the start, which is all [`SkipHoles`] asks.
impl std::io::Seek for BlockReader {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.pos = match to {
            std::io::SeekFrom::Start(at) => Some(at),
            std::io::SeekFrom::Current(by) => self.pos.checked_add_signed(by),
            std::io::SeekFrom::End(by) => self.source.len().checked_add_signed(by),
        }
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

/// One item picked for deleting: its node and, when known, the folder it is in and its name.
struct Top {
    node: NodeId,
    name: Option<(NodeId, String)>,
}

/// One node to remove, with the folder and name it was found under when they were asked for.
struct Doomed {
    node: NodeId,
    dir: bool,
    name: Option<(NodeId, String)>,
}

/// What to remove for a delete of `tops`, every folder before what is in it. Bounded by
/// [`MAX_ENTRIES`] and by a visited set, so a loop in a damaged folder tree ends. `names` asks
/// for the folder and name of what is found inside the folders; a file is then listed once per
/// name it has in the tree (a hard link has several), a folder once.
fn delete_order(fs: &dyn FileSystem, tops: &[Top], names: bool) -> Result<Vec<Doomed>> {
    let mut order: Vec<Doomed> = Vec::new();
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut folders: Vec<NodeId> = Vec::new();
    for top in tops {
        let dir = fs.metadata(top.node)?.kind == NodeKind::Directory;
        // Two picked names of one file share a node; each still goes.
        if (dir || !names || top.name.is_none()) && !seen.insert(top.node) {
            continue;
        }
        order.push(Doomed {
            node: top.node,
            dir,
            name: top.name.clone(),
        });
        if dir {
            folders.push(top.node);
        }
    }
    let mut batch = DirBatch::new();
    // Each folder is expanded once: it enters `folders` only when first seen.
    while let Some(folder) = folders.pop() {
        let mut stream = fs.read_dir(folder)?;
        let mut empty = 0u32;
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, BATCH)?;
            if batch.is_empty() && progress == DirProgress::More {
                empty += 1;
                if empty > MAX_EMPTY_BATCHES {
                    return Err(limit_error(
                        "empty batches in one folder",
                        u64::from(MAX_EMPTY_BATCHES),
                    ));
                }
            } else {
                empty = 0;
            }
            for entry in batch.iter() {
                if order.len() >= MAX_ENTRIES {
                    return Err(limit_error("items in one delete", MAX_ENTRIES as u64));
                }
                let dir = entry.kind == NodeKind::Directory;
                if (dir || !names) && !seen.insert(entry.node) {
                    continue;
                }
                order.push(Doomed {
                    node: entry.node,
                    dir,
                    name: names.then(|| (folder, entry.name.to_owned())),
                });
                if dir {
                    folders.push(entry.node);
                }
            }
            if progress == DirProgress::Done {
                break;
            }
        }
    }
    Ok(order)
}

/// The volume tells "a" from "A".
fn keeps_case(format: Option<&str>) -> bool {
    matches!(format, Some("ext" | "Btrfs" | "XFS" | "F2FS"))
}

/// The form of a name under which a volume of `format` holds two names to be one. A Mac
/// volume takes "\u{e9}" and "e" with a combining accent for the same name.
fn name_key(format: Option<&str>) -> fn(&str) -> String {
    fn mac(name: &str) -> String {
        let mut units = Vec::new();
        unicode::decompose(name, &mut units);
        fold(&String::from_utf16_lossy(&units))
    }
    match format {
        Some("HFS" | "HFS+" | "HFSX" | "APFS") => mac,
        _ => fold,
    }
}

/// The names in `dir`, folded for comparing without case. Bounded by [`MAX_CHILDREN`].
fn folded_names(fs: &dyn FileSystem, dir: NodeId) -> Result<HashSet<String>> {
    let key = name_key(fs.info().format);
    let mut names = HashSet::new();
    let mut stream = fs.read_dir(dir)?;
    let mut batch = DirBatch::new();
    let mut empty = 0u32;
    loop {
        batch.clear();
        let progress = stream.next_batch(&mut batch, BATCH)?;
        if batch.is_empty() && progress == DirProgress::More {
            empty += 1;
            if empty > MAX_EMPTY_BATCHES {
                return Err(limit_error(
                    "empty batches in one folder",
                    u64::from(MAX_EMPTY_BATCHES),
                ));
            }
        } else {
            empty = 0;
        }
        for entry in batch.iter() {
            if names.len() >= MAX_CHILDREN {
                return Err(limit_error("entries in one folder", MAX_CHILDREN as u64));
            }
            names.insert(key(entry.name));
        }
        if progress == DirProgress::Done {
            return Ok(names);
        }
    }
}

/// The name each planned item gets on the volume: a top-level name that is taken becomes
/// "name (2)" and so on (and is then taken); the others keep theirs.
fn final_names(
    plan: &Plan,
    taken: &mut HashSet<String>,
    key: fn(&str) -> String,
    keeps_case: bool,
) -> Result<Vec<String>> {
    let mut names = Vec::with_capacity(plan.items.len());
    // Names taken inside each planned folder: two host files can be one name to the volume.
    let mut inside: HashMap<usize, HashSet<String>> = HashMap::new();
    for item in &plan.items {
        let taken = match item.parent {
            Some(_) if keeps_case => {
                names.push(item.name.clone());
                continue;
            }
            Some(parent) => inside.entry(parent).or_default(),
            None => &mut *taken,
        };
        let name = free_name_by(taken, &item.name, key)
            .ok_or_else(|| limit_error("tries for a free name", u64::from(MAX_NAME_TRIES)))?;
        taken.insert(key(&name));
        names.push(name);
    }
    Ok(names)
}

/// For each planned item, true when it is left out: the volume cannot store its name
/// (`name_refused` says so), or it lies inside an item that is left out.
fn unusable(
    plan: &Plan,
    names: &[String],
    mut name_refused: impl FnMut(&str) -> Result<bool>,
) -> Result<Vec<bool>> {
    let mut skipped: Vec<bool> = Vec::with_capacity(plan.items.len());
    for (index, item) in plan.items.iter().enumerate() {
        let inside = item
            .parent
            .is_some_and(|p| skipped.get(p).copied().unwrap_or(true));
        let refused = !inside && name_refused(names.get(index).map_or("", String::as_str))?;
        skipped.push(inside || refused);
    }
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use disk_atlas_lib::fs::{DirEntry, DirStream, EntryFlags, Metadata, WriteSupport};

    use super::*;

    /// A volume in memory: folders and files by id, with a record of what was done to it.
    struct Mem {
        /// id -> (parent, name, is_dir)
        nodes: Mutex<HashMap<u64, (u64, String, bool)>>,
        log: Mutex<Vec<String>>,
        next: Mutex<u64>,
        /// Names `check_name` refuses.
        bad: &'static str,
        /// The volume has hard links (`WriteSupport::links` is allowed).
        links: bool,
        /// Extra names of a node: (parent, name, node).
        aliases: Mutex<Vec<(u64, String, u64)>>,
        /// What each file holds, so a copy can be read back (verify after write).
        contents: Mutex<HashMap<u64, Vec<u8>>>,
        /// The volume stores every file with its first byte flipped.
        corrupt: std::sync::atomic::AtomicBool,
    }

    impl Mem {
        fn new(bad: &'static str) -> Arc<Self> {
            let mem = Self {
                nodes: Mutex::new(HashMap::new()),
                log: Mutex::new(Vec::new()),
                next: Mutex::new(100),
                bad,
                links: false,
                aliases: Mutex::new(Vec::new()),
                contents: Mutex::new(HashMap::new()),
                corrupt: AtomicBool::new(false),
            };
            Arc::new(mem)
        }

        fn add(&self, parent: u64, name: &str, dir: bool) -> u64 {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            self.nodes
                .lock()
                .unwrap()
                .insert(*next, (parent, name.to_owned(), dir));
            *next
        }

        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    struct Stream(Vec<(u64, String, bool)>);

    impl DirStream for Stream {
        fn next_batch(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
            for (id, name, dir) in self.0.drain(..self.0.len().min(max)) {
                out.push(DirEntry {
                    node: NodeId(id),
                    name: &name,
                    kind: if dir {
                        NodeKind::Directory
                    } else {
                        NodeKind::File
                    },
                    size: None,
                    resource_size: None,
                    modified: None,
                    flags: EntryFlags::EMPTY,
                });
            }
            Ok(if self.0.is_empty() {
                DirProgress::Done
            } else {
                DirProgress::More
            })
        }
    }

    impl FileSystem for Mem {
        fn info(&self) -> disk_atlas_lib::fs::VolumeInfo {
            disk_atlas_lib::fs::VolumeInfo::new("mem")
        }
        fn open(
            &self,
            node: NodeId,
            _stream: disk_atlas_lib::fs::Stream,
        ) -> Result<Arc<dyn disk_atlas_lib::io::block::BlockSource>> {
            let bytes = self
                .contents
                .lock()
                .unwrap()
                .get(&node.0)
                .cloned()
                .ok_or(Error::NotFound { node: node.0 })?;
            Ok(Arc::new(disk_atlas_lib::io::block::MemSource::new(bytes)))
        }
        fn root(&self) -> NodeId {
            NodeId(2)
        }
        fn metadata(&self, node: NodeId) -> Result<Metadata> {
            let nodes = self.nodes.lock().unwrap();
            let (_, _, dir) = nodes.get(&node.0).ok_or(Error::NotFound { node: node.0 })?;
            Ok(Metadata {
                node,
                kind: if *dir {
                    NodeKind::Directory
                } else {
                    NodeKind::File
                },
                size: None,
                resource_size: None,
                created: None,
                modified: None,
                accessed: None,
                flags: EntryFlags::EMPTY,
                link_target: None,
                finder_codes: None,
                owner: None,
                attributes: None,
                finder_info: None,
            })
        }
        fn lookup(&self, _dir: NodeId, _name: &str) -> Result<Option<NodeId>> {
            Ok(None)
        }
        fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
            let mut kids: Vec<(u64, String, bool)> = self
                .nodes
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, (parent, _, _))| *parent == dir.0)
                .map(|(id, (_, name, dir))| (*id, name.clone(), *dir))
                .collect();
            kids.extend(
                self.aliases
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(parent, _, _)| *parent == dir.0)
                    .map(|(_, name, node)| (*node, name.clone(), false)),
            );
            kids.sort();
            Ok(Box::new(Stream(kids)))
        }
        fn writer(&self) -> Option<&dyn FileSystemWrite> {
            Some(self)
        }
    }

    impl FileSystemWrite for Mem {
        fn write_support(&self, _node: NodeId) -> WriteSupport {
            let mut support = WriteSupport::all();
            if self.links {
                support.links = Allowed::Yes;
            }
            support
        }
        fn remove_name(&self, parent: NodeId, name: &str) -> Result<()> {
            if !self.links {
                return Err(Error::unsupported("removing one name of a linked item"));
            }
            let mut aliases = self.aliases.lock().unwrap();
            let mut nodes = self.nodes.lock().unwrap();
            if let Some(at) = aliases
                .iter()
                .position(|(p, n, _)| *p == parent.0 && n == name)
            {
                aliases.remove(at);
            } else {
                let id = nodes
                    .iter()
                    .find(|(_, (p, n, _))| *p == parent.0 && n == name)
                    .map(|(id, _)| *id)
                    .ok_or(Error::NotFound { node: parent.0 })?;
                nodes.remove(&id);
            }
            self.log.lock().unwrap().push(format!("remove_name {name}"));
            Ok(())
        }
        fn create_dir(&self, parent: NodeId, name: &str, _times: &NewTimes) -> Result<NodeId> {
            self.log.lock().unwrap().push(format!("dir {name}"));
            Ok(NodeId(self.add(parent.0, name, true)))
        }
        fn create_file(
            &self,
            parent: NodeId,
            name: &str,
            data: &mut dyn std::io::Read,
            len: u64,
            _times: &NewTimes,
            progress: &mut dyn FnMut(u64) -> ControlFlow<()>,
        ) -> Result<NodeId> {
            let mut sink = Vec::new();
            data.read_to_end(&mut sink).map_err(|e| {
                Error::io(disk_atlas_lib::error::IoContext::Read { offset: 0, len }, e)
            })?;
            if progress(sink.len() as u64).is_break() {
                return Err(Error::Cancelled);
            }
            self.log
                .lock()
                .unwrap()
                .push(format!("file {name} {}", sink.len()));
            if self.corrupt.load(Ordering::Relaxed)
                && let Some(first) = sink.first_mut()
            {
                *first ^= 0xFF;
            }
            let id = self.add(parent.0, name, false);
            self.contents.lock().unwrap().insert(id, sink);
            Ok(NodeId(id))
        }
        fn overwrite(
            &self,
            _node: NodeId,
            _data: &mut dyn std::io::Read,
            _len: u64,
            _times: &NewTimes,
            _progress: &mut dyn FnMut(u64) -> ControlFlow<()>,
        ) -> Result<()> {
            Err(Error::unsupported("overwrite"))
        }
        fn rename(&self, node: NodeId, new_parent: NodeId, new_name: &str) -> Result<()> {
            let mut nodes = self.nodes.lock().unwrap();
            let entry = nodes
                .get_mut(&node.0)
                .ok_or(Error::NotFound { node: node.0 })?;
            entry.0 = new_parent.0;
            entry.1 = new_name.to_owned();
            self.log.lock().unwrap().push(format!("rename {new_name}"));
            Ok(())
        }
        fn remove(&self, node: NodeId) -> Result<()> {
            let mut nodes = self.nodes.lock().unwrap();
            if nodes.values().any(|(parent, _, _)| *parent == node.0) {
                return Err(Error::NotEmpty);
            }
            let (_, name, _) = nodes
                .remove(&node.0)
                .ok_or(Error::NotFound { node: node.0 })?;
            self.log.lock().unwrap().push(format!("remove {name}"));
            Ok(())
        }
        fn check_name(&self, _parent: NodeId, name: &str) -> Result<()> {
            if name.contains(self.bad) {
                Err(Error::InvalidName {
                    reason: "refused by the test volume".into(),
                })
            } else {
                Ok(())
            }
        }
        fn close(&self) -> Result<()> {
            self.log.lock().unwrap().push("close".into());
            Ok(())
        }
    }

    fn writer(mem: &Arc<Mem>) -> HfsWriter {
        HfsWriter::new(Arc::clone(mem) as Arc<dyn FileSystem>).unwrap()
    }

    #[test]
    fn a_folder_tree_is_deleted_children_first_each_node_once() {
        let mem = Mem::new("\u{0}");
        let top = mem.add(2, "top", true);
        let inner = mem.add(top, "inner", true);
        mem.add(inner, "leaf.txt", false);
        mem.add(top, "a.txt", false);
        let tops = [NodeId(top), NodeId(top)].map(|node| Top { node, name: None });
        let order = delete_order(mem.as_ref(), &tops, false).unwrap();
        assert_eq!(order.len(), 4);
        assert_eq!(order[0].node, NodeId(top));
        let position = |id: u64| order.iter().position(|n| n.node.0 == id).unwrap();
        assert!(position(top) < position(inner));
        let w = writer(&mem);
        w.delete(&[NodeId(top)]).unwrap();
        assert!(mem.nodes.lock().unwrap().is_empty());
        let log = mem.log();
        let at = |name: &str| {
            log.iter()
                .position(|l| l == &format!("remove {name}"))
                .unwrap()
        };
        assert!(at("leaf.txt") < at("inner") && at("inner") < at("top"));
    }

    #[test]
    fn delete_refuses_the_root_and_removes_nothing() {
        let mem = Mem::new("\u{0}");
        mem.add(2, "keep.txt", false);
        let w = writer(&mem);
        assert!(w.delete(&[NodeId(2)]).is_err());
        assert!(mem.log().is_empty());
    }

    #[test]
    fn an_idle_close_waits_for_quiet_and_leaves_writing_on() {
        let mem = Mem::new("\u{0}");
        let w = writer(&mem);
        let closes = || mem.log().iter().filter(|line| *line == "close").count();
        // Nothing written yet: nothing to mark clean.
        assert!(!w.close_if_idle(Duration::ZERO).unwrap());
        w.create_folder(NodeId(2), "a").unwrap();
        assert!(!w.close_if_idle(Duration::from_secs(3600)).unwrap());
        // An operation that is still running holds the volume.
        let running = w.write().unwrap();
        assert!(!w.close_if_idle(Duration::ZERO).unwrap());
        drop(running);
        assert_eq!(closes(), 0);
        assert!(w.close_if_idle(Duration::ZERO).unwrap());
        assert!(!w.close_if_idle(Duration::ZERO).unwrap());
        assert_eq!(closes(), 1);
        assert!(w.writable());
        w.create_folder(NodeId(2), "b").unwrap();
        assert!(w.close_if_idle(Duration::ZERO).unwrap());
        // Turning writing off after an idle close still closes and is final.
        w.close().unwrap();
        assert!(!w.writable());
        assert!(!w.close_if_idle(Duration::ZERO).unwrap());
        assert_eq!(closes(), 3);
    }

    #[test]
    fn after_close_every_operation_is_refused_and_nothing_is_written() {
        let mem = Mem::new("\u{0}");
        let keep = mem.add(2, "keep.txt", false);
        let w = writer(&mem);
        w.close().unwrap();
        w.close().unwrap();
        assert!(!w.writable());
        let before = mem.log().len();
        assert!(matches!(
            w.create_folder(NodeId(2), "late"),
            Err(Error::ReadOnly { .. })
        ));
        assert!(w.delete(&[NodeId(keep)]).is_err());
        assert!(w.rename(NodeId(keep), NodeId(2), "x").is_err());
        assert_eq!(mem.log().len(), before);
    }

    fn host_tree(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("atlas-hfs-writer-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("top").join("sub")).unwrap();
        std::fs::write(root.join("top").join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("top").join("sub").join("b.bin"), b"1234567").unwrap();
        std::fs::write(root.join("top").join("bad#name.txt"), b"x").unwrap();
        root
    }

    #[test]
    fn a_copy_makes_free_names_skips_refused_names_and_reports() {
        let mem = Mem::new("#");
        mem.add(2, "top", true);
        let root = host_tree("copy");
        let w = writer(&mem);
        let seen = Mutex::new(Vec::new());
        let report = w
            .copy_in(NodeId(2), &[root.join("top")], &|p: CopyInProgress<'_>| {
                seen.lock().unwrap().push(p.bytes_done);
                true
            })
            .unwrap();
        assert_eq!(report.names, vec!["top (2)".to_owned()]);
        assert_eq!(report.files, 2);
        assert_eq!(report.folders, 2);
        assert_eq!(report.bytes, 12);
        assert_eq!(report.skipped_names, 1);
        let log = mem.log();
        assert_eq!(log.first().map(String::as_str), Some("dir top (2)"));
        assert!(log.contains(&"file a.txt 5".to_owned()));
        assert!(!log.iter().any(|line| line.contains('#')));
        assert!(seen.lock().unwrap().contains(&12));
        // Dropping a written volume closes it once.
        drop(w);
        assert_eq!(mem.log().last().map(String::as_str), Some("close"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_that_reads_back_wrong_stops_and_names_the_file() {
        let mem = Mem::new("\u{0}");
        mem.corrupt.store(true, Ordering::Relaxed);
        let root = host_tree("verify");
        let w = writer(&mem);
        let result = w.copy_in(NodeId(2), &[root.join("top")], &|_| true);
        let Err(Error::VerifyFailed { name, .. }) = result else {
            panic!("expected VerifyFailed, got {result:?}");
        };
        assert!(name.ends_with(".txt"), "{name}");
        // The file stays where it is on the volume: nothing is removed behind the person's back.
        assert!(!mem.log().iter().any(|line| line.starts_with("remove")));
        // The same volume without the fault copies and reads back fine.
        mem.corrupt.store(false, Ordering::Relaxed);
        assert!(w.copy_in(NodeId(2), &[root.join("top")], &|_| true).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_batch_that_fails_after_some_files_reports_its_own_error_and_the_finished_files_are_checked()
     {
        let root = host_tree("verify-cancel");
        // Cancelled once the first file is in: the caller sees the cancel, not a verify error.
        let mem = Mem::new("\u{0}");
        let w = writer(&mem);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let result = w.copy_in(NodeId(2), &[root.join("top")], &|_| {
            calls.fetch_add(1, Ordering::Relaxed) < 6
        });
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert!(mem.log().iter().any(|line| line.starts_with("file ")));
        // The same cut with a volume that reads back wrong: the difference outranks the cancel.
        let bad = Mem::new("\u{0}");
        bad.corrupt.store(true, Ordering::Relaxed);
        let w = writer(&bad);
        calls.store(0, Ordering::Relaxed);
        let result = w.copy_in(NodeId(2), &[root.join("top")], &|_| {
            calls.fetch_add(1, Ordering::Relaxed) < 6
        });
        assert!(
            matches!(result, Err(Error::VerifyFailed { .. })),
            "{result:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refused_names_are_found_first_and_a_rename_is_copied_under_the_new_name() {
        let mem = Mem::new("#");
        let root = host_tree("renamed");
        let w = writer(&mem);
        let found = w.refused_names(NodeId(2), &[root.join("top")]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "bad#name.txt");
        assert!(!found[0].reason.is_empty());
        // Give the name the user was offered (a test volume has no format rule, so none here).
        let renames = HashMap::from([(found[0].path.clone(), "bad_name.txt".to_owned())]);
        let report = w
            .copy_in_renamed(NodeId(2), &[root.join("top")], &renames, &|_| true)
            .unwrap();
        assert_eq!(report.skipped_names, 0);
        assert!(mem.log().contains(&"file bad_name.txt 1".to_owned()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelling_stops_the_copy_with_cancelled() {
        let mem = Mem::new("\u{0}");
        let root = host_tree("cancel");
        let w = writer(&mem);
        let result = w.copy_in(NodeId(2), &[root.join("top")], &|_| false);
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(mem.log().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_and_new_folder_go_to_the_volume_and_close_only_when_written() {
        let mem = Mem::new("#");
        let w = writer(&mem);
        let dir = w.create_folder(NodeId(2), "New folder").unwrap();
        w.rename(dir, NodeId(2), "Docs").unwrap();
        assert!(w.check_name(NodeId(2), "a#b").is_err());
        assert!(w.check_name(NodeId(2), "fine").is_ok());
        assert_eq!(
            mem.log(),
            vec!["dir New folder".to_owned(), "rename Docs".to_owned()]
        );
        w.close().unwrap();
        drop(w);
        // Closed explicitly: the drop does not close again.
        assert_eq!(mem.log().iter().filter(|line| *line == "close").count(), 1);
        // A volume nothing was done to is not closed on drop.
        let idle = Mem::new("#");
        drop(writer(&idle));
        assert!(idle.log().is_empty());
    }

    /// A volume with hard links: `links` allowed, a folder `dir` with the file `one.txt`.
    fn linked() -> (Arc<Mem>, u64, u64) {
        let mem = Mem::new("\u{0}");
        let mem = Arc::new(Mem {
            links: true,
            nodes: Mutex::new(mem.nodes.lock().unwrap().clone()),
            log: Mutex::new(Vec::new()),
            next: Mutex::new(100),
            bad: mem.bad,
            aliases: Mutex::new(Vec::new()),
            contents: Mutex::new(HashMap::new()),
            corrupt: AtomicBool::new(false),
        });
        let dir = mem.add(2, "dir", true);
        let file = mem.add(dir, "one.txt", false);
        (mem, dir, file)
    }

    #[test]
    fn where_files_have_several_names_a_delete_removes_the_name_picked() {
        let (mem, dir, file) = linked();
        let sub = mem.add(dir, "sub", true);
        mem.add(sub, "inner.txt", false);
        // A second name of the file, in the folder `sub`.
        mem.aliases
            .lock()
            .unwrap()
            .push((sub, "two.txt".to_owned(), file));
        let w = writer(&mem);
        // The top-level file goes by name.
        w.delete_in(NodeId(dir), &[(NodeId(file), "one.txt".to_owned())])
            .unwrap();
        assert_eq!(mem.log(), ["remove_name one.txt"]);
        let before = mem.log().len();
        // The folder's files go by name (the linked file once per name), folders by `remove`.
        w.delete_in(NodeId(2), &[(NodeId(dir), "dir".to_owned())])
            .unwrap();
        let log = &mem.log()[before..];
        assert_eq!(
            log.iter().filter(|l| l.starts_with("remove_name")).count(),
            2
        );
        assert!(log.contains(&"remove_name two.txt".to_owned()));
        assert!(log.contains(&"remove_name inner.txt".to_owned()));
        assert!(log.contains(&"remove sub".to_owned()));
        assert_eq!(log.last().map(String::as_str), Some("remove dir"));
    }

    #[test]
    fn two_picked_names_of_one_file_both_go() {
        let (mem, dir, file) = linked();
        mem.aliases
            .lock()
            .unwrap()
            .push((dir, "also.txt".to_owned(), file));
        let picked = ["one.txt", "also.txt"].map(|n| (NodeId(file), n.to_owned()));
        writer(&mem).delete_in(NodeId(dir), &picked).unwrap();
        let mut log = mem.log();
        log.retain(|l| l != "close");
        log.sort();
        assert_eq!(log, ["remove_name also.txt", "remove_name one.txt"]);
    }

    #[test]
    fn without_links_a_delete_uses_remove_for_every_node() {
        let mem = Mem::new("\u{0}");
        let dir = mem.add(2, "dir", true);
        mem.add(dir, "a.txt", false);
        mem.add(dir, "b.txt", false);
        let w = writer(&mem);
        w.delete_in(NodeId(2), &[(NodeId(dir), "dir".to_owned())])
            .unwrap();
        assert!(mem.log().iter().all(|l| !l.starts_with("remove_name")));
        assert_eq!(mem.log().len(), 3);
        let again = Mem::new("\u{0}");
        let only = again.add(2, "x.txt", false);
        let w2 = writer(&again);
        w2.delete_in(NodeId(2), &[(NodeId(only), "x.txt".to_owned())])
            .unwrap();
        assert_eq!(again.log(), ["remove x.txt"]);
    }

    #[test]
    fn delete_without_names_uses_remove_even_where_links_are_allowed() {
        let (mem, dir, file) = linked();
        let w = writer(&mem);
        w.delete(&[NodeId(file)]).unwrap();
        assert_eq!(mem.log(), ["remove one.txt"]);
        w.delete_in(NodeId(2), &[(NodeId(dir), "dir".to_owned())])
            .unwrap();
        assert_eq!(mem.log().last().map(String::as_str), Some("remove dir"));
        assert!(mem.nodes.lock().unwrap().is_empty());
    }

    /// A copy within an ext volume (Y4 E5): nothing is shared, so a file is read and written
    /// through, and a file and a folder keep mode, owner, an attribute and the ACL; the volume
    /// is clean afterwards.
    /// An APFS volume for a copy test: the `mkapfs` image `DISK_ATLAS_APFS_BASE` names, so
    /// that `apfsck` can judge what the copy wrote, else the crate's fixture.
    fn apfs_for_copy() -> (
        Arc<dyn FileSystem>,
        Option<Arc<disk_atlas_lib::io::block::MemTarget>>,
    ) {
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};
        let base = std::env::var_os("DISK_ATLAS_APFS_BASE")
            .map(|path| Arc::new(MemTarget::new(std::fs::read(path).unwrap())));
        let target: Arc<dyn BlockTarget> = match &base {
            Some(mem) => mem.clone(),
            None => atlas_apfs::testing::fixture_target(),
        };
        let fs = disk_atlas_lib::fs::writable::mount_apfs_writable(target)
            .unwrap()
            .volume(0)
            .unwrap();
        (fs, base)
    }

    /// Writes that image back under `DISK_ATLAS_APFS_OUT`, for `apfsck`.
    fn save_for_apfsck(name: &str, image: Option<&Arc<disk_atlas_lib::io::block::MemTarget>>) {
        if let (Some(out), Some(image)) = (std::env::var_os("DISK_ATLAS_APFS_OUT"), image) {
            std::fs::write(std::path::Path::new(&out).join(name), image.snapshot()).unwrap();
        }
    }

    /// Writes the volume a test changed back into a copy of its Windows-made image, under
    /// `DISK_ATLAS_NTFS_OUT`, for Windows' own `chkdsk` and `icacls`.
    fn save_for_windows(name: &str, image: &[u8], at: usize, volume: &[u8]) {
        let Some(out) = std::env::var_os("DISK_ATLAS_NTFS_OUT") else {
            return;
        };
        let mut whole = image.to_vec();
        whole[at..at + volume.len()].copy_from_slice(volume);
        std::fs::write(std::path::Path::new(&out).join(name), whole).unwrap();
    }

    /// Between two NTFS volumes (two copies of Windows' `recycle-item`): owner and explicit
    /// entries arrive, the destination parent's inheritable ones come in, a named stream goes
    /// with the file. From an ext volume: a name NTFS cannot hold is left out before the first
    /// write and names that differ only by case are numbered. Our check is clean at the end.
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    fn copy_between_ntfs_volumes_carries_the_permissions() {
        use disk_atlas_lib::fs::NewTimes;
        use disk_atlas_lib::fs::ntfs::security::{Descriptor, Sid, ace_flags, rights};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let mount = || {
            let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
            let as_target: Arc<dyn BlockTarget> = target.clone();
            let fs = disk_atlas_lib::fs::writable::mount_writable(
                as_target,
                disk_atlas_lib::fs::probe::Content::Ntfs,
                0,
            )
            .unwrap();
            let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");
            (target, fs, writer)
        };
        let (_, source, source_writer) = mount();
        let (target, fs, writer) = mount();
        let read = |fs: &Arc<dyn FileSystem>, node| {
            Descriptor::parse(&fs.security(node).unwrap().unwrap()).unwrap()
        };
        let everyone = Sid::parse_str("S-1-1-0").unwrap();
        let users = Sid::parse_str("S-1-5-32-545").unwrap();
        let admins = Sid::parse_str("S-1-5-32-544").unwrap();
        let inherit = ace_flags::OBJECT_INHERIT | ace_flags::CONTAINER_INHERIT;

        // On the source volume: a tree under a parent that passes Everyone on, with one
        // explicit entry for Users, an owner of its own and a named stream on the file.
        let top = source_writer.create_folder(source.root(), "from").unwrap();
        let mut top_d = read(&source, top);
        top_d.set_rights(&everyone, true, rights::READ, inherit);
        source_writer
            .set_security(top, &top_d.to_bytes().unwrap())
            .unwrap();
        let src = source_writer.create_folder(top, "src").unwrap();
        let w = source.writer().unwrap();
        let body = b"carried";
        let none = |_: u64| ControlFlow::Continue(());
        let mut go = none;
        let file = w
            .create_file(
                src,
                "a.txt",
                &mut &body[..],
                body.len() as u64,
                &NewTimes::default(),
                &mut go,
            )
            .unwrap();
        w.write_xattr(file, "Zone.Identifier", &mut &b"zone"[..], 4, &mut go)
            .unwrap();
        let owner = Sid::parse_str("S-1-5-21-7-7-7-1005").unwrap();
        for node in [src, file] {
            let mut d = read(&source, node);
            d.set_rights(&users, true, rights::MODIFY, 0);
            d.set_owner(owner.clone());
            source_writer
                .set_security(node, &d.to_bytes().unwrap())
                .unwrap();
        }

        let to = writer.create_folder(fs.root(), "to").unwrap();
        let mut to_d = read(&fs, to);
        to_d.set_rights(&admins, true, rights::READ, inherit);
        writer.set_security(to, &to_d.to_bytes().unwrap()).unwrap();

        let report = writer
            .copy_between(&source, to, &[(src, "src".into())], &|_| true)
            .unwrap();
        assert_eq!((report.folders, report.files), (1, 1));
        assert_eq!((report.skipped_names, report.without_extras), (0, 0));
        let copy = fs.lookup(to, "src").unwrap().unwrap();
        let copied = fs.lookup(copy, "a.txt").unwrap().unwrap();
        for node in [copy, copied] {
            let d = read(&fs, node);
            assert_eq!(d.owner.as_ref(), Some(&owner), "the owner is the source's");
            let aces = &d.dacl.acl().unwrap().aces;
            let has = |sid: &Sid, inherited: bool| {
                aces.iter()
                    .any(|a| a.sid.as_ref() == Some(sid) && a.inherited() == inherited)
            };
            assert!(has(&users, false), "the explicit entry stays");
            assert!(has(&admins, true), "the new parent's entry comes in");
            assert!(!has(&everyone, true), "the old parent's entry goes");
        }
        assert_eq!(
            fs.read_xattr(copied, "Zone.Identifier", 64)
                .unwrap()
                .as_deref(),
            Some(&b"zone"[..])
        );

        // From ext: what NTFS cannot name stays behind, what meets by case gets a number.
        let ext_target = Arc::new(MemTarget::new(atlas_ext::test_image::fixture("plain")));
        let ext: Arc<dyn FileSystem> = Arc::new(
            atlas_ext::mount_writable(
                ext_target as Arc<dyn BlockTarget>,
                atlas_ext::WriteOptions::default(),
            )
            .unwrap(),
        );
        let e = ext.writer().unwrap();
        let dir = e
            .create_dir(ext.root(), "linux", &NewTimes::default())
            .unwrap();
        for name in ["a:b", "note", "Note"] {
            e.create_file(dir, name, &mut &body[..], 7, &NewTimes::default(), &mut go)
                .unwrap();
        }
        let report = writer
            .copy_between(&ext, to, &[(dir, "linux".into())], &|_| true)
            .unwrap();
        assert_eq!((report.folders, report.files), (1, 2));
        assert_eq!(report.skipped_names, 1);
        let linux = fs.lookup(to, "linux").unwrap().unwrap();
        assert_eq!(HfsWriter::children(fs.as_ref(), linux).unwrap().len(), 2);

        writer.close().unwrap();
        let volume = target.snapshot();
        save_for_windows("between.vhd", &image, at, &volume);
        let report = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(volume),
        ));
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    /// Y5 N5b: a copy of rows keeps a sparse file sparse, an owner and mode, and a folder's
    /// dates, and the sparse file reads back as it was (verify after write).
    #[test]
    fn a_copy_between_volumes_keeps_holes_modes_and_folder_dates() {
        use disk_atlas_lib::fs::{NewFile, NewTimes, Stream, UnixMeta};
        let ((from, _), (to, to_image)) = (apfs_for_copy(), apfs_for_copy());
        let wr = from.writer().unwrap();
        let old = Timestamp::from_unix(981_173_106, 0);
        let dated = NewTimes {
            created: Some(old),
            modified: Some(old),
        };
        let dir = wr.create_dir(from.root(), "old", &dated).unwrap();
        let data = vec![7u8; 8192];
        let spec = NewFile {
            len: 1 << 20,
            unix: Some(UnixMeta {
                mode: 0o755,
                uid: 7,
                gid: 8,
            }),
            holes: std::iter::once(4096..(1 << 20) - 4096).collect(),
            ..NewFile::default()
        };
        wr.create_file_with(dir, "sparse", &mut &data[..], &spec, &mut |_| {
            ControlFlow::Continue(())
        })
        .unwrap();
        wr.set_times(
            dir,
            &SetTimes {
                modified: Some(old),
                ..SetTimes::default()
            },
        )
        .unwrap();

        let w = HfsWriter::new(Arc::clone(&to)).unwrap();
        let report = w
            .copy_between(&from, to.root(), &[(dir, "old".to_owned())], &|_| true)
            .unwrap();
        assert_eq!((report.files, report.without_extras), (1, 0));
        let copy = to.lookup(to.root(), "old").unwrap().unwrap();
        assert_eq!(to.metadata(copy).unwrap().modified, Some(old));
        let file = to.lookup(copy, "sparse").unwrap().unwrap();
        assert_eq!(to.holes(file).unwrap(), spec.holes);
        let owner = to.metadata(file).unwrap().owner.unwrap();
        assert_eq!(
            (owner.user, owner.group, owner.mode & 0o7777),
            (7, 8, 0o755)
        );
        let source = to.open(file, Stream::Data).unwrap();
        assert_eq!(source.len(), 1 << 20);
        let mut back = vec![1u8; 1 << 20];
        source.read_at(0, &mut back).unwrap();
        assert!(back[..4096].iter().all(|&b| b == 7));
        assert!(back[4096..(1 << 20) - 4096].iter().all(|&b| b == 0));
        assert!(back[(1 << 20) - 4096..].iter().all(|&b| b == 7));
        w.close().unwrap();
        save_for_apfsck("apfs-to-apfs.img", to_image.as_ref());
    }

    /// Y5 N5b: a copy inside an NTFS volume keeps read-only, system and compressed, the holes
    /// and a folder's dates; a copy to APFS counts what cannot go.
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    fn a_copy_of_rows_keeps_ntfs_attributes_holes_and_dates() {
        use disk_atlas_lib::fs::{NewFile, NewTimes};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
        let as_target: Arc<dyn BlockTarget> = target.clone();
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            as_target,
            disk_atlas_lib::fs::probe::Content::Ntfs,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");
        let w = fs.writer().unwrap();
        let old = Timestamp::from_unix(981_173_106, 0);
        let dated = NewTimes {
            created: Some(old),
            modified: Some(old),
        };
        let src = w.create_dir(fs.root(), "n5b-src", &dated).unwrap();
        let to = w.create_dir(fs.root(), "n5b-to", &dated).unwrap();
        let flags = FileAttributes::READ_ONLY | FileAttributes::SYSTEM | FileAttributes::ARCHIVE;
        let go = &mut |_| ControlFlow::Continue(());
        let body = vec![3u8; 40_000];
        let locked = NewFile {
            len: body.len() as u64,
            attributes: Some(FileAttributes(flags)),
            ..NewFile::default()
        };
        w.create_file_with(src, "locked", &mut &body[..], &locked, go)
            .unwrap();
        let packed = NewFile {
            len: body.len() as u64,
            attributes: Some(FileAttributes(FileAttributes::COMPRESSED)),
            compress: Some(true),
            ..NewFile::default()
        };
        w.create_file_with(src, "packed", &mut &body[..], &packed, go)
            .unwrap();
        let data = vec![5u8; 131_072];
        let sparse = NewFile {
            len: 8 << 20,
            holes: std::iter::once(65_536..(8 << 20) - 65_536).collect(),
            ..NewFile::default()
        };
        w.create_file_with(src, "sparse", &mut &data[..], &sparse, go)
            .unwrap();
        w.set_times(
            src,
            &SetTimes {
                modified: Some(old),
                ..SetTimes::default()
            },
        )
        .unwrap();

        let report = writer
            .copy_within(to, &[(src, "copy".into())], &|_| true)
            .unwrap();
        assert_eq!((report.files, report.without_extras), (3, 0));
        let copy = fs.lookup(to, "copy").unwrap().unwrap();
        assert_eq!(fs.metadata(copy).unwrap().modified, Some(old));
        let node = |name| fs.lookup(copy, name).unwrap().unwrap();
        let bits = |name| fs.file_attributes(node(name)).unwrap().unwrap().0;
        assert_eq!(bits("locked") & flags, flags);
        assert_ne!(bits("packed") & FileAttributes::COMPRESSED, 0);
        assert_eq!(fs.holes(node("sparse")).unwrap(), sparse.holes);

        let (apfs, apfs_image) = apfs_for_copy();
        let other = HfsWriter::new(Arc::clone(&apfs)).unwrap();
        let report = other
            .copy_between(&fs, apfs.root(), &[(src, "copy".into())], &|_| true)
            .unwrap();
        assert_eq!((report.files, report.without_extras), (3, 2));
        let copy = apfs.lookup(apfs.root(), "copy").unwrap().unwrap();
        let file = apfs.lookup(copy, "sparse").unwrap().unwrap();
        assert_eq!(apfs.holes(file).unwrap(), sparse.holes);
        other.close().unwrap();
        save_for_apfsck("ntfs-to-apfs.img", apfs_image.as_ref());

        writer.close().unwrap();
        let volume = target.snapshot();
        save_for_windows("rows.vhd", &image, at, &volume);
        let report = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(volume),
        ));
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    /// A copy from one open volume to another reads straight across: data, attributes, the
    /// resource fork, a symbolic link and a hard-linked pair arrive, a taken name gets a number,
    /// and the source is not touched.
    #[test]
    fn copy_between_apfs_volumes_reads_straight_across() {
        use disk_atlas_lib::fs::{LinkKind, NewTimes, Stream};
        let mount = |target| -> Arc<dyn FileSystem> {
            disk_atlas_lib::fs::writable::mount_apfs_writable(target)
                .unwrap()
                .volume(0)
                .unwrap()
        };
        let target = atlas_apfs::testing::fixture_target();
        let from = mount(atlas_apfs::testing::fixture_target());
        let to = mount(Arc::clone(&target));
        let wr = from.writer().unwrap();
        let t = NewTimes::default();
        let docs = wr.create_dir(from.root(), "Docs", &t).unwrap();
        let body = b"some bytes";
        let file = wr
            .create_file(docs, "a.txt", &mut &body[..], 10, &t, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        for (name, value) in [("user.note", &b"hello"[..]), ("AFP_Resource", b"the fork")] {
            wr.write_xattr(file, name, &mut &value[..], value.len() as u64, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        }
        wr.link(file, docs, "b.txt").unwrap();
        wr.create_link(
            docs,
            "ln",
            "a.txt",
            LinkKind::Symlink { directory: false },
            &t,
        )
        .unwrap();
        let before = HfsWriter::children(from.as_ref(), docs).unwrap();
        let w = HfsWriter::new(Arc::clone(&to)).unwrap();
        to.writer()
            .unwrap()
            .create_dir(to.root(), "Docs", &t)
            .unwrap();

        let report = w
            .copy_between(&from, to.root(), &[(docs, "Docs".to_owned())], &|_| true)
            .unwrap();
        assert_eq!(report.names, ["Docs (2)"]);
        assert_eq!((report.folders, report.files), (1, 3));
        assert_eq!((report.skipped_names, report.without_extras), (0, 0));
        let find = |dir: NodeId, name: &str| {
            HfsWriter::children(to.as_ref(), dir)
                .unwrap()
                .into_iter()
                .find(|(_, n)| n == name)
                .unwrap_or_else(|| panic!("{name} is missing"))
                .0
        };
        let copy = find(to.root(), "Docs (2)");
        let made = find(copy, "a.txt");
        assert_eq!(made, find(copy, "b.txt"), "the pair is one file");
        let read = |stream, len: usize| {
            let source = to.open(made, stream).unwrap();
            assert_eq!(source.len(), len as u64);
            let mut data = vec![0u8; len];
            source.read_at(0, &mut data).unwrap();
            data
        };
        assert_eq!(read(Stream::Data, 10), body);
        assert_eq!(read(Stream::Resource, 8), b"the fork");
        assert_eq!(
            to.read_xattr(made, "user.note", 64).unwrap().as_deref(),
            Some(&b"hello"[..])
        );
        assert_eq!(
            to.metadata(find(copy, "ln"))
                .unwrap()
                .link_target
                .as_deref(),
            Some("a.txt")
        );
        assert_eq!(HfsWriter::children(from.as_ref(), docs).unwrap(), before);
        let judged = atlas_apfs::check::check(target).unwrap();
        assert!(judged.errors.is_empty(), "{:?}", judged.errors);

        // Cancelled before the first file: the copy says so and the source is as it was.
        let cancelled = w.copy_between(&from, to.root(), &[(docs, "Docs".to_owned())], &|_| false);
        assert!(matches!(cancelled, Err(Error::Cancelled)), "{cancelled:?}");
    }

    /// Between formats: two names that differ only by case meet in a volume that ignores it, and
    /// what cannot go with a file is counted.
    #[test]
    fn copy_between_formats_numbers_clashing_names_and_counts_what_stays_behind() {
        use disk_atlas_lib::fs::NewTimes;
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};
        let target = Arc::new(MemTarget::new(atlas_ext::test_image::fixture("plain")));
        let from: Arc<dyn FileSystem> = Arc::new(
            atlas_ext::mount_writable(
                target as Arc<dyn BlockTarget>,
                atlas_ext::WriteOptions::default(),
            )
            .unwrap(),
        );
        let to: Arc<dyn FileSystem> = disk_atlas_lib::fs::writable::mount_apfs_writable(
            atlas_apfs::testing::fixture_target(),
        )
        .unwrap()
        .volume(0)
        .unwrap();
        let wr = from.writer().unwrap();
        let t = NewTimes::default();
        let dir = wr.create_dir(from.root(), "src", &t).unwrap();
        for (name, body) in [("note", &b"one"[..]), ("Note", b"two")] {
            wr.create_file(dir, name, &mut &body[..], 3, &t, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        }
        let tagged = from.lookup(dir, "note").unwrap().unwrap();
        wr.write_xattr(tagged, "user.note", &mut &b"x"[..], 1, &mut |_| {
            ControlFlow::Continue(())
        })
        .unwrap();
        let w = HfsWriter::new(Arc::clone(&to)).unwrap();

        let report = w
            .copy_between(&from, to.root(), &[(dir, "src".to_owned())], &|_| true)
            .unwrap();
        assert_eq!((report.folders, report.files), (1, 2));
        assert_eq!((report.skipped_names, report.without_extras), (0, 1));
        let copy = to.lookup(to.root(), "src").unwrap().unwrap();
        let mut names: Vec<String> = HfsWriter::children(to.as_ref(), copy)
            .unwrap()
            .into_iter()
            .map(|(_, name)| name.to_lowercase())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2);
        assert!(names[1].ends_with(" (2)"), "{names:?}");
    }

    #[test]
    fn a_mac_volume_holds_both_spellings_of_an_accent_to_be_one_name() {
        let taken = HashSet::from([name_key(Some("HFS+"))("\u{e9}.txt")]);
        let free = free_name_by(&taken, "e\u{301}.txt", name_key(Some("HFS+")));
        assert_eq!(free.as_deref(), Some("e\u{301} (2).txt"));
        let ntfs = name_key(Some("NTFS"));
        let taken = HashSet::from([ntfs("\u{e9}.txt")]);
        let kept = free_name_by(&taken, "e\u{301}.txt", ntfs);
        assert_eq!(kept.as_deref(), Some("e\u{301}.txt"));
    }

    #[test]
    fn copy_within_an_ext_volume_keeps_mode_owner_and_attributes() {
        use disk_atlas_lib::fs::NewTimes;
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};
        use std::io::Cursor;
        let target = Arc::new(MemTarget::new(atlas_ext::test_image::fixture("plain")));
        let ext = atlas_ext::mount_writable(
            target as Arc<dyn BlockTarget>,
            atlas_ext::WriteOptions::default(),
        )
        .unwrap();
        let fs: Arc<dyn FileSystem> = Arc::new(ext);
        let w = HfsWriter::new(Arc::clone(&fs)).unwrap();
        assert!(w.can_copy_within());
        let wr = fs.writer().unwrap();
        let t = NewTimes::default();
        let root = fs.root();
        // The form programs see (version 2), which the ext engine hands out whatever it stores.
        let mut acl = vec![2, 0, 0, 0];
        for (tag, perm) in [(1u16, 6u16), (4, 4), (0x10, 4), (0x20, 0)] {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(u32::MAX.to_le_bytes());
        }
        let folder = wr
            .create_dir_as(
                root,
                "e5src",
                &t,
                Owner {
                    user: 7,
                    group: 8,
                    mode: 0o750,
                },
            )
            .unwrap();
        let body = b"copied through";
        let file = wr
            .create_file(folder, "a.txt", &mut &body[..], 14, &t, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        wr.set_owner(file, 1234, 5678).unwrap();
        wr.set_mode(file, 0o640).unwrap();
        for (name, value) in [
            ("user.note", &b"hello"[..]),
            ("system.posix_acl_access", &acl[..]),
        ] {
            wr.write_xattr(
                file,
                name,
                &mut Cursor::new(value.to_vec()),
                value.len() as u64,
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
        }
        let report = w
            .copy_within(root, &[(folder, "e5src".to_owned())], &|_| true)
            .unwrap();
        assert_eq!((report.folders, report.files), (1, 1));
        assert_eq!(report.names, vec!["e5src (2)".to_owned()]);
        let copy = HfsWriter::children(fs.as_ref(), root)
            .unwrap()
            .into_iter()
            .find(|(_, name)| name == "e5src (2)")
            .expect("the copy of the folder")
            .0;
        let facts = |node: NodeId| {
            let owner = fs.metadata(node).unwrap().owner.expect("owner");
            (owner.user, owner.group, owner.mode & 0o7777)
        };
        assert_eq!(facts(copy), (7, 8, 0o750));
        let inside = HfsWriter::children(fs.as_ref(), copy).unwrap();
        assert_eq!(inside.len(), 1);
        let (made, name) = &inside[0];
        assert_eq!(name, "a.txt");
        assert_eq!(facts(*made), (1234, 5678, 0o640));
        assert_ne!(*made, file);
        assert_eq!(
            fs.read_xattr(*made, "user.note", 1 << 10)
                .unwrap()
                .as_deref(),
            Some(&b"hello"[..])
        );
        assert_eq!(
            fs.read_xattr(*made, "system.posix_acl_access", 1 << 10)
                .unwrap()
                .as_deref(),
            Some(&acl[..])
        );
        let source = fs.open(*made, disk_atlas_lib::fs::Stream::Data).unwrap();
        assert_eq!(source.len(), 14);
        let mut data = [0u8; 14];
        source.read_at(0, &mut data).unwrap();
        assert_eq!(&data, body);
        let judged = wr.check().unwrap();
        assert!(judged.problems.is_empty(), "{:?}", judged.problems);
    }

    /// A copy within an ext volume keeps a hard-linked pair as one file with two names and the
    /// owner of a symbolic link.
    #[test]
    fn copy_within_an_ext_volume_keeps_hard_links_and_link_owners() {
        use disk_atlas_lib::fs::{LinkKind, NewTimes};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};
        let target = Arc::new(MemTarget::new(atlas_ext::test_image::fixture("plain")));
        let ext = atlas_ext::mount_writable(
            target as Arc<dyn BlockTarget>,
            atlas_ext::WriteOptions::default(),
        )
        .unwrap();
        let fs: Arc<dyn FileSystem> = Arc::new(ext);
        let w = HfsWriter::new(Arc::clone(&fs)).unwrap();
        let wr = fs.writer().unwrap();
        let t = NewTimes::default();
        let root = fs.root();
        let folder = wr.create_dir(root, "lk", &t).unwrap();
        let body = b"one file";
        let file = wr
            .create_file(folder, "a", &mut &body[..], 8, &t, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        wr.link(file, folder, "b").unwrap();
        let link = wr
            .create_link(folder, "s", "a", LinkKind::Symlink { directory: false }, &t)
            .unwrap();
        wr.set_owner(link, 33, 44).unwrap();
        let report = w
            .copy_within(root, &[(folder, "lk".to_owned())], &|_| true)
            .unwrap();
        assert_eq!(report.skipped_links, 0);
        let copy = HfsWriter::children(fs.as_ref(), root)
            .unwrap()
            .into_iter()
            .find(|(_, name)| name == "lk (2)")
            .expect("the copy")
            .0;
        let inside: std::collections::HashMap<String, NodeId> =
            HfsWriter::children(fs.as_ref(), copy)
                .unwrap()
                .into_iter()
                .map(|(node, name)| (name, node))
                .collect();
        assert_eq!(inside.len(), 3);
        // One inode with two names, not the source's and not two files.
        assert_eq!(inside["a"], inside["b"]);
        assert_ne!(inside["a"], file);
        let owner = fs.metadata(inside["s"]).unwrap().owner.expect("owner");
        assert_eq!((owner.user, owner.group), (33, 44));
        let judged = wr.check().unwrap();
        assert!(judged.problems.is_empty(), "{:?}", judged.problems);
    }

    /// A copy within an APFS volume (the fixture container): a file is cloned, a folder
    /// walked, a link kept, a taken name numbered, and the result is a clean container.
    #[test]
    fn copy_within_an_apfs_volume_clones_files_and_walks_folders() {
        use disk_atlas_lib::fs::{LinkKind, NewTimes};
        let write = disk_atlas_lib::fs::writable::mount_apfs_writable(
            atlas_apfs::testing::fixture_target(),
        )
        .unwrap();
        let fs: Arc<dyn FileSystem> = write.volume(0).unwrap();
        let w = HfsWriter::new(Arc::clone(&fs)).unwrap();
        assert!(w.can_copy_within());
        let wr = fs.writer().unwrap();
        let t = NewTimes::default();
        let root = fs.root();
        let docs = wr.create_dir(root, "Docs", &t).unwrap();
        let body = b"some bytes";
        wr.create_file(docs, "a.txt", &mut &body[..], 10, &t, &mut |_| {
            ControlFlow::Continue(())
        })
        .unwrap();
        wr.create_link(
            docs,
            "ln",
            "a.txt",
            LinkKind::Symlink { directory: false },
            &t,
        )
        .unwrap();
        let report = w
            .copy_within(root, &[(docs, "Docs".to_owned())], &|_| true)
            .unwrap();
        assert_eq!(report.names, ["Docs (2)"]);
        assert_eq!(report.folders, 1);
        assert_eq!(report.files, 2); // the file and the link
        let copy = fs.lookup(root, "Docs (2)").unwrap().unwrap();
        let file = fs.lookup(copy, "a.txt").unwrap().unwrap();
        let src = fs.open(file, disk_atlas_lib::fs::Stream::Data).unwrap();
        let mut got = vec![0u8; 10];
        src.read_at(0, &mut got).unwrap();
        assert_eq!(&got, body);
        assert!(fs.lookup(copy, "ln").unwrap().is_some());
        // A folder copied into itself does not run away.
        let again = w
            .copy_within(docs, &[(docs, "Docs".to_owned())], &|_| true)
            .unwrap();
        assert_eq!(again.folders, 1);
        // Cancelling stops with what is finished kept.
        let cancelled = w.copy_within(root, &[(docs, "Docs".to_owned())], &|_| false);
        assert!(matches!(cancelled, Err(Error::Cancelled)));
        write.finish().unwrap();
        assert!(write.check().unwrap().is_clean());
    }

    /// A job is one transaction, not one checkpoint per item: nothing in a copy within the
    /// volume, a delete of many files or a delete of a folder commits before its end.
    #[test]
    fn nothing_is_deleted_from_a_volume_a_copy_is_reading() {
        let write = disk_atlas_lib::fs::writable::mount_apfs_writable(
            atlas_apfs::testing::fixture_target(),
        )
        .unwrap();
        let fs: Arc<dyn FileSystem> = write.volume(0).unwrap();
        let w = HfsWriter::new(Arc::clone(&fs)).unwrap();
        let root = fs.root();
        let t = disk_atlas_lib::fs::NewTimes::default();
        let file = fs
            .writer()
            .unwrap()
            .create_file(root, "held", &mut &b"data"[..], 4, &t, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        let reading = ReadHold::new(&fs);
        let refused = w.delete_in(root, &[(file, "held".to_owned())]);
        assert!(
            matches!(refused, Err(Error::ReadOnly { .. })),
            "{refused:?}"
        );
        assert_eq!(fs.lookup(root, "held").unwrap(), Some(file));
        drop(reading);
        w.delete_in(root, &[(file, "held".to_owned())]).unwrap();
        assert_eq!(fs.lookup(root, "held").unwrap(), None);
    }

    /// Turning writing on mounts the volume again: a job that started before still counts.
    #[test]
    fn a_read_hold_follows_its_volume_to_a_new_mount() {
        let mount = || -> Arc<dyn FileSystem> {
            Arc::new(disk_atlas_lib::fs::native::NativeFs::new(std::env::temp_dir(), "t").unwrap())
        };
        let (before, after) = (mount(), mount());
        assert!(before.identity().is_none());
        let reading = ReadHold::new(&before);
        assert!(!ReadHold::held(&after));
        ReadHold::carry(&before, &after);
        assert!(ReadHold::held(&after));
        drop(reading);
        assert!(!ReadHold::held(&after));
    }

    #[test]
    fn big_jobs_on_an_apfs_volume_commit_once_not_per_item() {
        use disk_atlas_lib::fs::NewTimes;
        let write = disk_atlas_lib::fs::writable::mount_apfs_writable(
            atlas_apfs::testing::fixture_target(),
        )
        .unwrap();
        let fs: Arc<dyn FileSystem> = write.volume(0).unwrap();
        let w = HfsWriter::new(Arc::clone(&fs)).unwrap();
        let wr = fs.writer().unwrap();
        let t = NewTimes::default();
        let root = fs.root();
        let docs = wr.create_dir(root, "Docs", &t).unwrap();
        let mut files = Vec::new();
        wr.batch(&mut |b| {
            for i in 0..200 {
                let id = b.create_file(
                    docs,
                    &format!("f{i:03}"),
                    &mut &b"data"[..],
                    4,
                    &t,
                    &mut |_| ControlFlow::Continue(()),
                )?;
                files.push((id, format!("f{i:03}")));
            }
            Ok(())
        })
        .unwrap();
        let before = write.xid();
        w.copy_within(root, &[(docs, "Docs".to_owned())], &|_| true)
            .unwrap();
        let copied = write.xid() - before;
        let before = write.xid();
        w.trash(docs, Some(&["Docs".to_owned()]), &files[..100])
            .unwrap();
        let trashed = write.xid() - before;
        let files = files[100..].to_vec();
        let before = write.xid();
        w.delete_in(docs, &files).unwrap();
        let deleted_files = write.xid() - before;
        let before = write.xid();
        let copy = fs.lookup(root, "Docs (2)").unwrap().unwrap();
        w.delete_in(root, &[(copy, "Docs (2)".to_owned())]).unwrap();
        let deleted_folder = write.xid() - before;
        // The reads that find the nodes commit once; the work itself adds at most one more.
        assert!(copied <= 3, "copy_within advanced {copied} checkpoints");
        assert!(trashed <= 6, "trash of 100 advanced {trashed}");
        assert!(deleted_files <= 3, "delete_in advanced {deleted_files}");
        assert!(
            deleted_folder <= 3,
            "folder delete advanced {deleted_folder}"
        );
    }

    /// A copy of host items with streams, links and a hard-linked set into NTFS (a copy in memory
    /// of Windows' own `recycle-item` volume, `DISK_ATLAS_NTFS_BASES=<the y3-bases folder>`; the
    /// host must be Windows). The checker finds nothing wrong afterwards; with
    /// `DISK_ATLAS_KEEP_IMAGE=<file>` the volume is also written there for the outside checkers.
    /// Y4 F4: a copy from Windows to FAT keeps the read-only, hidden and system flags of file and folder.
    #[cfg(windows)]
    #[test]
    fn a_fat_volume_keeps_the_flags_of_a_windows_source() {
        use disk_atlas_lib::io::block::MemTarget;

        let host = std::env::temp_dir().join(format!("da-f4-attrs-{}", std::process::id()));
        let folder = host.join("Flagged folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("locked.txt"), b"locked").unwrap();
        std::fs::write(folder.join("plain.txt"), b"plain").unwrap();
        let attrib = |args: &[&str], path: &std::path::Path| {
            let status = std::process::Command::new("attrib")
                .args(args)
                .arg(path)
                .status()
                .unwrap();
            assert!(status.success());
        };
        attrib(&["+R", "+H"], &folder.join("locked.txt"));
        attrib(&["+H"], &folder);

        let image = atlas_fat::test_volume::standard(atlas_fat::boot::FatKind::Fat32).image;
        let shared = Arc::new(MemTarget::new(image));
        let target = Arc::clone(&shared);
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            target,
            disk_atlas_lib::fs::probe::Content::Fat,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");
        writer
            .copy_in(fs.root(), std::slice::from_ref(&folder), &|_| true)
            .unwrap();
        attrib(&["-R", "-H"], &folder.join("locked.txt"));
        attrib(&["-H"], &folder);
        std::fs::remove_dir_all(&host).ok();

        // The folder reads back hidden; the files' short entries carry the flags (the reader reports
        // only the hidden one, so the read-only bit is read from the entry's bytes).
        let root = fs
            .lookup(fs.root(), "Flagged folder")
            .unwrap()
            .expect("the folder");
        let folder_meta = fs.metadata(root).unwrap();
        assert!(
            folder_meta
                .flags
                .contains(disk_atlas_lib::fs::EntryFlags::HIDDEN),
            "{folder_meta:?}"
        );
        let image = shared.snapshot();
        let attribute_of = |short: &[u8; 11]| {
            let at = image
                .windows(11)
                .position(|w| w == short)
                .unwrap_or_else(|| panic!("no entry {}", String::from_utf8_lossy(short)));
            image[at + 11]
        };
        let locked = attribute_of(b"LOCKED  TXT");
        assert_eq!(locked & 0x03, 0x03, "read-only and hidden: {locked:#x}");
        let plain = attribute_of(b"PLAIN   TXT");
        assert_eq!(plain & 0x07, 0, "no flags: {plain:#x}");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    fn an_ntfs_volume_takes_streams_links_and_hard_links_from_the_host() {
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
        let as_target: Arc<dyn BlockTarget> = target.clone();
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            as_target,
            disk_atlas_lib::fs::probe::Content::Ntfs,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");

        let host =
            std::env::temp_dir().join(format!("disk-atlas-ntfs-links-{}", std::process::id()));
        let tree = host.join("Tree");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::create_dir(tree.join("real")).unwrap();
        std::fs::write(tree.join("a.txt"), b"alpha").unwrap();
        std::fs::write(
            tree.join("a.txt:Zone.Identifier"),
            b"[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        std::fs::write(tree.join("a.txt:note"), vec![5u8; 9000]).unwrap();
        std::fs::hard_link(tree.join("a.txt"), tree.join("sub").join("b.txt")).unwrap();
        std::fs::write(tree.join("solo.txt"), b"alone").unwrap();
        std::fs::write(tree.join("sub:meta"), b"folder stream").unwrap();
        // A symbolic link needs a privilege the person may not have: left out of the check then.
        let symlink = std::os::windows::fs::symlink_file("a.txt", tree.join("rel.txt")).is_ok();
        let junction = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(tree.join("junc"))
            .arg(tree.join("real"))
            .output()
            .unwrap()
            .status
            .success();
        assert!(junction, "mklink /J failed");

        let report = writer
            .copy_in(fs.root(), std::slice::from_ref(&tree), &|_| true)
            .unwrap();
        let _ = std::fs::remove_dir_all(&host);
        assert_eq!(report.skipped_links, 0, "{report:?}");

        let root = fs.root();
        let tree = fs.lookup(root, "Tree").unwrap().unwrap();
        let a = fs.lookup(tree, "a.txt").unwrap().unwrap();
        let sub = fs.lookup(tree, "sub").unwrap().unwrap();
        // One file with two names.
        assert_eq!(fs.lookup(sub, "b.txt").unwrap(), Some(a));
        let solo = fs.lookup(tree, "solo.txt").unwrap().unwrap();
        assert_ne!(solo, a);
        // Its streams, byte for byte; the content stays what it was.
        let stream = |name: &str| fs.read_xattr(a, name, 1 << 20).unwrap();
        assert_eq!(
            stream("Zone.Identifier").unwrap(),
            b"[ZoneTransfer]\r\nZoneId=3\r\n"
        );
        assert_eq!(stream("note").unwrap(), vec![5u8; 9000]);
        let data = fs.open(a, disk_atlas_lib::fs::Stream::Data).unwrap();
        let mut got = vec![0u8; 5];
        data.read_bulk(0, &mut got).unwrap();
        assert_eq!(got, b"alpha");
        assert_eq!(
            fs.read_xattr(sub, "meta", 1 << 20).unwrap().unwrap(),
            b"folder stream"
        );
        // A junction is a folder that points at the target; a symbolic link points at its own.
        let junc = fs.lookup(tree, "junc").unwrap().unwrap();
        let md = fs.metadata(junc).unwrap();
        assert_eq!(md.kind, NodeKind::Symlink, "{md:?}");
        assert!(
            md.link_target
                .as_deref()
                .is_some_and(|t| t.ends_with("real")),
            "{md:?}"
        );
        if symlink {
            let rel = fs.lookup(tree, "rel.txt").unwrap().unwrap();
            let md = fs.metadata(rel).unwrap();
            assert_eq!(md.kind, NodeKind::Symlink, "{md:?}");
            assert_eq!(md.link_target.as_deref(), Some("a.txt"));
        }

        writer.close().unwrap();
        let snapshot = target.snapshot();
        if let Some(keep) = std::env::var_os("DISK_ATLAS_KEEP_IMAGE") {
            std::fs::write(keep, &snapshot).unwrap();
        }
        let check = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(snapshot),
        ));
        assert!(check.is_clean(), "{:?}", check.problems);
    }

    /// NTFS through the writer the app makes when writing is enabled, on a copy in memory of
    /// Windows' own `recycle-item` volume (`DISK_ATLAS_NTFS_BASES=<the y3-bases folder>`):
    /// a folder is copied in (one batch), binned, listed, restored, binned again and emptied.
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    fn an_ntfs_volume_takes_a_copy_and_a_delete_to_its_bin() {
        use disk_atlas_lib::fs::bin_items::{Clash, list_bin};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
        let as_target: Arc<dyn BlockTarget> = target.clone();
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            as_target,
            disk_atlas_lib::fs::probe::Content::Ntfs,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");
        let root = fs.root();

        let host = std::env::temp_dir().join(format!("disk-atlas-ntfs-{}", std::process::id()));
        let folder = host.join("Album");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("one.txt"), b"first").unwrap();
        std::fs::write(folder.join("two.bin"), vec![9u8; 70_000]).unwrap();
        std::fs::create_dir(folder.join("Old")).unwrap();
        std::fs::write(folder.join("Old").join("deep.txt"), b"deep").unwrap();
        // A hidden, read-only file with old dates keeps them.
        #[cfg(windows)]
        let marked = folder.join("one.txt");
        #[cfg(windows)]
        let then = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTimesExt;
            let times = std::fs::FileTimes::new()
                .set_created(then)
                .set_modified(then)
                .set_accessed(then);
            // Sparse files: 4 GiB with two short stretches of data, and a small compressed one.
            // The volume is far smaller than the first, so only its holes let it fit.
            sparse_file(&folder.join("sparse.bin"), SPARSE_LEN, &[0, 3 << 30]);
            sparse_file(&folder.join("both.bin"), 1 << 20, &[0, 700 << 10]);
            let packed = std::process::Command::new("compact")
                .args(["/c", "/q"])
                .arg(folder.join("both.bin"))
                .output()
                .unwrap();
            assert!(packed.status.success(), "{packed:?}");
            let file = File::options().write(true).open(&marked).unwrap();
            file.set_times(times).unwrap();
            drop(file);
            let status = std::process::Command::new("attrib")
                .args(["+R", "+H"])
                .arg(&marked)
                .status()
                .unwrap();
            assert!(status.success());
            // A compressed file stays compressed, a hidden folder hidden.
            for (tool, args, path) in [
                ("compact", ["/c", "/q"], folder.join("two.bin")),
                ("attrib", ["+H", "+A"], folder.clone()),
            ] {
                let run = std::process::Command::new(tool)
                    .args(args)
                    .arg(path)
                    .output()
                    .unwrap();
                assert!(run.status.success(), "{run:?}");
            }
            // The folders' dates, once nothing more is made inside them.
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
            };
            for path in [folder.join("Old"), folder.clone()] {
                let handle = std::fs::OpenOptions::new()
                    .access_mode(FILE_WRITE_ATTRIBUTES)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                    .open(path)
                    .unwrap();
                handle.set_times(times).unwrap();
            }
        }
        let started = std::time::Instant::now();
        let report = writer
            .copy_in(root, std::slice::from_ref(&folder), &|_| true)
            .unwrap();
        #[allow(clippy::print_stdout)] // The measurement (rule 5).
        {
            println!("copy in with a 4 GiB sparse file: {:?}", started.elapsed());
        }
        #[cfg(windows)]
        std::process::Command::new("attrib")
            .args(["-R", "-H"])
            .arg(&marked)
            .status()
            .unwrap();
        std::fs::remove_dir_all(&host).unwrap();
        let files = if cfg!(windows) { 5 } else { 3 };
        assert_eq!((report.files, report.folders), (files, 2), "{report:?}");
        let album = fs.lookup(root, "Album").unwrap().unwrap();
        assert!(fs.lookup(album, "two.bin").unwrap().is_some());
        #[cfg(windows)]
        {
            let one = fs.lookup(album, "one.txt").unwrap().unwrap();
            let md = fs.metadata(one).unwrap();
            let then = Some(Timestamp::from_system_time(then));
            assert_eq!((md.created, md.modified), (then, then));
            assert_eq!(md.accessed, then);
            assert!(md.flags.contains(EntryFlags::HIDDEN), "{:?}", md.flags);
            // A folder keeps the dates it had, although it was filled after it was made.
            let old = fs.lookup(album, "Old").unwrap().unwrap();
            for folder in [album, old] {
                let md = fs.metadata(folder).unwrap();
                assert_eq!((md.created, md.modified), (then, then));
            }
            for (name, len, offsets) in [
                ("sparse.bin", SPARSE_LEN, [0, 3u64 << 30]),
                ("both.bin", 1 << 20, [0, 700 << 10]),
            ] {
                let node = fs.lookup(album, name).unwrap().unwrap();
                let runs = fs.extents(node, disk_atlas_lib::fs::Stream::Data).unwrap();
                let held: u64 = runs.iter().map(|run| run.len).sum();
                let data = fs.open(node, disk_atlas_lib::fs::Stream::Data).unwrap();
                assert_eq!(data.len(), len, "{name}");
                assert!(held < len, "{name}: {held} bytes held, {runs:?}");
                let mut got = vec![0u8; SPARSE_STRETCH];
                for at in offsets {
                    data.read_bulk(at, &mut got).unwrap();
                    assert!(got == stretch(at), "{name} at {at}");
                }
                // In a hole: zeros.
                data.read_bulk(200 << 10, &mut got).unwrap();
                assert!(got.iter().all(|&byte| byte == 0), "{name}");
            }
            // Compressed on the host, so compressed here: its runs hold less than its length.
            let two = fs.lookup(album, "two.bin").unwrap().unwrap();
            let runs = fs.extents(two, disk_atlas_lib::fs::Stream::Data).unwrap();
            assert!(
                runs.iter().map(|run| run.len).sum::<u64>() < 70_000,
                "{runs:?}"
            );
            let flags = fs.metadata(album).unwrap().flags;
            assert!(flags.contains(EntryFlags::HIDDEN), "{flags:?}");
        }
        let dirty = || {
            use disk_atlas_lib::fs::ntfs::{mount, volinfo::FLAG_DIRTY};
            let source = disk_atlas_lib::io::block::MemSource::new(target.snapshot());
            mount(Arc::new(source))
                .unwrap()
                .volume_state()
                .unwrap()
                .has(FLAG_DIRTY)
        };
        assert!(dirty(), "set while writing");
        assert!(writer.close_if_idle(Duration::ZERO).unwrap());
        assert!(!dirty(), "clear after an idle close");
        // `Y3_S5_QUEUE=<dir>`: what was copied goes to Windows' own check too.
        #[cfg(windows)]
        if let Some(queue) = std::env::var_os("Y3_S5_QUEUE") {
            queue_the_copy(std::path::Path::new(&queue), &image, at, &target.snapshot());
        }
        writer.create_folder(root, "after idle").unwrap();
        assert!(dirty(), "set again by the next write");
        assert!(writer.close_if_idle(Duration::ZERO).unwrap());
        assert!(!dirty());

        let row = [(album, "Album".to_owned())];
        writer.trash(root, Some(&[]), &row).unwrap();
        assert!(fs.lookup(root, "Album").unwrap().is_none());
        let ours = || {
            list_bin(fs.as_ref())
                .unwrap()
                .into_iter()
                .filter(|entry| entry.original_name.as_deref() == Some("Album"))
                .collect::<Vec<_>>()
        };
        assert_eq!(ours().len(), 1);
        writer
            .restore_from_bin(&ours(), &mut |_, _| Clash::Skip, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        let album = fs.lookup(root, "Album").unwrap().expect("restored");
        writer
            .trash(root, Some(&[]), &[(album, "Album".to_owned())])
            .unwrap();
        let removed = writer
            .empty_bin(&ours(), &mut |_| ControlFlow::Continue(()))
            .unwrap();
        assert_eq!(removed, 1);
        assert!(ours().is_empty());
        writer.close().unwrap();
        let report = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(target.snapshot()),
        ));
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    const SPARSE_LEN: u64 = 4 << 30;
    const SPARSE_STRETCH: usize = 40_000;

    /// The data written at `at` of a test sparse file.
    fn stretch(at: u64) -> Vec<u8> {
        (0..SPARSE_STRETCH as u64)
            .map(|i| (at + i).wrapping_mul(31).to_le_bytes()[0] | 1)
            .collect()
    }

    /// A sparse host file of `len` bytes with a stretch of data at each of `offsets`.
    #[cfg(windows)]
    fn sparse_file(path: &std::path::Path, len: u64, offsets: &[u64]) {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = File::create(path).unwrap();
        let flag = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(path)
            .output()
            .unwrap();
        assert!(flag.status.success(), "{flag:?}");
        file.set_len(len).unwrap();
        for &at in offsets {
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(&stretch(at)).unwrap();
        }
    }

    /// The volume as it is now, back in its disk image, with what Windows should see in it.
    #[cfg(windows)]
    fn queue_the_copy(queue: &std::path::Path, image: &[u8], at: usize, volume: &[u8]) {
        use sha2::{Digest, Sha256};
        let mut whole = image.to_vec();
        whole[at..at + volume.len()].copy_from_slice(volume);
        std::fs::write(queue.join("s5-app-carry.vhd"), whole).unwrap();
        // 2001-09-09, the dates the host items had, in FILETIME ticks.
        let dated = "\"created\": 126444736000000000, \"modified\": 126444736000000000";
        let hash: String = {
            let mut both = vec![0u8; 1 << 20];
            for at in [0usize, 700 << 10] {
                both[at..at + SPARSE_STRETCH].copy_from_slice(&stretch(at as u64));
            }
            Sha256::digest(&both)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        };
        // `both.bin` was sparse and compressed on the host. The writer leaves its holes out but
        // marks it compressed only.
        let files = [
            format!("{{ \"path\": \"Album\", {dated} }}"),
            format!("{{ \"path\": \"Album/Old\", {dated} }}"),
            format!(
                "{{ \"path\": \"Album/one.txt\", \"size\": 5, {dated}, \"attributes\": [\"Hidden\", \"ReadOnly\"] }}"
            ),
            r#"{ "path": "Album/two.bin", "size": 70000, "attributes": ["Compressed"] }"#
                .to_owned(),
            format!(
                "{{ \"path\": \"Album/sparse.bin\", \"size\": {SPARSE_LEN}, \"attributes\": [\"SparseFile\"] }}"
            ),
            format!(
                "{{ \"path\": \"Album/both.bin\", \"size\": 1048576, \"sha256\": \"{hash}\", \"attributes\": [\"Compressed\"] }}"
            ),
        ];
        std::fs::write(
            queue.join("s5-app-carry.expect.json"),
            format!(
                "{{
  \"name\": \"s5-app-carry\",
  \"unit\": \"S5\",
  \"note\": \"a host folder copied in by the app: dates, attributes, compression, sparse files\",
  \"files\": [
    {}
  ]
}}
",
                files.join(
                    ",
    "
                )
            ),
        )
        .unwrap();
    }

    /// Permissions through the app's writer, on a copy of a Windows-made volume in memory.
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    fn permissions_are_set_on_an_item_and_passed_on_below_a_folder() {
        use disk_atlas_lib::fs::ntfs::security::{Descriptor, Sid, ace_flags, rights};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
        let as_target: Arc<dyn BlockTarget> = target.clone();
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            as_target,
            disk_atlas_lib::fs::probe::Content::Ntfs,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");
        let folder = writer.create_folder(fs.root(), "shared").unwrap();
        let sub = writer.create_folder(folder, "sub").unwrap();
        let leaf = writer.create_folder(sub, "leaf").unwrap();

        let read = |node| Descriptor::parse(&fs.security(node).unwrap().unwrap()).unwrap();
        let everyone = Sid::parse_str("S-1-1-0").unwrap();
        let rights_of = |node, inherited: bool| {
            read(node)
                .dacl
                .acl()
                .unwrap()
                .aces
                .iter()
                .filter(|a| a.sid.as_ref() == Some(&everyone) && a.inherited() == inherited)
                .map(|a| rights::map_generic(a.mask))
                .fold(0, |all, mask| all | mask)
        };

        // One item alone, read back through the same mount.
        let mut own = read(leaf);
        own.set_rights(&everyone, true, rights::READ, 0);
        writer.set_security(leaf, &own.to_bytes().unwrap()).unwrap();
        assert_eq!(rights_of(leaf, false), rights::READ);

        // Passed on: the children take the new entry and keep their own.
        let mut top = read(folder);
        top.set_rights(
            &everyone,
            true,
            rights::MODIFY,
            ace_flags::OBJECT_INHERIT | ace_flags::CONTAINER_INHERIT,
        );
        let top = top.to_bytes().unwrap();
        let mut idle_closed = None;
        let report = writer
            .set_security_below(folder, &top, Below::Propagate, &mut |_| {
                // The walk holds the volume: the idle timer must not clean it mid-way.
                idle_closed = Some(writer.close_if_idle(Duration::ZERO).unwrap());
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!((report.changed, report.skipped), (2, 0), "{report:?}");
        assert_eq!(idle_closed, Some(false));
        assert_eq!(rights_of(leaf, true), rights::MODIFY);
        assert_eq!(rights_of(leaf, false), rights::READ);

        // Replaced: the child's own entry goes.
        writer
            .set_security_below(folder, &top, Below::Replace, &mut |_| {
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(rights_of(leaf, false), 0);
        assert_eq!(rights_of(leaf, true), rights::MODIFY);

        writer.close().unwrap();
        let report = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(target.snapshot()),
        ));
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    /// Y5 N2: a copy inside an NTFS volume keeps the owner and the explicit entries of the
    /// source and takes the inheritable entries of the new parent, for the folder and for the
    /// file inside it. On a copy of a Windows-made volume in memory, ours and Windows' check.
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    fn copy_within_an_ntfs_volume_carries_the_permissions() {
        use disk_atlas_lib::fs::NewTimes;
        use disk_atlas_lib::fs::ntfs::security::{Descriptor, Sid, ace_flags, rights};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
        let as_target: Arc<dyn BlockTarget> = target.clone();
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            as_target,
            disk_atlas_lib::fs::probe::Content::Ntfs,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");
        assert!(writer.can_copy_within());
        let read = |node| Descriptor::parse(&fs.security(node).unwrap().unwrap()).unwrap();
        let everyone = Sid::parse_str("S-1-1-0").unwrap();
        let users = Sid::parse_str("S-1-5-32-545").unwrap();
        let inherit = ace_flags::OBJECT_INHERIT | ace_flags::CONTAINER_INHERIT;

        // A source tree under a parent that passes Everyone on, with one explicit entry for
        // Users on the folder and on the file, and an owner of its own.
        let from = writer.create_folder(fs.root(), "from").unwrap();
        let mut from_d = read(from);
        from_d.set_rights(&everyone, true, rights::READ, inherit);
        writer
            .set_security(from, &from_d.to_bytes().unwrap())
            .unwrap();
        let src = writer.create_folder(from, "src").unwrap();
        let w = fs.writer().unwrap();
        let body = b"carried";
        let file = w
            .create_file(
                src,
                "a.txt",
                &mut &body[..],
                body.len() as u64,
                &NewTimes::default(),
                &mut |_| ControlFlow::Continue(()),
            )
            .unwrap();
        let owner = Sid::parse_str("S-1-5-21-7-7-7-1005").unwrap();
        for node in [src, file] {
            let mut d = read(node);
            d.set_rights(&users, true, rights::MODIFY, 0);
            d.set_owner(owner.clone());
            writer.set_security(node, &d.to_bytes().unwrap()).unwrap();
        }

        // Another parent that passes Administrators on instead.
        let to = writer.create_folder(fs.root(), "to").unwrap();
        let admins = Sid::parse_str("S-1-5-32-544").unwrap();
        let mut to_d = read(to);
        to_d.set_rights(&admins, true, rights::READ, inherit);
        writer.set_security(to, &to_d.to_bytes().unwrap()).unwrap();

        writer
            .copy_within(to, &[(src, "src".into())], &|_| true)
            .unwrap();
        let copy = fs.lookup(to, "src").unwrap().unwrap();
        let copied = fs.lookup(copy, "a.txt").unwrap().unwrap();
        for node in [copy, copied] {
            let d = read(node);
            assert_eq!(d.owner.as_ref(), Some(&owner), "the owner is the source's");
            let aces = &d.dacl.acl().unwrap().aces;
            let has = |sid: &Sid, inherited: bool| {
                aces.iter()
                    .any(|a| a.sid.as_ref() == Some(sid) && a.inherited() == inherited)
            };
            assert!(has(&users, false), "the explicit entry stays");
            assert!(has(&admins, true), "the new parent's entry comes in");
            assert!(!has(&everyone, true), "the old parent's entry goes");
        }

        writer.close().unwrap();
        save_for_windows("within.vhd", &image, at, &target.snapshot());
        let report = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(target.snapshot()),
        ));
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    /// Y5 N2b item 7: a copy from a host NTFS folder into an engine NTFS volume carries the
    /// host's owner and explicit entries (the host's inherited ones are re-derived from the new
    /// parent). Windows only; on a copy of a Windows-made volume in memory, ours checks it.
    #[test]
    #[ignore = "needs the Windows-made bases: set DISK_ATLAS_NTFS_BASES"]
    #[cfg(windows)]
    fn copy_in_from_the_host_carries_the_descriptor() {
        use disk_atlas_lib::fs::ntfs::security::{Descriptor, Sid, ace_flags, control, rights};
        use disk_atlas_lib::io::block::{BlockTarget, MemTarget};

        let Some(bases) = std::env::var_os("DISK_ATLAS_NTFS_BASES") else {
            return;
        };
        let image = std::fs::read(std::path::Path::new(&bases).join("recycle-item.vhd")).unwrap();
        let at = (0..image.len() / 512)
            .map(|sector| sector * 512)
            .find(|&o| image.get(o + 3..o + 11) == Some(b"NTFS    ".as_slice()))
            .unwrap();
        let target = Arc::new(MemTarget::new(image[at..image.len() - 512].to_vec()));
        let as_target: Arc<dyn BlockTarget> = target.clone();
        let fs = disk_atlas_lib::fs::writable::mount_writable(
            as_target,
            disk_atlas_lib::fs::probe::Content::Ntfs,
            0,
        )
        .unwrap();
        let writer = HfsWriter::new(Arc::clone(&fs)).expect("mounted for writing");

        let host = std::env::temp_dir().join(format!("da-copyin-{}", std::process::id()));
        std::fs::create_dir_all(host.join("dir")).unwrap();
        std::fs::write(host.join("dir").join("a.txt"), b"carried").unwrap();
        let host_owner = Descriptor::parse(&host_facts::security(&host.join("dir")).unwrap())
            .unwrap()
            .owner;
        assert!(host_owner.is_some());
        // An explicit entry for Users on the folder, and the file cut off from its parent.
        let icacls = |args: &[&str]| {
            let out = std::process::Command::new("icacls")
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "icacls {args:?}: {out:?}");
        };
        icacls(&[
            host.join("dir").to_str().unwrap(),
            "/grant",
            "*S-1-5-32-545:(R)",
        ]);
        icacls(&[
            host.join("dir").join("a.txt").to_str().unwrap(),
            "/inheritance:d",
        ]);

        let to = writer.create_folder(fs.root(), "to").unwrap();
        let admins = Sid::parse_str("S-1-5-32-544").unwrap();
        let users = Sid::parse_str("S-1-5-32-545").unwrap();
        let inherit = ace_flags::OBJECT_INHERIT | ace_flags::CONTAINER_INHERIT;
        let mut to_d = Descriptor::parse(&fs.security(to).unwrap().unwrap()).unwrap();
        to_d.set_rights(&admins, true, rights::READ, inherit);
        writer.set_security(to, &to_d.to_bytes().unwrap()).unwrap();

        writer.copy_in(to, &[host.join("dir")], &|_| true).unwrap();
        let dir = fs.lookup(to, "dir").unwrap().unwrap();
        let file = fs.lookup(dir, "a.txt").unwrap().unwrap();
        let read = |node| Descriptor::parse(&fs.security(node).unwrap().unwrap()).unwrap();
        let has = |d: &Descriptor, sid: &Sid, inherited: bool| {
            d.dacl
                .acl()
                .unwrap()
                .aces
                .iter()
                .any(|a| a.sid.as_ref() == Some(sid) && a.inherited() == inherited)
        };
        for node in [dir, file] {
            let d = read(node);
            assert_eq!(d.owner, host_owner, "the host's owner comes along");
            assert!(d.dacl.acl().is_some_and(|acl| !acl.aces.is_empty()));
        }
        let (d, f) = (read(dir), read(file));
        assert!(has(&d, &users, false), "the explicit entry stays explicit");
        assert!(
            has(&d, &admins, true),
            "the folder takes the new parent's entry"
        );
        assert_eq!(d.control & control::DACL_PROTECTED, 0);
        assert_ne!(
            f.control & control::DACL_PROTECTED,
            0,
            "the protected flag comes along"
        );
        assert!(
            !has(&f, &admins, true),
            "a protected file takes nothing from its parent"
        );
        std::fs::remove_dir_all(&host).unwrap();

        writer.close().unwrap();
        save_for_windows("copy-in.vhd", &image, at, &target.snapshot());
        let report = disk_atlas_lib::fs::ntfs::check::check(Arc::new(
            disk_atlas_lib::io::block::MemSource::new(target.snapshot()),
        ));
        assert!(report.is_clean(), "{:?}", report.problems);
    }
}
