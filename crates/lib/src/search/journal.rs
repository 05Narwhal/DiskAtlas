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

//! The change log that follows the base of a saved index (Y6 IX3), so that a save writes what
//! changed and not the whole index.
//!
//! A saved file is the base ([`persist`](crate::search::persist)) followed by zero or more
//! records. Each record holds the edits that take one state of the index to the next; loading
//! is the base with every record applied. [`Journal::push`] makes a record from two indexes and
//! [`Journal::append_to`] writes the records made so far to the end of the file.
//!
//! # Handles
//!
//! A record names an entry by a number that never changes: entry `i` of the base is handle `i`,
//! and the `k`th entry any record inserts is handle `n + k`, `n` being the base's entry count.
//! Entry numbers of the index itself move with every insert and are never written.
//!
//! # Record
//!
//! All little-endian. The 32-byte header:
//!
//! | offset | bytes | field |
//! |-------:|------:|-------|
//! | 0      | 4     | marker `"DALR"` |
//! | 4      | 4     | sequence number, 0 for the first record |
//! | 8      | 4     | `body_len` |
//! | 12     | 4     | entries of the index after this record, the root included |
//! | 16     | 8     | summary `skipped` after this record |
//! | 24     | 8     | check: FNV-1a of the previous record's check (the base's `generation` for the first), bytes 0..24 and the body |
//!
//! The body is a list of operations. `facts` is `size` u64, `modified` i64, `rsize` u32 and
//! `flags` u16.
//!
//! | tag | operation | fields |
//! |----:|-----------|--------|
//! | 1   | delete an entry and everything in it | handle u32 |
//! | 2   | change an entry, name and kind unchanged | handle u32, facts |
//! | 3   | insert an entry | parent u32, after u32 (`u32::MAX`: first), facts, name length u16, name |
//!
//! `after` is a sibling; order among siblings is kept as far as the writer's kept entries keep
//! theirs, and nothing depends on it. Node ids are not logged: an index with a log holds
//! scan-local ids (`FIRST_SCAN_ID` and up), which mean nothing outside one scan, and loading
//! gives inserted entries fresh ones.
//!
//! # A hostile or cut file
//!
//! The first record that is incomplete, out of sequence or fails its check ends the log: that is
//! what a write cut short leaves, and the state up to there is the loaded index. A record whose
//! check holds but whose operations do not make sense is `Corrupt`, and so is a result that
//! breaks any rule a base has to keep.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use crate::error::{CorruptKind, Corruption, Error, IoContext, Location, Result};
use crate::fs::ScanSummary;
use crate::fs::native::FIRST_SCAN_ID;
use crate::search::index::{ArraysToken, Index, IndexFlags, IndexParts, MAX_ENTRIES};
use crate::search::persist::STRUCTURE;

/// The first bytes of a record.
const MARKER: [u8; 4] = *b"DALR";
/// Bytes of a record header.
const RECORD_HEADER: usize = 32;
/// Bytes of the header that the check covers: all but the check itself.
const CHECKED_HEADER: usize = 24;
const DELETE: u8 = 1;
const SET: u8 = 2;
const INSERT: u8 = 3;
/// No handle: "first child" as `after`, the end of a chain.
const NONE: u32 = u32::MAX;
/// A log shorter than this is never worth merging into a new base.
const MERGE_FLOOR: u64 = 4 * 1024 * 1024;
/// A log longer than the base divided by this is.
const MERGE_SHARE: u64 = 4;

/// What one entry is, apart from its name and place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Facts {
    size: u64,
    modified: i64,
    rsize: u32,
    flags: u16,
}

impl Facts {
    /// Those of entry `i`, `None` out of range.
    fn of(index: &Index, i: u32) -> Option<Self> {
        let i = i as usize;
        Some(Self {
            size: *index.sizes().get(i)?,
            modified: *index.modified_times().get(i)?,
            rsize: *index.rsizes().get(i)?,
            flags: *index.flag_words().get(i)?,
        })
    }

    /// Those of entry `i` of a base not yet made into an [`Index`].
    fn in_parts(parts: &IndexParts, i: u32) -> Option<Self> {
        let i = i as usize;
        Some(Self {
            size: *parts.size.get(i)?,
            modified: *parts.modified.get(i)?,
            rsize: *parts.rsize.get(i)?,
            flags: *parts.flags.get(i)?,
        })
    }

    fn write(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.size.to_le_bytes());
        out.extend_from_slice(&self.modified.to_le_bytes());
        out.extend_from_slice(&self.rsize.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
    }
}

/// Entry number to handle, as runs of consecutive handles: an index of millions with a few
/// thousand changes needs a few thousand runs, not millions of numbers.
#[derive(Debug, Clone, Default)]
pub(crate) struct Handles {
    /// `(first entry, its handle)`, entries ascending; a run ends where the next starts.
    runs: Vec<(u32, u32)>,
    len: u32,
}

impl Handles {
    /// Every entry of a base of `n` is its own handle.
    fn identity(n: u32) -> Self {
        Self {
            runs: vec![(0, 0)],
            len: n,
        }
    }

    /// The handle of the next entry.
    fn push(&mut self, handle: u32) {
        let follows = self.runs.last().is_some_and(|&(at, first)| {
            first.checked_add(self.len.saturating_sub(at)) == Some(handle)
        });
        if !follows {
            self.runs.push((self.len, handle));
        }
        self.len = self.len.saturating_add(1);
    }

    fn get(&self, entry: u32) -> Option<u32> {
        if entry >= self.len {
            return None;
        }
        let run = self.runs.partition_point(|&(at, _)| at <= entry);
        let &(at, first) = self.runs.get(run.checked_sub(1)?)?;
        first.checked_add(entry.checked_sub(at)?)
    }
}

/// What a saved file holds, for adding records to it. Made by
/// [`save_journaled`](crate::search::persist::save_journaled) and
/// [`load_journaled`](crate::search::persist::load_journaled).
///
/// It describes one index at a time: [`push`](Self::push) moves it from that index to a newer
/// one and refuses any other. Records are kept in memory until [`append_to`](Self::append_to).
/// Every error means the same to a caller: save a new base instead.
#[derive(Debug)]
pub struct Journal {
    identity: [u8; 16],
    change: [u8; 16],
    base_len: u64,
    /// The bytes of the file that are good: the base and the records on disk.
    written: u64,
    /// Where the file holds `tail_check`, to tell it from a file another writer replaced.
    tail_at: u64,
    tail_check: u64,
    /// The check the next record continues from.
    chain: u64,
    seq: u32,
    pending: Vec<u8>,
    /// Where the last pending record starts in `pending`.
    pending_tail: usize,
    current: ArraysToken,
    handles: Handles,
    /// The handle the next insert gets.
    next: u32,
    skipped: u64,
}

/// Where a journal starts: what [`persist`](crate::search::persist) knows after writing or
/// reading a file.
pub(crate) struct Start {
    pub(crate) base_len: u64,
    pub(crate) written: u64,
    pub(crate) tail_at: u64,
    pub(crate) tail_check: u64,
    pub(crate) seq: u32,
    pub(crate) handles: Handles,
    pub(crate) next: u32,
}

impl Start {
    /// A base just written or read, with no record after it.
    pub(crate) fn base(entries: u32, base_len: u64, generation_at: u64, generation: u64) -> Self {
        Self {
            base_len,
            written: base_len,
            tail_at: generation_at,
            tail_check: generation,
            seq: 0,
            handles: Handles::identity(entries),
            next: entries,
        }
    }
}

impl Journal {
    /// The journal of `index`, which is what the file at `start` loads as. `None` for an index
    /// with no identity.
    pub(crate) fn new(index: &Index, start: Start) -> Option<Self> {
        let identity = index.identity()?;
        Some(Self {
            identity: identity.id,
            change: identity.change,
            base_len: start.base_len,
            written: start.written,
            tail_at: start.tail_at,
            tail_check: start.tail_check,
            chain: start.tail_check,
            seq: start.seq,
            pending: Vec::new(),
            pending_tail: 0,
            current: index.token(),
            handles: start.handles,
            next: start.next,
            skipped: index.summary().skipped,
        })
    }

    /// True when this journal describes `index`: [`push`](Self::push) takes it as `old`, and a
    /// new base of it would leave a journal that goes on from the same state.
    pub fn describes(&self, index: &Index) -> bool {
        self.current.is(index)
    }

    /// Adds the record that takes `old`, the index this journal describes, to `new`. Nothing
    /// is written; a `new` that differs in nothing adds no record.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when `old` is not that index, `new` is of another volume, `new`
    /// holds real node ids (only scan-local ids can go unlogged), or a limit of the format is
    /// passed. The journal is then unchanged.
    pub fn push(&mut self, old: &Index, new: &Index) -> Result<()> {
        if !self.current.is(old) {
            return Err(Error::unsupported(
                "a change log for another state of the search index",
            ));
        }
        let same_volume = new
            .identity()
            .is_some_and(|id| id.id == self.identity && id.change == self.change);
        if !same_volume || new.view_root() != 0 {
            return Err(Error::unsupported(
                "a change log across volumes or for a view",
            ));
        }
        let Some(diff) = diff(old, new, &self.handles, self.next) else {
            return Err(Error::unsupported(
                "these changes do not fit a search index change log",
            ));
        };
        let skipped = new.summary().skipped;
        if !diff.body.is_empty() || skipped != self.skipped {
            let (Ok(body_len), Some(seq)) =
                (u32::try_from(diff.body.len()), self.seq.checked_add(1))
            else {
                return Err(Error::unsupported("too long a search index change log"));
            };
            let mut header = [0u8; CHECKED_HEADER];
            let fields = MARKER
                .into_iter()
                .chain(self.seq.to_le_bytes())
                .chain(body_len.to_le_bytes())
                .chain(new.len().to_le_bytes())
                .chain(skipped.to_le_bytes());
            for (slot, byte) in header.iter_mut().zip(fields) {
                *slot = byte;
            }
            let chain = check(self.chain, &header, &diff.body);
            self.pending_tail = self.pending.len();
            self.pending.extend_from_slice(&header);
            self.pending.extend_from_slice(&chain.to_le_bytes());
            self.pending.extend_from_slice(&diff.body);
            self.chain = chain;
            self.seq = seq;
            self.skipped = skipped;
        }
        self.current = new.token();
        self.handles = diff.handles;
        self.next = diff.next;
        Ok(())
    }

    /// Writes the pending records to the end of `file`, opened for reading and writing. What a
    /// cut write left behind the last good record is dropped first. Cut anywhere, the file
    /// still loads. Does nothing when nothing is pending.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the file is not the one this journal describes (shorter, or
    /// replaced); `Error::Io` when reading or writing fails, with the records still pending.
    /// One journal writes to one file at a time: the caller keeps appends in turn.
    pub fn append_to(&mut self, file: &mut std::fs::File) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let replaced = || Error::unsupported("the saved search index was replaced");
        let len = file.metadata().map_err(append_error)?.len();
        if len < self.written {
            return Err(replaced());
        }
        let mut found = [0u8; 8];
        file.seek(SeekFrom::Start(self.tail_at))
            .and_then(|_| file.read_exact(&mut found))
            .map_err(append_error)?;
        if u64::from_le_bytes(found) != self.tail_check {
            return Err(replaced());
        }
        file.set_len(self.written)
            .and_then(|()| file.seek(SeekFrom::Start(self.written)))
            .and_then(|_| file.write_all(&self.pending))
            .and_then(|()| file.flush())
            .map_err(append_error)?;
        let tail = self.pending_tail.saturating_add(CHECKED_HEADER);
        self.tail_at = offset(self.written, tail);
        self.tail_check = self.chain;
        self.written = offset(self.written, self.pending.len());
        self.pending = Vec::new();
        self.pending_tail = 0;
        Ok(())
    }

    /// Bytes of records not written yet.
    pub fn pending_len(&self) -> u64 {
        offset(0, self.pending.len())
    }

    /// True when the log has grown to where a new base is worth its write: longer than a
    /// quarter of the base, and never below 4 MiB.
    pub fn wants_merge(&self) -> bool {
        let log = self
            .written
            .saturating_sub(self.base_len)
            .saturating_add(self.pending_len());
        log > MERGE_FLOOR.max(self.base_len.checked_div(MERGE_SHARE).unwrap_or(0))
    }
}

/// The file offset `at` bytes past `from`.
fn offset(from: u64, at: usize) -> u64 {
    from.saturating_add(u64::try_from(at).unwrap_or(u64::MAX))
}

fn append_error(source: std::io::Error) -> Error {
    Error::io(
        IoContext::Path {
            op: "appending to the saved search index",
            path: PathBuf::new(),
        },
        source,
    )
}

/// FNV-1a over the previous check, the header and the body. It catches a torn or damaged
/// record, not a forged one: every field is validated anyway.
fn check(previous: u64, header: &[u8], body: &[u8]) -> u64 {
    previous
        .to_le_bytes()
        .iter()
        .chain(header)
        .chain(body)
        .fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

// ---- Writing: the difference of two indexes ----

struct Diff {
    body: Vec<u8>,
    handles: Handles,
    next: u32,
}

/// A folder of the new index whose entries are being read.
struct Open<'a> {
    /// Its entry in the new index.
    new: u32,
    handle: u32,
    /// The folder of the old index it is, `NONE` for an inserted one.
    old: u32,
    /// The next old child not passed yet.
    cursor: u32,
    /// The handle of the last child seen, for an insert's `after`.
    last: u32,
    /// The old children by name, made at the first child that is not at `cursor`.
    by_name: Option<HashMap<&'a str, Vec<u32>>>,
}

impl<'a> Open<'a> {
    fn new(new: u32, handle: u32, old: u32) -> Self {
        Self {
            new,
            handle,
            old,
            cursor: old.saturating_add(1),
            last: NONE,
            by_name: None,
        }
    }

    /// The old child that the new child `name` of `kind` is, marked as used.
    fn take(
        &mut self,
        old: &'a Index,
        ends: &[u32],
        used: &mut [bool],
        name: &str,
        kind: u16,
    ) -> Option<u32> {
        if self.old == NONE {
            return None;
        }
        let stop = *ends.get(self.old as usize)?;
        let fits = |i: u32| {
            old.flags(i)
                .is_some_and(|f| f.bits() & IndexFlags::KIND_MASK == kind)
                && old.name(i) == name
        };
        let after = |i: u32| ends.get(i as usize).copied().unwrap_or(stop);
        while self.cursor < stop && used.get(self.cursor as usize) == Some(&true) {
            self.cursor = after(self.cursor);
        }
        let found = if self.cursor < stop && fits(self.cursor) {
            self.cursor
        } else {
            let first = self.old.saturating_add(1);
            let by_name = self.by_name.get_or_insert_with(|| {
                let mut map: HashMap<&str, Vec<u32>> = HashMap::new();
                for child in children(ends, first, stop) {
                    map.entry(old.name(child)).or_default().push(child);
                }
                // Latest first, so that taking the earliest is cheap: many entries can
                // share a name (lossy UTF-8), and each is taken once.
                map.values_mut().for_each(|same| same.reverse());
                map
            });
            let same = by_name.get_mut(name)?;
            while same
                .last()
                .is_some_and(|&i| used.get(i as usize) != Some(&false))
            {
                same.pop();
            }
            let at = same
                .iter()
                .rposition(|&i| used.get(i as usize) == Some(&false) && fits(i))?;
            same.remove(at)
        };
        *used.get_mut(found as usize)? = true;
        if found >= self.cursor {
            self.cursor = after(found);
        }
        Some(found)
    }

    /// Deletes the old children no new child was.
    fn close(
        &self,
        ends: &[u32],
        used: &[bool],
        handles: &Handles,
        body: &mut Vec<u8>,
    ) -> Option<()> {
        if self.old == NONE {
            return Some(());
        }
        let stop = *ends.get(self.old as usize)?;
        for child in children(ends, self.old.saturating_add(1), stop) {
            if used.get(child as usize) == Some(&false) {
                body.push(DELETE);
                body.extend_from_slice(&handles.get(child)?.to_le_bytes());
            }
        }
        Some(())
    }
}

/// The entries `first`, its next sibling and so on, before `stop`.
fn children(ends: &[u32], first: u32, stop: u32) -> impl Iterator<Item = u32> + '_ {
    let mut at = first;
    std::iter::from_fn(move || {
        if at >= stop {
            return None;
        }
        let child = at;
        at = ends
            .get(at as usize)
            .copied()
            .filter(|&end| end > child)
            .unwrap_or(stop);
        Some(child)
    })
}

/// One past the last entry of every entry's subtree.
fn subtree_ends(parent: &[u32]) -> Vec<u32> {
    let n = u32::try_from(parent.len()).unwrap_or(u32::MAX);
    let mut ends: Vec<u32> = (1..=n).collect();
    for i in (1..parent.len()).rev() {
        let end = ends.get(i).copied().unwrap_or(0);
        if let Some(&p) = parent.get(i)
            && let Some(of_parent) = ends.get_mut(p as usize)
        {
            *of_parent = (*of_parent).max(end);
        }
    }
    ends
}

/// The operations that take `old`, with `handles`, to `new`, and the handles of `new`. `None`
/// when they cannot be logged: real node ids, a name over 64 KiB, or too many handles.
fn diff(old: &Index, new: &Index, handles: &Handles, mut next: u32) -> Option<Diff> {
    if new.nodes().iter().skip(1).any(|&n| n < FIRST_SCAN_ID.0) || old.name(0) != new.name(0) {
        return None;
    }
    let ends = subtree_ends(old.parents());
    let mut used = vec![false; old.len() as usize];
    let mut body = Vec::new();
    let mut of_new = Handles::default();

    let root = handles.get(0)?;
    let facts = Facts::of(new, 0)?;
    if Facts::of(old, 0)? != facts {
        body.push(SET);
        body.extend_from_slice(&root.to_le_bytes());
        facts.write(&mut body);
    }
    of_new.push(root);
    let mut stack = vec![Open::new(0, root, 0)];
    for j in 1..new.len() {
        let parent = new.parent(j)?;
        while stack.last().is_some_and(|open| open.new != parent) {
            stack.pop()?.close(&ends, &used, handles, &mut body)?;
        }
        let open = stack.last_mut()?;
        let name = new.name(j);
        let facts = Facts::of(new, j)?;
        let kind = facts.flags & IndexFlags::KIND_MASK;
        let found = open.take(old, &ends, &mut used, name, kind);
        let handle = match found {
            Some(i) => {
                let handle = handles.get(i)?;
                if Facts::of(old, i)? != facts {
                    body.push(SET);
                    body.extend_from_slice(&handle.to_le_bytes());
                    facts.write(&mut body);
                }
                handle
            }
            None => {
                let handle = next;
                next = next.checked_add(1).filter(|&n| n <= MAX_ENTRIES)?;
                body.push(INSERT);
                body.extend_from_slice(&open.handle.to_le_bytes());
                body.extend_from_slice(&open.last.to_le_bytes());
                facts.write(&mut body);
                body.extend_from_slice(&u16::try_from(name.len()).ok()?.to_le_bytes());
                body.extend_from_slice(name.as_bytes());
                handle
            }
        };
        of_new.push(handle);
        open.last = handle;
        if IndexFlags::from_bits(facts.flags).is_folder() {
            stack.push(Open::new(j, handle, found.unwrap_or(NONE)));
        }
    }
    while let Some(open) = stack.pop() {
        open.close(&ends, &used, handles, &mut body)?;
    }
    Some(Diff {
        body,
        handles: of_new,
        next,
    })
}

// ---- Reading: the base with the log applied ----

/// Marks on a base entry, so that the maps are only asked about entries the log named.
const DELETED: u8 = 1;
const CHANGED: u8 = 2;
const HAS_FIRST: u8 = 4;
const HAS_AFTER: u8 = 8;

/// An entry the log inserted.
struct Inserted {
    parent: u32,
    facts: Facts,
    /// Its bytes in [`Edits::names`].
    name: (u32, u32),
    /// The next insert at the same place.
    next: u32,
    /// The first insert at the front of this folder.
    first: u32,
}

/// The edits of the records read so far, over a base of `n` entries.
struct Edits<'a> {
    base: &'a IndexParts,
    n: u32,
    marks: Vec<u8>,
    changed: HashMap<u32, Facts>,
    first: HashMap<u32, u32>,
    after: HashMap<u32, u32>,
    inserted: Vec<Inserted>,
    /// Inserted entries that were deleted again.
    gone: HashSet<u32>,
    names: String,
}

impl<'a> Edits<'a> {
    fn new(base: &'a IndexParts) -> Self {
        let n = u32::try_from(base.parent.len()).unwrap_or(MAX_ENTRIES);
        Self {
            base,
            n,
            marks: vec![0; base.parent.len()],
            changed: HashMap::new(),
            first: HashMap::new(),
            after: HashMap::new(),
            inserted: Vec::new(),
            gone: HashSet::new(),
            names: String::new(),
        }
    }

    fn mark(&self, h: u32) -> u8 {
        self.marks.get(h as usize).copied().unwrap_or(0)
    }

    fn add_mark(&mut self, h: u32, mark: u8) {
        if let Some(slot) = self.marks.get_mut(h as usize) {
            *slot |= mark;
        }
    }

    fn inserted(&self, h: u32) -> Option<&Inserted> {
        self.inserted.get(h.checked_sub(self.n)? as usize)
    }

    fn inserted_mut(&mut self, h: u32) -> Option<&mut Inserted> {
        let k = h.checked_sub(self.n)?;
        self.inserted.get_mut(k as usize)
    }

    /// The handle the next insert gets; `None` when there is none left.
    fn next_handle(&self) -> Option<u32> {
        u32::try_from(self.inserted.len())
            .ok()
            .and_then(|k| self.n.checked_add(k))
    }

    /// True when `h` names an entry that no record deleted by name. (An entry inside a deleted
    /// folder still counts: nothing under one is ever written out.)
    fn alive(&self, h: u32) -> bool {
        if h < self.n {
            self.mark(h) & DELETED == 0
        } else {
            self.inserted(h).is_some() && !self.gone.contains(&h)
        }
    }

    fn facts(&self, h: u32) -> Option<Facts> {
        if h >= self.n {
            return self.inserted(h).map(|i| i.facts);
        }
        if self.mark(h) & CHANGED != 0 {
            return self.changed.get(&h).copied();
        }
        Facts::in_parts(self.base, h)
    }

    fn parent(&self, h: u32) -> Option<u32> {
        if h < self.n {
            self.base.parent.get(h as usize).copied()
        } else {
            self.inserted(h).map(|i| i.parent)
        }
    }

    fn delete(&mut self, h: u32) -> bool {
        if h == 0 || !self.alive(h) {
            return false;
        }
        if h < self.n {
            self.add_mark(h, DELETED);
        } else {
            self.gone.insert(h);
        }
        true
    }

    fn set(&mut self, h: u32, facts: Facts) -> bool {
        let same_kind = self
            .facts(h)
            .is_some_and(|old| (old.flags ^ facts.flags) & IndexFlags::KIND_MASK == 0);
        if !same_kind || !self.alive(h) {
            return false;
        }
        if h < self.n {
            self.changed.insert(h, facts);
            self.add_mark(h, CHANGED);
        } else if let Some(entry) = self.inserted_mut(h) {
            entry.facts = facts;
        }
        true
    }

    fn insert(&mut self, parent: u32, after: u32, facts: Facts, name: &str) -> bool {
        let folder = self
            .facts(parent)
            .is_some_and(|f| IndexFlags::from_bits(f.flags).is_folder());
        if !folder || !self.alive(parent) {
            return false;
        }
        // The root is its own parent, so it passes the sibling test in the root: refuse it.
        if after != NONE && (after == 0 || !self.alive(after) || self.parent(after) != Some(parent))
        {
            return false;
        }
        let Some(h) = self.next_handle().filter(|&h| h < MAX_ENTRIES) else {
            return false;
        };
        let (Ok(start), Some(end)) = (
            u32::try_from(self.names.len()),
            self.names
                .len()
                .checked_add(name.len())
                .and_then(|end| u32::try_from(end).ok()),
        ) else {
            return false;
        };
        if memchr::memchr(0, name.as_bytes()).is_some() {
            return false;
        }
        self.names.push_str(name);
        // The new entry goes to the head of its place: after a sibling, or first in the folder.
        let next = if after == NONE {
            if parent < self.n {
                self.add_mark(parent, HAS_FIRST);
                self.first.insert(parent, h)
            } else {
                self.inserted_mut(parent)
                    .map(|p| std::mem::replace(&mut p.first, h))
            }
        } else if after < self.n {
            self.add_mark(after, HAS_AFTER);
            self.after.insert(after, h)
        } else {
            self.inserted_mut(after)
                .map(|p| std::mem::replace(&mut p.next, h))
        };
        self.inserted.push(Inserted {
            parent,
            facts,
            name: (start, end),
            next: next.unwrap_or(NONE),
            first: NONE,
        });
        true
    }

    /// Applies the operations of one record body. `false` when one is malformed.
    fn apply(&mut self, mut body: &[u8]) -> bool {
        while let Some((&tag, rest)) = body.split_first() {
            body = rest;
            let applied = match tag {
                DELETE => take_u32(&mut body).is_some_and(|h| self.delete(h)),
                SET => match (take_u32(&mut body), take_facts(&mut body)) {
                    (Some(h), Some(facts)) => self.set(h, facts),
                    _ => false,
                },
                INSERT => self.apply_insert(&mut body).unwrap_or(false),
                _ => false,
            };
            if !applied {
                return false;
            }
        }
        true
    }

    fn apply_insert(&mut self, body: &mut &[u8]) -> Option<bool> {
        let parent = take_u32(body)?;
        let after = take_u32(body)?;
        let facts = take_facts(body)?;
        let len = u16::from_le_bytes(take(body)?);
        let (name, rest) = body.split_at_checked(usize::from(len))?;
        *body = rest;
        let name = std::str::from_utf8(name).ok()?;
        Some(self.insert(parent, after, facts, name))
    }
}

fn take<const N: usize>(from: &mut &[u8]) -> Option<[u8; N]> {
    let (head, rest) = from.split_first_chunk::<N>()?;
    *from = rest;
    Some(*head)
}

fn take_u32(from: &mut &[u8]) -> Option<u32> {
    take(from).map(u32::from_le_bytes)
}

fn take_facts(from: &mut &[u8]) -> Option<Facts> {
    Some(Facts {
        size: u64::from_le_bytes(take(from)?),
        modified: i64::from_le_bytes(take(from)?),
        rsize: u32::from_le_bytes(take(from)?),
        flags: u16::from_le_bytes(take(from)?),
    })
}

/// The arrays of the index being written out, one entry at a time.
struct Out {
    names: String,
    offsets: Vec<u32>,
    parent: Vec<u32>,
    node: Vec<u64>,
    size: Vec<u64>,
    modified: Vec<i64>,
    rsize: Vec<u32>,
    flags: Vec<u16>,
    handles: Handles,
}

impl Out {
    fn with_capacity(entries: usize, names: usize) -> Self {
        let mut offsets = Vec::with_capacity(entries.saturating_add(1));
        offsets.push(0);
        Self {
            names: String::with_capacity(names),
            offsets,
            parent: Vec::with_capacity(entries),
            node: Vec::with_capacity(entries),
            size: Vec::with_capacity(entries),
            modified: Vec::with_capacity(entries),
            rsize: Vec::with_capacity(entries),
            flags: Vec::with_capacity(entries),
            handles: Handles::default(),
        }
    }

    /// Appends an entry and returns its number; `None` past a limit of the index.
    fn push(
        &mut self,
        handle: u32,
        parent: u32,
        name: &str,
        node: u64,
        facts: Facts,
    ) -> Option<u32> {
        let at = u32::try_from(self.parent.len())
            .ok()
            .filter(|&at| at < MAX_ENTRIES)?;
        self.names.push_str(name);
        self.names.push('\0');
        self.offsets.push(u32::try_from(self.names.len()).ok()?);
        self.parent.push(parent);
        self.node.push(node);
        self.size.push(facts.size);
        self.modified.push(facts.modified);
        self.rsize.push(facts.rsize);
        self.flags.push(facts.flags);
        self.handles.push(handle);
        Some(at)
    }
}

impl Edits<'_> {
    /// Writes out the chain of inserts starting at `head`, and everything in them, under the
    /// entry `parent` of the output. `spare` is the node id of the first inserted entry.
    fn emit(&self, out: &mut Out, head: u32, parent: u32, spare: u64) -> Option<()> {
        // No recursion: a log can nest folders as deep as it likes.
        let mut todo = vec![(head, parent)];
        while let Some((h, parent)) = todo.pop() {
            if h == NONE {
                continue;
            }
            let entry = self.inserted(h)?;
            todo.push((entry.next, parent));
            if self.gone.contains(&h) {
                continue;
            }
            let name = self
                .names
                .get(entry.name.0 as usize..entry.name.1 as usize)?;
            let node = spare.checked_add(u64::from(h.checked_sub(self.n)?))?;
            let at = out.push(h, parent, name, node, entry.facts)?;
            todo.push((entry.first, at));
        }
        Some(())
    }

    /// The base with every edit applied, as arrays and the handle of each entry. `None` when
    /// a limit of the index is passed.
    fn finish(&self) -> Option<Out> {
        let base = self.base;
        // Fresh ids start above every scan id the base holds.
        let spare = base
            .node
            .iter()
            .copied()
            .filter(|&n| n >= FIRST_SCAN_ID.0)
            .max()
            .map_or(Some(FIRST_SCAN_ID.0), |n| n.checked_add(1))?;
        let entries = (self.n as usize).saturating_add(self.inserted.len());
        let names = base.names.len().saturating_add(self.names.len());
        let mut out = Out::with_capacity(entries, names);
        // The base entries on the way down to the current one: handle, number in the output
        // and whether it (or a folder above it) is deleted.
        let mut open: Vec<(u32, u32, bool)> = Vec::new();
        let head = |map: &HashMap<u32, u32>, h: u32| map.get(&h).copied().unwrap_or(NONE);
        for i in 0..=self.n {
            // Past the last entry everything closes.
            let parent = base.parent.get(i as usize).copied().filter(|_| i != 0);
            while i > 0 && open.last().is_some_and(|&(h, _, _)| Some(h) != parent) {
                let (closed, _, _) = open.pop()?;
                // Inserts after an entry go where its subtree ends, deleted or not, unless
                // the folder they are in is gone.
                if let Some(&(_, at, false)) = open.last()
                    && self.mark(closed) & HAS_AFTER != 0
                {
                    self.emit(&mut out, head(&self.after, closed), at, spare)?;
                }
            }
            if i == self.n {
                break;
            }
            let above = open.last().copied();
            // A base out of pre-order has no subtrees to apply a log to.
            if above.map(|(h, _, _)| h) != parent {
                return None;
            }
            let dead = above.is_some_and(|(_, _, dead)| dead) || self.mark(i) & DELETED != 0;
            let mut at = 0;
            if !dead {
                let parent = above.map_or(0, |(_, at, _)| at);
                let k = i as usize;
                let start = *base.offsets.get(k)? as usize;
                let end = (*base.offsets.get(k.checked_add(1)?)? as usize).checked_sub(1)?;
                let node = *base.node.get(k)?;
                at = out.push(i, parent, base.names.get(start..end)?, node, self.facts(i)?)?;
                if self.mark(i) & HAS_FIRST != 0 {
                    self.emit(&mut out, head(&self.first, i), at, spare)?;
                }
            }
            open.push((i, at, dead));
        }
        Some(out)
    }
}

/// What [`replay`] read.
pub(crate) struct Replayed {
    /// The new arrays, or `None` when no record was applied and the base stands.
    pub(crate) parts: Option<IndexParts>,
    /// Where the journal goes on from.
    pub(crate) start: Start,
}

/// Applies the records of `log`, the bytes after the base, to `base`. `start` is the base's own
/// start: it comes back moved past the records that were good.
///
/// # Errors
///
/// `Error::Corrupt` for a record whose check holds and whose operations do not.
pub(crate) fn replay(base: &IndexParts, log: &[u8], mut start: Start) -> Result<Replayed> {
    let base_len = start.base_len;
    let mut rest = log;
    let mut chain = start.tail_check;
    let mut seq = 0_u32;
    let mut used = 0_usize;
    let mut last = None;
    let mut edits: Option<Edits<'_>> = None;
    while let Some((header, body, stored)) = record(rest) {
        if header.seq != seq || !holds(check(chain, header.bytes, body), stored) {
            break;
        }
        let Some(next) = seq.checked_add(1) else {
            break;
        };
        let edits = edits.get_or_insert_with(|| Edits::new(base));
        if !edits.apply(body) {
            return Err(corrupt(offset(base_len, used), "change log operation"));
        }
        chain = stored;
        seq = next;
        let tail = used.saturating_add(CHECKED_HEADER);
        last = Some((header.entries, header.skipped, tail));
        let taken = RECORD_HEADER.saturating_add(body.len());
        used = used.saturating_add(taken);
        rest = rest.get(taken..).unwrap_or(&[]);
    }
    let (Some(edits), Some((entries, skipped, tail))) = (edits, last) else {
        return Ok(Replayed { parts: None, start });
    };
    let end = offset(base_len, used);
    let (Some(out), Some(next)) = (edits.finish(), edits.next_handle()) else {
        return Err(corrupt(end, "change log too large for an index"));
    };
    if u32::try_from(out.parent.len()) != Ok(entries) {
        return Err(corrupt(end, "entry count after the change log"));
    }
    start.tail_at = offset(base_len, tail);
    start.tail_check = chain;
    start.written = end;
    start.seq = seq;
    start.next = next;
    start.handles = out.handles;
    Ok(Replayed {
        parts: Some(IndexParts {
            names: out.names.into_boxed_str(),
            offsets: out.offsets.into_boxed_slice(),
            parent: out.parent.into_boxed_slice(),
            node: out.node.into_boxed_slice(),
            size: out.size.into_boxed_slice(),
            modified: out.modified.into_boxed_slice(),
            rsize: out.rsize.into_boxed_slice(),
            flags: out.flags.into_boxed_slice(),
            identity: base.identity,
            summary: ScanSummary {
                entries: u64::from(entries.saturating_sub(1)),
                skipped,
            },
        }),
        start,
    })
}

struct Header<'a> {
    bytes: &'a [u8],
    seq: u32,
    entries: u32,
    skipped: u64,
}

/// The record at the start of `from`: header, body and stored check. `None` when there is no
/// complete one.
fn record(from: &[u8]) -> Option<(Header<'_>, &[u8], u64)> {
    let (header, after) = from.split_at_checked(RECORD_HEADER)?;
    let (bytes, stored) = header.split_at_checked(CHECKED_HEADER)?;
    let mut fields = bytes;
    if take::<4>(&mut fields)? != MARKER {
        return None;
    }
    let seq = take_u32(&mut fields)?;
    let body_len = take_u32(&mut fields)?;
    let entries = take_u32(&mut fields)?;
    let skipped = u64::from_le_bytes(take(&mut fields)?);
    let body = after.get(..usize::try_from(body_len).ok()?)?;
    let stored = u64::from_le_bytes(*stored.first_chunk::<8>()?);
    Some((
        Header {
            bytes,
            seq,
            entries,
            skipped,
        },
        body,
        stored,
    ))
}

/// Whether a record's check holds. The fuzzer cannot make one that does, so under it any check
/// passes and it reaches the operations.
#[allow(unexpected_cfgs)] // `fuzzing` is set by cargo-fuzz; Cargo does not know of it.
fn holds(computed: u64, stored: u64) -> bool {
    cfg!(fuzzing) || computed == stored
}

fn corrupt(at: u64, what: &'static str) -> Error {
    Error::Corrupt(Corruption::new(
        STRUCTURE,
        Location::Byte(at),
        CorruptKind::Other(what),
    ))
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
