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

//! cpio, ar, CAB (and later LHA and StuffIt): the readers of `atlas-archive`
//! behind the archive engine. Stored members are ranges of the archive; a CAB
//! folder is decoded once into the extraction cache and its files are ranges
//! of that.

use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};

use atlas_archive::{Data, Entry, Kind, Limits as ArcLimits, ar, cab, cpio, lha, sit};

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::{ArchiveFormat, Backend, Opened, ProgressFn, Rec, Shared};
use crate::error::{Error, Result};
use crate::fs::{NodeKind, Owner, Timestamp};
use crate::io::block::{BlockSource, Slice};

enum Loc {
    Stored {
        offset: u64,
        size: u64,
    },
    Folder {
        folder: usize,
        offset: u64,
        size: u64,
    },
    Member {
        index: usize,
        size: u64,
    },
    Missing,
}

struct MiscBackend {
    cab: Option<cab::Cab>,
    lha: Option<lha::Lha>,
    sit: Option<sit::Sit>,
    local: bool,
    /// The last CAB folder decoded: its files are opened one after another, and a
    /// folder small enough for memory is not kept by `materialize`.
    last: Mutex<Option<(usize, Arc<dyn BlockSource>)>>,
    locs: Vec<Loc>,
}

pub(crate) fn list(shared: &Shared, format: ArchiveFormat) -> Result<Opened> {
    let limits = ArcLimits {
        max_entries: shared.opts.limits.max_entries,
        max_output: shared.opts.limits.min_total_declared.max(
            shared
                .source
                .len()
                .saturating_mul(shared.opts.limits.bomb_ratio),
        ),
    };
    let src: &dyn BlockSource = &*shared.source;
    let (entries, cab, lha, sit) = match format {
        ArchiveFormat::Cpio => (cpio::list(src, &limits)?, None, None, None),
        ArchiveFormat::Ar => (ar::list(src, &limits)?, None, None, None),
        ArchiveFormat::Cab => {
            let c = cab::Cab::parse(src, &limits)?;
            (c.entries().to_vec(), Some(c), None, None)
        }
        ArchiveFormat::Lha => {
            let l = lha::Lha::parse(src, &limits)?;
            (l.entries().to_vec(), None, Some(l), None)
        }
        ArchiveFormat::Sit => {
            let s = sit::Sit::parse(src, &limits)?;
            (s.entries().to_vec(), None, None, Some(s))
        }
        _ => {
            return Err(Error::unsupported(
                "not a cpio, ar, CAB, LHA or StuffIt archive",
            ));
        }
    };
    let mut builder = IndexBuilder::new(shared.opts.limits);
    let mut recs: Vec<Rec> = Vec::new();
    let mut locs: Vec<Loc> = Vec::new();
    for e in &entries {
        let kind = match e.kind {
            Kind::File => NodeKind::File,
            Kind::Dir => NodeKind::Directory,
            Kind::Symlink => NodeKind::Symlink,
            Kind::Other => NodeKind::Other,
        };
        let rec = if kind == NodeKind::File {
            let loc = match e.data {
                Data::Stored { offset } => Loc::Stored {
                    offset,
                    size: e.size,
                },
                Data::Folder { folder, offset } => Loc::Folder {
                    folder: usize::try_from(folder).unwrap_or(usize::MAX),
                    offset,
                    size: e.size,
                },
                Data::Member { index } => Loc::Member {
                    index: usize::try_from(index).unwrap_or(usize::MAX),
                    size: e.size,
                },
                Data::None | Data::Missing => Loc::Missing,
            };
            let index =
                u32::try_from(recs.len()).map_err(|_| Error::unsupported("too many entries"))?;
            recs.push(Rec {
                id: u64::from(index),
                size: Some(e.size),
                encrypted: false,
            });
            locs.push(loc);
            index
        } else {
            NO_REC
        };
        add(&mut builder, e, kind, rec)?;
    }
    let index = builder.finish(shared.source.len())?;
    Ok(Opened {
        index,
        recs,
        backend: Box::new(MiscBackend {
            cab,
            lha,
            sit,
            local: entries.iter().any(|e| e.local_time),
            last: Mutex::new(None),
            locs,
        }),
    })
}

fn add(builder: &mut IndexBuilder, e: &Entry, kind: NodeKind, rec: u32) -> Result<()> {
    let owner = match (e.uid, e.gid, e.mode) {
        (Some(user), Some(group), Some(mode)) => Some(Owner {
            user,
            group,
            mode: u16::try_from(mode & 0o7777).unwrap_or(0),
        }),
        _ => None,
    };
    builder.add(EntryInfo {
        path: &e.path,
        kind,
        size: (kind == NodeKind::File).then_some(e.size),
        modified: e.mtime.map(|s| Timestamp::from_unix(s, 0)),
        owner,
        link: e.link.clone(),
        rec,
    })?;
    Ok(())
}

impl Backend for MiscBackend {
    fn local_times(&self) -> bool {
        self.local
    }

    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        let loc = usize::try_from(rec.id)
            .ok()
            .and_then(|i| self.locs.get(i))
            .ok_or_else(|| Error::unsupported("entry has no content"))?;
        match *loc {
            Loc::Stored { offset, size } => Ok(Arc::new(Slice::new(
                Arc::clone(&shared.source),
                offset,
                size,
            )?)),
            Loc::Member { index, size } => {
                let limits = ArcLimits {
                    max_entries: shared.opts.limits.max_entries,
                    max_output: size,
                };
                shared.materialize(index as u64, Some(size), &mut |out| {
                    counted(shared, Some(size), out, |w| match (&self.lha, &self.sit) {
                        (Some(lha), _) => lha.extract(&*shared.source, index, w),
                        (_, Some(sit)) => sit.extract(&*shared.source, index, w, &limits),
                        _ => Err(Error::unsupported("entry has no content")),
                    })
                })
            }
            Loc::Missing => Err(Error::unsupported(
                "this file continues in another cabinet of the set",
            )),
            Loc::Folder {
                folder,
                offset,
                size,
            } => {
                let cab = self
                    .cab
                    .as_ref()
                    .ok_or_else(|| Error::unsupported("entry has no content"))?;
                let declared = cab.folder_len(folder);
                let limits = ArcLimits {
                    max_entries: shared.opts.limits.max_entries,
                    max_output: shared.opts.limits.min_total_declared.max(
                        shared
                            .source
                            .len()
                            .saturating_mul(shared.opts.limits.bomb_ratio),
                    ),
                };
                // One cache entry per folder: its files are ranges of it.
                let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
                let whole = match &*last {
                    Some((f, src)) if *f == folder => Arc::clone(src),
                    _ => {
                        let src = shared.materialize(
                            u64::MAX.saturating_sub(folder as u64),
                            declared,
                            &mut |out| {
                                counted(shared, declared, out, |w| {
                                    cab.decode_folder(&*shared.source, folder, w, &limits)
                                        .map(|_| ())
                                })
                            },
                        )?;
                        *last = Some((folder, Arc::clone(&src)));
                        src
                    }
                };
                drop(last);
                Ok(Arc::new(Slice::new(whole, offset, size)?))
            }
        }
    }
}

/// Passes decoded bytes on, reports progress and stops when the callback says so.
struct Counting<'a> {
    inner: &'a mut dyn Write,
    done: u64,
    total: Option<u64>,
    progress: Option<ProgressFn>,
    cancelled: bool,
}

impl Write for Counting<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write_all(buf)?;
        self.done = self.done.saturating_add(buf.len() as u64);
        if let Some(p) = &self.progress
            && !p(self.done, self.total)
        {
            self.cancelled = true;
            return Err(std::io::Error::other("cancelled"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Runs `decode` on a counting writer over `out`; a stop asked for by the progress callback is `Cancelled`.
fn counted(
    shared: &Shared,
    total: Option<u64>,
    out: &mut dyn Write,
    decode: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    let mut w = Counting {
        inner: out,
        done: 0,
        total,
        progress: shared.opts.progress.clone(),
        cancelled: false,
    };
    let result = decode(&mut w);
    if w.cancelled {
        return Err(Error::Cancelled);
    }
    result
}
