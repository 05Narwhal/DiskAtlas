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

//! Windows Imaging (WIM) files, read with `atlas-wim`. Every image is a folder (a file with a
//! single image shows its tree at the top); a file's content is one resource, decoded chunk by
//! chunk into the extraction cache.

use std::io::Write;
use std::sync::Arc;

use atlas_wim::{Data, Entry, Kind, Limits as WimLimits, Wim};

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::{Backend, Opened, ProgressFn, Rec, Shared};
use crate::error::{Error, Result};
use crate::fs::{NodeKind, Timestamp};
use crate::io::block::BlockSource;

struct WimBackend {
    wim: Wim,
    limits: WimLimits,
}

fn limits(shared: &Shared) -> WimLimits {
    WimLimits {
        max_entries: shared.opts.limits.max_entries,
        max_output: shared.opts.limits.min_total_declared.max(
            shared
                .source
                .len()
                .saturating_mul(shared.opts.limits.bomb_ratio),
        ),
        ..WimLimits::default()
    }
}

pub(crate) fn list(shared: &Shared) -> Result<Opened> {
    let limits = limits(shared);
    let wim = Wim::parse(&*shared.source, &limits)?;
    let mut builder = IndexBuilder::new(shared.opts.limits);
    let mut recs: Vec<Rec> = Vec::new();
    for e in wim.entries() {
        let kind = match e.kind {
            Kind::File => NodeKind::File,
            Kind::Dir => NodeKind::Directory,
            Kind::Symlink => NodeKind::Symlink,
        };
        let rec = match (kind, e.data) {
            (NodeKind::File, Data::Resource(r)) => push_rec(&mut recs, u64::from(r), e.size)?,
            // An empty file, or one whose data is in another part: opens as nothing or fails.
            (NodeKind::File, _) => push_rec(&mut recs, u64::MAX, e.size)?,
            _ => NO_REC,
        };
        add(&mut builder, e, kind, rec)?;
    }
    let index = builder.finish(shared.source.len())?;
    Ok(Opened {
        index,
        recs,
        backend: Box::new(WimBackend { wim, limits }),
    })
}

fn push_rec(recs: &mut Vec<Rec>, id: u64, size: u64) -> Result<u32> {
    let index = u32::try_from(recs.len()).map_err(|_| Error::unsupported("too many entries"))?;
    recs.push(Rec {
        id,
        size: Some(size),
        encrypted: false,
    });
    Ok(index)
}

fn add(builder: &mut IndexBuilder, e: &Entry, kind: NodeKind, rec: u32) -> Result<()> {
    builder.add(EntryInfo {
        path: &e.path,
        kind,
        size: (kind == NodeKind::File).then_some(e.size),
        modified: e.mtime.map(|s| Timestamp::from_unix(s, 0)),
        owner: None,
        link: e.link.clone(),
        rec,
    })?;
    Ok(())
}

/// Reports progress and stops when the callback says so.
struct Counting<'a> {
    inner: &'a mut dyn Write,
    done: u64,
    total: u64,
    progress: Option<ProgressFn>,
    cancelled: bool,
}

impl Write for Counting<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write_all(buf)?;
        self.done = self.done.saturating_add(buf.len() as u64);
        if let Some(p) = &self.progress
            && !p(self.done, Some(self.total))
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

impl Backend for WimBackend {
    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        let size = rec.size.unwrap_or(0);
        if rec.id == u64::MAX {
            return if size == 0 {
                Ok(Arc::new(crate::io::block::MemSource::new(Vec::new())))
            } else {
                Err(Error::unsupported(
                    "this file's data is in another part of the split image",
                ))
            };
        }
        let resource =
            u32::try_from(rec.id).map_err(|_| Error::unsupported("entry has no content"))?;
        shared.materialize(rec.id, Some(size), &mut |out| {
            let mut w = Counting {
                inner: out,
                done: 0,
                total: size,
                progress: shared.opts.progress.clone(),
                cancelled: false,
            };
            let result = self
                .wim
                .extract(&*shared.source, resource, &mut w, &self.limits);
            if w.cancelled {
                return Err(Error::Cancelled);
            }
            result.map(|_| ())
        })
    }
}
