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

use std::sync::Arc;

use atlas_archive::{Data, Entry, Kind, Limits as ArcLimits, ar, cab, cpio};

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::{ArchiveFormat, Backend, Opened, Rec, Shared};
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
    Missing,
}

struct MiscBackend {
    cab: Option<cab::Cab>,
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
    let (entries, cab) = match format {
        ArchiveFormat::Cpio => (cpio::list(src, &limits)?, None),
        ArchiveFormat::Ar => (ar::list(src, &limits)?, None),
        ArchiveFormat::Cab => {
            let c = cab::Cab::parse(src, &limits)?;
            (c.entries().to_vec(), Some(c))
        }
        _ => return Err(Error::unsupported("not a cpio, ar or CAB archive")),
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
        backend: Box::new(MiscBackend { cab, locs }),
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
                let whole = shared.materialize(u64::MAX - folder as u64, declared, &mut |out| {
                    cab.decode_folder(&*shared.source, folder, out, &limits)
                        .map(|_| ())
                })?;
                Ok(Arc::new(Slice::new(whole, offset, size)?))
            }
        }
    }
}
