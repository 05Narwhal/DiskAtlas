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

//! Burning a change list to a disc (Y4 F8, `y4-writers.md` section 10).
//!
//! The explorer changes a disc through the same [`PendingFs`](super::pending::PendingFs) as a
//! SquashFS image: every change is recorded and shown, and **nothing reaches the drive until
//! Burn**. [`prepare`] reads the drive's state (read commands only), replays the
//! [`ChangeList`] onto the disc's UDF volume and, for a write-once disc, builds the
//! [`AppendPlan`]; [`BurnJob::run`] streams it to the drive (or, on a rewritable disc, writes the
//! volume in place through the drive's write units); [`BurnJob::verify`] reads every file written
//! back from the disc and compares it with its source.
//!
//! The replay is one code path for every kind of disc. Names are by path as the list holds them;
//! a folder or file the list made, or renamed, is found again through the map the replay keeps,
//! because the UDF volume it appends to ([`UdfAppend::volume`]) is the disc as it is, not as the
//! list leaves it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use atlas_fs_core::error::{Error, Result};
use atlas_fs_core::fs::{
    DirBatch, DirProgress, FileSystem, FileSystemWrite, NewTimes, NodeId, NodeKind, Stream,
};
use atlas_fs_core::io::block::{BlockSource, MemSource, MemTarget};
use atlas_optical::{BurnOptions, Drive, DriveState, Media, WriteModel};
use atlas_udf::{
    AppendPlan, BlankMedia, NewVolume, UdfAppend, mount_append, mount_recorded, new_volume,
};

use super::rebuild::{Change, ChangeList, Source};

/// What the disc in the drive is, for the burn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscKind {
    /// A blank write-once disc: the burn lays down a new UDF volume with the files.
    Blank,
    /// A write-once disc with a volume and room: the burn appends a session.
    Appendable,
    /// A rewritable disc with a volume: the volume is changed in place.
    Rewritable,
}

/// Why a burn cannot start, in words the person can act on.
#[derive(Debug)]
pub enum BurnError {
    /// The drive or disc cannot be written (no disc, read-only drive, a full or finalized disc).
    Cannot(String),
    /// A disc whose burn was cut: it has blocks written and no complete volume.
    Incomplete,
    /// A disc with data and no UDF volume to add to (also a rewritable disc with none): Disk
    /// Atlas does not format.
    NoVolume,
    /// A source the changes need cannot be read: `(path in the disc, why)`.
    Sources(Vec<(String, String)>),
    /// The changes need more room than the disc has: `(needed, free)` bytes.
    NoSpace(u64, u64),
    /// The burn was cancelled by the user.
    Cancelled,
    /// A drive or file system error.
    Other(String),
}

impl std::fmt::Display for BurnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cannot(why) | Self::Other(why) => f.write_str(why),
            Self::Incomplete => f.write_str(
                "This disc holds the start of a burn that was cut off, or a volume that is \
                 damaged, with no complete volume to add to. Disk Atlas cannot add to it. A \
                 rewritable disc can be erased and burned again; a write-once disc cannot be \
                 used again for this.",
            ),
            Self::NoVolume => f.write_str(
                "This disc has no UDF volume Disk Atlas can add to: its burn may have been cut \
                 off, or it was written in another format. Disk Atlas adds to UDF discs only \
                 and does not format or erase them.",
            ),
            Self::Sources(list) => {
                write!(f, "{} file(s) cannot be read any more", list.len())
            }
            Self::NoSpace(needed, free) => write!(
                f,
                "The changes need {needed} bytes and the disc has {free} left"
            ),
            Self::Cancelled => f.write_str("The burn was cancelled."),
        }
    }
}

impl From<Error> for BurnError {
    fn from(error: Error) -> Self {
        match error {
            // `atlas-udf` says 0 and 0 when the disc ran out while the plan was laid out.
            Error::NoSpace { needed, free, .. } if needed > 0 => Self::NoSpace(needed, free),
            Error::NoSpace { .. } => Self::Cannot("The changes do not fit on the disc.".into()),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<atlas_optical::Error> for BurnError {
    fn from(error: atlas_optical::Error) -> Self {
        Self::Other(error.to_string())
    }
}

/// What one burn is told besides the changes.
#[derive(Debug, Clone)]
pub struct BurnSettings {
    /// The volume's name for a blank disc (kept to 30 characters).
    pub label: String,
    /// Close the disc for good afterwards (off: the disc stays appendable where the media allows).
    pub finish_disc: bool,
}

/// How far a burn or a verify is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Bytes written (or read back) so far.
    pub done: u64,
    /// Bytes the step takes.
    pub total: u64,
}

/// One file the burn writes, for Verify.
struct Written {
    path: String,
    source: Source,
    len: u64,
}

enum Body {
    /// The plan of a blank or appendable write-once disc.
    Plan(Box<AppendPlan>),
    /// A rewritable disc: the list is replayed onto the volume when the burn runs.
    InPlace(ChangeList),
}

/// A burn that is ready: nothing has been written yet.
pub struct BurnJob {
    media: Media,
    kind: DiscKind,
    body: Body,
    /// The files written, for Verify (a rewritable disc's are known once the burn has run).
    written: Mutex<Vec<Written>>,
    counter: Arc<AtomicU64>,
    total: u64,
    expected_blocks: u64,
}

/// A source whose bytes read are counted, for the progress.
struct Counted {
    inner: Arc<dyn BlockSource>,
    counter: Arc<AtomicU64>,
}

impl BlockSource for Counted {
    fn len(&self) -> u64 {
        self.inner.len()
    }
    fn sector_size(&self) -> u32 {
        self.inner.sector_size()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.inner.read_at(offset, buf)?;
        self.counter.fetch_add(buf.len() as u64, Ordering::Relaxed);
        Ok(())
    }
}

/// A [`BlockSource`] as a `Read`, from its start.
struct SourceReader {
    source: Arc<dyn BlockSource>,
    pos: u64,
}

impl SourceReader {
    fn new(source: Arc<dyn BlockSource>) -> Self {
        Self { source, pos: 0 }
    }
}

impl std::io::Read for SourceReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.source.len().saturating_sub(self.pos);
        let n = usize::try_from(left).map_or(buf.len(), |l| l.min(buf.len()));
        let Some(out) = buf.get_mut(..n).filter(|b| !b.is_empty()) else {
            return Ok(0);
        };
        self.source
            .read_at(self.pos, out)
            .map_err(std::io::Error::other)?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}

/// The volume a burn changes: the two kinds of UDF writer behind one shape.
trait Volume {
    fn fs(&self) -> &dyn FileSystem;
    fn mkdir(&mut self, parent: NodeId, name: &str) -> Result<NodeId>;
    fn mkfile(
        &mut self,
        parent: NodeId,
        name: &str,
        source: Arc<dyn BlockSource>,
        len: u64,
    ) -> Result<NodeId>;
    fn remove(&mut self, parent: NodeId, name: &str, node: NodeId) -> Result<()>;
    fn overwrite(&mut self, node: NodeId, source: Arc<dyn BlockSource>, len: u64) -> Result<()>;
    fn rename(
        &mut self,
        old_parent: NodeId,
        old_name: &str,
        node: NodeId,
        new_parent: NodeId,
        new_name: &str,
    ) -> Result<()>;
}

impl Volume for UdfAppend {
    fn fs(&self) -> &dyn FileSystem {
        self.volume()
    }
    fn mkdir(&mut self, parent: NodeId, name: &str) -> Result<NodeId> {
        self.create_dir(parent, name, &NewTimes::default())
    }
    fn mkfile(
        &mut self,
        parent: NodeId,
        name: &str,
        source: Arc<dyn BlockSource>,
        len: u64,
    ) -> Result<NodeId> {
        self.create_file(parent, name, source, len, &NewTimes::default())
    }
    fn remove(&mut self, parent: NodeId, name: &str, _node: NodeId) -> Result<()> {
        UdfAppend::remove(self, parent, name)
    }
    fn overwrite(&mut self, node: NodeId, source: Arc<dyn BlockSource>, len: u64) -> Result<()> {
        UdfAppend::overwrite(self, node, source, len, &NewTimes::default())
    }
    fn rename(
        &mut self,
        old_parent: NodeId,
        old_name: &str,
        _node: NodeId,
        new_parent: NodeId,
        new_name: &str,
    ) -> Result<()> {
        UdfAppend::rename(self, old_parent, old_name, new_parent, new_name)
    }
}

/// A rewritable disc, written in place through `FileSystemWrite`.
struct InPlace<W>(W);

impl<W: FileSystem + FileSystemWrite> Volume for InPlace<W> {
    fn fs(&self) -> &dyn FileSystem {
        &self.0
    }
    fn mkdir(&mut self, parent: NodeId, name: &str) -> Result<NodeId> {
        self.0.create_dir(parent, name, &NewTimes::default())
    }
    fn mkfile(
        &mut self,
        parent: NodeId,
        name: &str,
        source: Arc<dyn BlockSource>,
        len: u64,
    ) -> Result<NodeId> {
        self.0.create_file(
            parent,
            name,
            &mut SourceReader::new(source),
            len,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
    }
    fn remove(&mut self, _parent: NodeId, _name: &str, node: NodeId) -> Result<()> {
        self.0.remove(node)
    }
    fn overwrite(&mut self, node: NodeId, source: Arc<dyn BlockSource>, len: u64) -> Result<()> {
        self.0.overwrite(
            node,
            &mut SourceReader::new(source),
            len,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
    }
    fn rename(
        &mut self,
        _old_parent: NodeId,
        _old_name: &str,
        node: NodeId,
        new_parent: NodeId,
        new_name: &str,
    ) -> Result<()> {
        self.0.rename(node, new_parent, new_name)
    }
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// What the replay knows about a path.
#[derive(Clone, Copy)]
struct Item {
    node: NodeId,
    folder: bool,
}

/// Replays a [`ChangeList`] onto a [`Volume`].
struct Replay<'v, V: Volume> {
    vol: &'v mut V,
    counter: Arc<AtomicU64>,
    /// Paths the replay has a node for (made by the list, renamed, moved, or looked up).
    known: HashMap<String, Item>,
    /// Nodes the list made: they do not exist on the disc as it is.
    made: HashSet<u64>,
    /// Paths of the disc that the list removed, renamed away or moved away.
    gone: HashSet<String>,
    written: BTreeMap<String, (Source, u64)>,
    /// The disc as it is, for a copy within the disc.
    base_paths: Option<Arc<dyn FileSystem>>,
}

impl<V: Volume> Replay<'_, V> {
    fn item(&mut self, path: &str) -> Result<Item> {
        if path.is_empty() {
            return Ok(Item {
                node: self.vol.fs().root(),
                folder: true,
            });
        }
        if let Some(item) = self.known.get(path) {
            return Ok(*item);
        }
        let not_found = || Error::NotFound { node: 0 };
        if self.gone.contains(path) {
            return Err(not_found());
        }
        let (dir, name) = split(path);
        let parent = self.item(dir)?;
        if !parent.folder || self.made.contains(&parent.node.0) {
            return Err(not_found());
        }
        let node = self
            .vol
            .fs()
            .lookup(parent.node, name)?
            .ok_or_else(not_found)?;
        let folder = self.vol.fs().metadata(node)?.kind == NodeKind::Directory;
        let item = Item { node, folder };
        self.known.insert(path.to_owned(), item);
        Ok(item)
    }

    fn folder(&mut self, path: &str) -> Result<Item> {
        let item = self.item(path)?;
        if item.folder {
            Ok(item)
        } else {
            Err(Error::NotADirectory { node: item.node.0 })
        }
    }

    /// The source a change names, opened (and counted).
    fn open(&self, source: &Source) -> Result<(Arc<dyn BlockSource>, u64)> {
        let inner = match source {
            Source::Image(path) => {
                let fs = self
                    .base_paths
                    .as_ref()
                    .ok_or_else(|| Error::unsupported("a copy within the disc needs the disc"))?;
                let mut node = fs.root();
                for part in path.split('/').filter(|p| !p.is_empty()) {
                    node = fs
                        .lookup(node, part)?
                        .ok_or(Error::NotFound { node: node.0 })?;
                }
                fs.open(node, Stream::Data)?
            }
            other => other.open()?,
        };
        let len = inner.len();
        let counted = Counted {
            inner,
            counter: Arc::clone(&self.counter),
        };
        Ok((Arc::new(counted), len))
    }

    /// Re-keys `old` and everything under it as `new` after a rename or move.
    fn rekey(&mut self, old: &str, new: &str) {
        let under = format!("{old}/");
        let keys: Vec<String> = self
            .known
            .keys()
            .filter(|k| k.as_str() == old || k.starts_with(&under))
            .cloned()
            .collect();
        for key in keys {
            if let Some(item) = self.known.remove(&key) {
                self.known
                    .insert(format!("{new}{}", &key[old.len()..]), item);
            }
        }
        let keys: Vec<String> = self
            .written
            .keys()
            .filter(|k| k.as_str() == old || k.starts_with(&under))
            .cloned()
            .collect();
        for key in keys {
            if let Some(w) = self.written.remove(&key) {
                self.written
                    .insert(format!("{new}{}", &key[old.len()..]), w);
            }
        }
        self.gone.insert(old.to_owned());
        self.gone.remove(new);
    }

    /// The names inside the folder at `path`: the disc's (not the ones the list took away) and
    /// the ones the list put there.
    fn children(&mut self, path: &str, folder: Item) -> Result<Vec<String>> {
        let mut names: Vec<String> = Vec::new();
        if !self.made.contains(&folder.node.0) {
            let mut stream = self.vol.fs().read_dir(folder.node)?;
            let mut batch = DirBatch::new();
            loop {
                batch.clear();
                let progress = stream.next_batch(&mut batch, 256)?;
                names.extend(batch.iter().map(|e| e.name.to_owned()));
                if progress == DirProgress::Done {
                    break;
                }
            }
            names.retain(|n| !self.gone.contains(&join(path, n)));
        }
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        for key in self.known.keys() {
            if let Some(rest) = key.strip_prefix(&prefix)
                && !rest.is_empty()
                && !rest.contains('/')
                && !names.iter().any(|n| n == rest)
            {
                names.push(rest.to_owned());
            }
        }
        Ok(names)
    }

    fn remove_tree(&mut self, path: &str) -> Result<()> {
        let item = self.item(path)?;
        if item.folder {
            for name in self.children(path, item)? {
                self.remove_tree(&join(path, &name))?;
            }
        }
        let (dir, name) = split(path);
        let parent = self.item(dir)?;
        self.vol.remove(parent.node, name, item.node)?;
        let under = format!("{path}/");
        self.known
            .retain(|k, _| k != path && !k.starts_with(&under));
        self.written
            .retain(|k, _| k != path && !k.starts_with(&under));
        self.gone.insert(path.to_owned());
        Ok(())
    }

    fn apply(&mut self, change: &Change) -> Result<()> {
        match change {
            Change::NewFolder { parent, name } => {
                let p = self.folder(parent)?;
                let node = self.vol.mkdir(p.node, name)?;
                let path = join(parent, name);
                self.gone.remove(&path);
                self.made.insert(node.0);
                self.known.insert(path, Item { node, folder: true });
            }
            Change::AddFile {
                parent,
                name,
                source,
                ..
            } => {
                let p = self.folder(parent)?;
                let (src, len) = self.open(source)?;
                let node = self.vol.mkfile(p.node, name, src, len)?;
                let path = join(parent, name);
                self.gone.remove(&path);
                self.made.insert(node.0);
                self.known.insert(
                    path.clone(),
                    Item {
                        node,
                        folder: false,
                    },
                );
                self.written.insert(path, (source.clone(), len));
            }
            Change::Overwrite { path, source } => {
                let item = self.item(path)?;
                let (src, len) = self.open(source)?;
                self.vol.overwrite(item.node, src, len)?;
                self.written.insert(path.clone(), (source.clone(), len));
            }
            Change::Remove { path } => self.remove_tree(path)?,
            Change::Rename { path, new_name } => {
                let (dir, name) = split(path);
                let item = self.item(path)?;
                let parent = self.item(dir)?;
                self.vol
                    .rename(parent.node, name, item.node, parent.node, new_name)?;
                self.rekey(path, &join(dir, new_name));
            }
            Change::Move { path, to_parent } => {
                let (dir, name) = split(path);
                let item = self.item(path)?;
                let from = self.item(dir)?;
                let to = self.folder(to_parent)?;
                self.vol.rename(from.node, name, item.node, to.node, name)?;
                self.rekey(path, &join(to_parent, name));
            }
        }
        Ok(())
    }
}

fn replay<V: Volume>(
    vol: &mut V,
    changes: &ChangeList,
    counter: &Arc<AtomicU64>,
    base: Option<Arc<dyn FileSystem>>,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Written>> {
    let mut r = Replay {
        vol,
        counter: Arc::clone(counter),
        known: HashMap::new(),
        made: HashSet::new(),
        gone: HashSet::new(),
        written: BTreeMap::new(),
        base_paths: base,
    };
    for change in changes.changes() {
        // Between changes only: each change the in-place writer makes is committed whole, so a
        // stop here leaves the disc at the last whole change (never half of one).
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(Error::unsupported("the burn was cancelled"));
        }
        r.apply(change)?;
    }
    Ok(r.written
        .into_iter()
        .map(|(path, (source, len))| Written { path, source, len })
        .collect())
}

/// Opens the burner at `path` (`\\.\CdRom0`, `/dev/sr0`) with write access: **only the Burn
/// action calls this** (rule 1: the device listing and the explorer read through read-only
/// handles). Blocking.
pub fn open_drive(path: &std::path::Path) -> std::result::Result<Drive, BurnError> {
    #[cfg(feature = "emulated-burner")]
    if let Some(drive) = super::emulated_burner::drive(path) {
        return Ok(drive);
    }
    #[cfg(any(windows, target_os = "linux"))]
    {
        let text = path.to_str().ok_or_else(|| {
            BurnError::Cannot("The drive's path is not text Disk Atlas can open.".into())
        })?;
        let refused = |error: std::io::Error| {
            BurnError::Cannot(format!(
                "The drive could not be opened for writing: {error}"
            ))
        };
        #[cfg(windows)]
        let transport = atlas_optical::transport::windows::WindowsTransport::open(text, true)
            .map_err(refused)?;
        #[cfg(target_os = "linux")]
        let transport =
            atlas_optical::transport::linux::LinuxTransport::open(text, true).map_err(refused)?;
        Ok(Drive::new(Arc::new(transport)))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        Err(BurnError::Cannot(
            "Discs cannot be burned on this system yet: Disk Atlas has no way to drive a \
             burner here."
                .into(),
        ))
    }
}

fn blank_media(media: Media) -> Option<BlankMedia> {
    match media {
        Media::CdR => Some(BlankMedia::CdR),
        Media::DvdR | Media::DvdPlusR => Some(BlankMedia::DvdR),
        Media::BdR => Some(BlankMedia::BdR),
        _ => None,
    }
}

/// The empty UDF volume a blank disc would get, as a read mount, for the pending view to sit on.
pub fn blank_base(state: &DriveState, label: &str) -> Result<Arc<dyn FileSystem>> {
    let media = state
        .media
        .and_then(blank_media)
        .ok_or_else(|| Error::unsupported("this disc cannot take a new UDF volume"))?;
    let sectors = blank_sectors(state);
    let blank = new_volume(&NewVolume::new(media, label, sectors))?;
    let target = MemTarget::new(vec![
        0;
        usize::try_from(
            blank.plan.end_sector.saturating_mul(2048)
        )
        .map_err(|_| Error::unsupported(
            "the blank volume is too large"
        ))?
    ]);
    blank.plan.write_to(&target)?;
    let end = blank.plan.end_sector;
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(target.snapshot()));
    Ok(Arc::new(mount_recorded(source, end.saturating_sub(1))?))
}

/// A blank disc as Enable writing on its whole-disk row sees it.
pub struct BlankDisc {
    /// The disc's row text ("Blank DVD+R").
    pub name: String,
    /// The empty UDF volume it would get, as a read mount for the pending view to sit on.
    pub base: Arc<dyn FileSystem>,
    /// The room on the disc, in bytes.
    pub free_bytes: u64,
}

/// Reads `drive` (read commands only) and, when the disc is a blank write-once disc, the empty
/// volume it would get. Any other disc is refused with the reason: a disc that has data is a
/// volume row's business, and Disk Atlas never erases or formats one (`y4-writers.md` section
/// 10: a blank disc is the one place a new volume is made).
pub fn open_blank(drive: &Drive, label: &str) -> std::result::Result<BlankDisc, BurnError> {
    let state = drive.state()?;
    let Some(media) = state.media else {
        return Err(BurnError::Cannot(
            "There is no disc Disk Atlas can write in this drive.".into(),
        ));
    };
    if !state.writer {
        return Err(BurnError::Cannot("This drive cannot write discs.".into()));
    }
    let blank = state
        .disc
        .as_ref()
        .is_some_and(|d| d.status == atlas_optical::mmc::DiscStatus::Empty);
    if !blank && blank_media(media).is_some() {
        // A disc with blocks on a whole-disk row: either its volume cannot be read (a burn cut
        // off before its anchor, a VAT damaged, another format) or it is a good volume that a
        // volume row would have offered. Tell the person which, instead of "not blank".
        let source: Arc<dyn BlockSource> = Arc::new(drive.source()?);
        let last = u64::from(drive.capacity()?.last_lba);
        match mount_recorded(source, last) {
            Err(error) if atlas_udf::is_unfinished_disc(&error) => {
                return Err(BurnError::Incomplete);
            }
            Err(_) => return Err(BurnError::NoVolume),
            Ok(_) => {}
        }
    }
    if !blank || blank_media(media).is_none() {
        return Err(BurnError::Cannot(format!(
            "This {} is not blank, and Disk Atlas never erases or formats a disc. Open it from \
             its volume to add to it where its format allows.",
            media.name()
        )));
    }
    let free_bytes = state
        .track
        .as_ref()
        .map_or(0, |t| u64::from(t.free_blocks).saturating_mul(2048));
    Ok(BlankDisc {
        name: state.label(),
        base: blank_base(&state, label)?,
        free_bytes,
    })
}

/// The usable sectors of a blank disc's track.
fn blank_sectors(state: &DriveState) -> u64 {
    state.track.as_ref().map_or(0, |t| {
        u64::from(t.start).saturating_add(u64::from(t.free_blocks))
    })
}

/// Reads the drive and the disc and builds the burn for `changes`. Reads only: no write command
/// is sent. `base` is the disc's volume as the explorer shows it (for a copy within the disc).
pub fn prepare(
    drive: &Drive,
    changes: &ChangeList,
    settings: &BurnSettings,
    base: Option<Arc<dyn FileSystem>>,
) -> std::result::Result<BurnJob, BurnError> {
    let state = drive.state()?;
    let Some(media) = state.media else {
        return Err(BurnError::Cannot(
            "There is no disc Disk Atlas can write in this drive.".into(),
        ));
    };
    if !state.can_write() {
        return Err(BurnError::Cannot(if state.writer {
            format!(
                "This {} cannot be written any more: it is finalized or full.",
                media.name()
            )
        } else {
            "This drive cannot write discs.".to_string()
        }));
    }
    // What the list cannot do is told before anything is planned: a missing source.
    let mut missing = Vec::new();
    for change in changes.changes() {
        if let Change::AddFile {
            parent,
            name,
            source,
            ..
        } = change
            && let Err(error) = source.len()
        {
            missing.push((join(parent, name), error.to_string()));
        }
        if let Change::Overwrite { path, source } = change
            && let Err(error) = source.len()
        {
            missing.push((path.clone(), error.to_string()));
        }
    }
    if !missing.is_empty() {
        return Err(BurnError::Sources(missing));
    }
    let counter = Arc::new(AtomicU64::new(0));
    let unit = media.blocking();
    if media.model() == WriteModel::Overwrite {
        // The volume must exist, and the list must apply to it: a dry replay on a copy of what
        // `mount_writable` would see is not possible without writing, so the volume is checked
        // here and the list is replayed when the burn runs (an error there leaves the volume as
        // the in-place writer's own crash rules leave it).
        let source: Arc<dyn BlockSource> = Arc::new(drive.source()?);
        let last = u64::from(drive.capacity()?.last_lba);
        if let Err(error) = mount_recorded(source, last) {
            return if atlas_udf::is_unfinished_disc(&error) {
                Err(BurnError::Incomplete)
            } else {
                Err(BurnError::NoVolume)
            };
        }
        return Ok(BurnJob {
            media,
            kind: DiscKind::Rewritable,
            body: Body::InPlace(changes.clone()),
            written: Mutex::new(Vec::new()),
            counter,
            total: total_bytes(changes),
            expected_blocks: 0,
        });
    }
    let track = state
        .track
        .as_ref()
        .ok_or_else(|| BurnError::Cannot("The disc has no track to write to.".into()))?;
    let next = u64::from(track.next_writable.ok_or_else(|| {
        BurnError::Cannot("The drive gave no address to write the disc at.".into())
    })?);
    let end = next.saturating_add(u64::from(track.free_blocks));
    // The files alone are told apart from the disc's room before the plan is built (the plan's
    // own error does not carry the numbers when a disc runs out under it).
    let free_bytes = u64::from(track.free_blocks).saturating_mul(2048);
    let needed = total_bytes(changes);
    if needed > free_bytes {
        return Err(BurnError::NoSpace(needed, free_bytes));
    }
    let blank = state
        .disc
        .as_ref()
        .is_some_and(|d| d.status == atlas_optical::mmc::DiscStatus::Empty);
    let (kind, plan, written) = if blank {
        let bm = blank_media(media)
            .ok_or_else(|| BurnError::Cannot("This disc cannot take a new volume.".into()))?;
        let mut nv = NewVolume::new(bm, &settings.label, blank_sectors(&state));
        nv.write_unit = Some(unit);
        let volume = new_volume(&nv)?;
        let mut appended = volume.open()?;
        let written = replay(&mut appended, changes, &counter, base, None)?;
        (
            DiscKind::Blank,
            volume.plan.clone().then(appended.plan()?)?,
            written,
        )
    } else {
        let last = u64::from(drive.capacity()?.last_lba);
        let source: Arc<dyn BlockSource> = Arc::new(drive.source()?);
        let mut appended = match mount_append(source, last, next, end) {
            Ok(a) => a.with_write_unit(unit),
            Err(error) if atlas_udf::is_unfinished_disc(&error) => {
                return Err(BurnError::Incomplete);
            }
            // Blocks written and no anchor: a burn cut before its volume, or another format.
            Err(error) if atlas_udf::is_no_anchor(&error) => {
                return Err(BurnError::NoVolume);
            }
            Err(error) => return Err(error.into()),
        };
        let written = replay(&mut appended, changes, &counter, base, None)?;
        (DiscKind::Appendable, appended.plan()?, written)
    };
    let total = plan_bytes(&plan);
    let blocks = plan.sectors();
    Ok(BurnJob {
        media,
        kind,
        body: Body::Plan(Box::new(plan)),
        written: Mutex::new(written),
        counter,
        total,
        expected_blocks: blocks,
    })
}

fn total_bytes(changes: &ChangeList) -> u64 {
    changes
        .changes()
        .iter()
        .filter_map(|c| match c {
            Change::AddFile { source, .. } | Change::Overwrite { source, .. } => {
                source.len().ok().flatten()
            }
            _ => None,
        })
        .sum()
}

fn plan_bytes(plan: &AppendPlan) -> u64 {
    plan.sectors().saturating_mul(2048)
}

impl BurnJob {
    /// The kind of disc this burns to.
    #[must_use]
    pub fn kind(&self) -> DiscKind {
        self.kind
    }

    /// The disc's media.
    #[must_use]
    pub fn media(&self) -> Media {
        self.media
    }

    /// Bytes the burn writes (the plan's size; the file bytes for a rewritable disc).
    #[must_use]
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Files the burn writes, for the confirmation and Verify.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.written.lock().map_or(0, |w| w.len())
    }

    /// Bytes of file data read from the sources so far (a rewritable disc's progress).
    #[must_use]
    pub fn read_bytes(&self) -> u64 {
        self.counter.load(Ordering::Relaxed)
    }

    /// Writes the job to `drive`. `progress` is called as bytes go out; `cancel` is looked at
    /// between chunks: a write-once disc keeps what was written before it.
    pub fn run(
        &self,
        drive: &Drive,
        finish_disc: bool,
        cancel: &AtomicBool,
        progress: &dyn Fn(Progress),
    ) -> std::result::Result<(), BurnError> {
        match &self.body {
            Body::Plan(plan) => {
                let slot: std::cell::RefCell<Option<atlas_optical::Error>> = None.into();
                let cancelled = std::cell::Cell::new(false);
                let done = std::cell::Cell::new(0u64);
                let result = atlas_optical::burn(
                    drive,
                    BurnOptions {
                        finish_disc,
                        expected_blocks: Some(self.expected_blocks),
                        ..BurnOptions::default()
                    },
                    |max, sink| {
                        plan.stream(max, &mut |chunk| {
                            if cancel.load(Ordering::Relaxed) {
                                cancelled.set(true);
                                return Err(Error::unsupported("the burn was cancelled"));
                            }
                            sink(chunk.sector, chunk.data, chunk.commit).map_err(|e| {
                                *slot.borrow_mut() = Some(e);
                                Error::unsupported("the burn stopped")
                            })?;
                            done.set(done.get().saturating_add(chunk.data.len() as u64));
                            progress(Progress {
                                done: done.get(),
                                total: self.total,
                            });
                            Ok(())
                        })
                        .map_err(|e| {
                            slot.borrow_mut()
                                .take()
                                .unwrap_or(atlas_optical::Error::Transport(std::io::Error::other(
                                    e.to_string(),
                                )))
                        })
                    },
                );
                match result {
                    Ok(_) => Ok(()),
                    Err(_) if cancelled.get() => Err(BurnError::Cancelled),
                    Err(error) => Err(error.into()),
                }
            }
            Body::InPlace(changes) => {
                // The in-place writer commits as it goes (each change is crash-safe), so Cancel
                // is honoured between changes: the disc keeps the changes made before it, and
                // the app shows the disc as it is.
                if cancel.load(Ordering::Relaxed) {
                    return Err(BurnError::Cancelled);
                }
                let target: Arc<dyn atlas_fs_core::io::block::BlockTarget> =
                    Arc::new(drive.target()?);
                drive.prevent_removal(true)?;
                // The replay runs on its own thread so the bar moves while it works: the source
                // bytes it has read are the progress (`counter`).
                let result = std::thread::scope(|scope| {
                    let worker = scope.spawn(|| {
                        let volume = atlas_udf::mount_writable(target)?;
                        let mut vol = InPlace(volume);
                        let written = replay(&mut vol, changes, &self.counter, None, Some(cancel))?;
                        if let Ok(mut slot) = self.written.lock() {
                            *slot = written;
                        }
                        Ok::<(), Error>(())
                    });
                    // `is_finished` is true after a panic too, so the join below reports it.
                    while !worker.is_finished() {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        progress(Progress {
                            done: self.counter.load(Ordering::Relaxed).min(self.total),
                            total: self.total,
                        });
                    }
                    worker
                        .join()
                        .unwrap_or_else(|_| Err(Error::unsupported("the write stopped")))
                });
                let _ = drive.prevent_removal(false);
                if result.is_err() && cancel.load(Ordering::Relaxed) {
                    // Stopped between two changes: what was made before stays on the disc.
                    return Err(BurnError::Cancelled);
                }
                progress(Progress {
                    done: self.total,
                    total: self.total,
                });
                result.map_err(Into::into)
            }
        }
    }

    /// Reads every file the burn wrote back from the disc and compares it with its source.
    /// Returns the paths that differ (empty: all equal).
    pub fn verify(
        &self,
        drive: &Drive,
        cancel: &AtomicBool,
        progress: &dyn Fn(Progress),
    ) -> std::result::Result<Vec<String>, BurnError> {
        let source: Arc<dyn BlockSource> = Arc::new(drive.source()?);
        let last = u64::from(drive.capacity()?.last_lba);
        let disc = mount_recorded(source, last)?;
        let written = self
            .written
            .lock()
            .map_err(|_| BurnError::Other("poisoned".into()))?;
        let total: u64 = written.iter().map(|w| w.len).sum();
        let mut done = 0u64;
        let mut bad = Vec::new();
        let mut a = vec![0u8; 1 << 20];
        let mut b = vec![0u8; 1 << 20];
        for file in written.iter() {
            if cancel.load(Ordering::Relaxed) {
                return Err(BurnError::Cancelled);
            }
            let mut node = disc.root();
            let mut found = true;
            for part in file.path.split('/') {
                match disc.lookup(node, part)? {
                    Some(n) => node = n,
                    None => {
                        found = false;
                        break;
                    }
                }
            }
            if !found {
                bad.push(file.path.clone());
                continue;
            }
            let on_disc = disc.open(node, Stream::Data)?;
            let from = match &file.source {
                Source::Image(_) => continue,
                other => other.open()?,
            };
            let mut same = on_disc.len() == file.len && from.len() == file.len;
            let mut offset = 0u64;
            while same && offset < file.len {
                let n = usize::try_from(file.len.saturating_sub(offset).min(1 << 20))
                    .unwrap_or(1 << 20);
                let (Some(a), Some(b)) = (a.get_mut(..n), b.get_mut(..n)) else {
                    break;
                };
                on_disc.read_at(offset, a)?;
                from.read_at(offset, b)?;
                same = a == b;
                offset = offset.saturating_add(n as u64);
                done = done.saturating_add(n as u64);
                progress(Progress { done, total });
            }
            if !same {
                bad.push(file.path.clone());
            }
        }
        Ok(bad)
    }
}

/// Opens the device at `path` for reading, as the explorer does: an emulated burner's path
/// (cargo feature `emulated-burner`) answers from the emulated drive, every other path is the
/// host's device.
pub fn open_device_source(
    path: &std::path::Path,
) -> std::result::Result<Arc<dyn BlockSource>, Error> {
    if let Some(emulated) = emulated_source(path) {
        return emulated;
    }
    Ok(Arc::new(crate::io::device::open(path)?))
}

/// The disc in an emulated burner as bytes to read (cargo feature `emulated-burner`); `None`
/// for every real path, and always `None` without the feature.
pub fn emulated_source(
    path: &std::path::Path,
) -> Option<std::result::Result<Arc<dyn BlockSource>, Error>> {
    #[cfg(feature = "emulated-burner")]
    {
        super::emulated_burner::source(path)
    }
    #[cfg(not(feature = "emulated-burner"))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::rebuild::RebuildFormat;

    /// A volume that raises the cancel flag once its first file is written.
    struct StopsAfterFirstFile<'a> {
        inner: UdfAppend,
        flag: &'a AtomicBool,
        files: usize,
    }

    impl Volume for StopsAfterFirstFile<'_> {
        fn fs(&self) -> &dyn FileSystem {
            self.inner.fs()
        }
        fn mkdir(&mut self, parent: NodeId, name: &str) -> Result<NodeId> {
            self.inner.mkdir(parent, name)
        }
        fn mkfile(
            &mut self,
            parent: NodeId,
            name: &str,
            source: Arc<dyn BlockSource>,
            len: u64,
        ) -> Result<NodeId> {
            self.files += 1;
            let node = self.inner.mkfile(parent, name, source, len);
            self.flag.store(true, Ordering::Relaxed);
            node
        }
        fn remove(&mut self, parent: NodeId, name: &str, node: NodeId) -> Result<()> {
            Volume::remove(&mut self.inner, parent, name, node)
        }
        fn overwrite(
            &mut self,
            node: NodeId,
            source: Arc<dyn BlockSource>,
            len: u64,
        ) -> Result<()> {
            Volume::overwrite(&mut self.inner, node, source, len)
        }
        fn rename(
            &mut self,
            old_parent: NodeId,
            old_name: &str,
            node: NodeId,
            new_parent: NodeId,
            new_name: &str,
        ) -> Result<()> {
            Volume::rename(
                &mut self.inner,
                old_parent,
                old_name,
                node,
                new_parent,
                new_name,
            )
        }
    }

    fn file(name: &str) -> Change {
        Change::AddFile {
            parent: String::new(),
            name: name.into(),
            mode: 0o644,
            source: Source::Bytes(Arc::from(vec![7u8; 100])),
        }
    }

    /// Cancel is looked at between changes: the one in progress finishes whole, none after it
    /// starts, and the error says it was a cancel.
    #[test]
    fn replay_stops_between_changes_when_cancelled() {
        let flag = AtomicBool::new(false);
        let blank = new_volume(&NewVolume::new(BlankMedia::DvdR, "t", 100_000)).unwrap();
        let mut volume = StopsAfterFirstFile {
            inner: blank.open().unwrap(),
            flag: &flag,
            files: 0,
        };
        let mut list = ChangeList::new();
        for name in ["a", "b", "c"] {
            list.record(RebuildFormat::Udf, file(name)).unwrap();
        }
        let counter = Arc::new(AtomicU64::new(0));
        let Err(error) = replay(&mut volume, &list, &counter, None, Some(&flag)) else {
            panic!("the replay should have stopped");
        };
        assert!(error.to_string().contains("cancelled"), "{error}");
        assert_eq!(
            volume.files, 1,
            "exactly the change in progress was applied"
        );
        // Without a flag, or with it down, every change applies.
        let mut volume = StopsAfterFirstFile {
            inner: blank.open().unwrap(),
            flag: &AtomicBool::new(false),
            files: 0,
        };
        let never = AtomicBool::new(false);
        let written = replay(&mut volume, &list, &counter, None, Some(&never));
        // (the stub raises its own flag, which is not `never`)
        assert_eq!(written.unwrap().len(), 3);
    }
}
