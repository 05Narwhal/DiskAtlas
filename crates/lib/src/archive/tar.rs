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

//! Tar reader on the `tar` crate. A plain tar lists by seeking from header to
//! header and serves entries as ranges of the archive. A compressed tar is
//! decompressed once, discarding data, to list it; reading an entry later
//! decompresses up to it again.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use super::index::{EntryInfo, IndexBuilder, NO_REC};
use super::stream::{Codec, Guard, Input, SourceReader, copy_all, decoder, from_io, skip};
use super::{Backend, Opened, Rec, Shared};
use crate::error::{CorruptKind, Corruption, Error, Location, Result};
use crate::fs::{NodeKind, Owner, Timestamp};
use crate::io::block::{BlockSource, Slice};

pub(crate) struct TarBackend {
    codec: Option<Codec>,
}

pub(crate) fn list(shared: &Shared, codec: Option<Codec>) -> Result<Opened> {
    let limits = shared.opts.limits;
    let mut builder = IndexBuilder::new(limits);
    let mut recs: Vec<Rec> = Vec::new();
    let reader = SourceReader::new(Arc::clone(&shared.source));
    match codec {
        None => {
            let mut archive = ::tar::Archive::new(reader);
            let entries = archive.entries_with_seek().map_err(from_io)?;
            walk(entries, &mut builder, &mut recs, true)?;
        }
        Some(codec) => {
            let counter = reader.consumed();
            let dec = decoder(codec, reader, &limits).map_err(from_io)?;
            let guard = Guard::new(
                dec,
                Input::Counter(counter),
                None,
                limits,
                shared.opts.progress.clone(),
                None,
            );
            let mut archive = ::tar::Archive::new(guard);
            let entries = archive.entries().map_err(from_io)?;
            walk(entries, &mut builder, &mut recs, false)?;
        }
    }
    let index = builder.finish(shared.source.len())?;
    Ok(Opened {
        index,
        recs,
        backend: Box::new(TarBackend { codec }),
    })
}

/// A path as a hard link names it and as the entry was stored: no leading `./` or `/`, no
/// trailing `/`.
fn link_key(path: &str) -> String {
    let mut p = path;
    while let Some(rest) = p.strip_prefix("./").or_else(|| p.strip_prefix('/')) {
        p = rest;
    }
    p.trim_end_matches('/').to_string()
}

fn walk<R: Read>(
    entries: ::tar::Entries<'_, R>,
    builder: &mut IndexBuilder,
    recs: &mut Vec<Rec>,
    plain: bool,
) -> Result<()> {
    let _ = plain;
    // The data of every regular file seen so far, by path: a hard link names an earlier entry.
    let mut files: HashMap<String, Rec> = HashMap::new();
    for entry in entries {
        let entry = entry.map_err(from_io)?;
        let ty = entry.header().entry_type();
        // A hard link is another name of an earlier file, with that file's content (its own
        // header has size 0). A target that is not in this archive (an incremental part) has
        // nothing to show: `Other`, not a symlink whose "target" would open as path text.
        let hard = if ty.is_hard_link() {
            entry
                .link_name_bytes()
                .and_then(|b| files.get(&link_key(&String::from_utf8_lossy(&b))).copied())
        } else {
            None
        };
        let kind = if ty.is_dir() {
            NodeKind::Directory
        } else if ty.is_symlink() {
            NodeKind::Symlink
        } else if hard.is_some() || ty.is_file() || ty.is_contiguous() {
            NodeKind::File
        } else {
            NodeKind::Other
        };
        let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let size = hard.and_then(|r| r.size).unwrap_or_else(|| entry.size());
        let link = (kind == NodeKind::Symlink)
            .then(|| entry.link_name_bytes())
            .flatten()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let header = entry.header();
        let modified = header
            .mtime()
            .ok()
            .map(|s| Timestamp::from_unix(i64::try_from(s).unwrap_or(i64::MAX), 0));
        let owner = header.mode().ok().map(|m| Owner {
            user: header
                .uid()
                .ok()
                .and_then(|u| u32::try_from(u).ok())
                .unwrap_or(0),
            group: header
                .gid()
                .ok()
                .and_then(|g| u32::try_from(g).ok())
                .unwrap_or(0),
            mode: u16::try_from(m & 0o7777).unwrap_or(0),
        });
        let rec = if kind == NodeKind::File {
            let index =
                u32::try_from(recs.len()).map_err(|_| Error::unsupported("too many entries"))?;
            let rec = hard.unwrap_or(Rec {
                id: entry.raw_file_position(),
                size: Some(size),
                encrypted: false,
            });
            recs.push(rec);
            files.insert(link_key(&path), rec);
            index
        } else {
            NO_REC
        };
        builder.add(EntryInfo {
            path: &path,
            kind,
            size: (kind == NodeKind::File).then_some(size),
            modified,
            owner,
            link,
            rec,
        })?;
    }
    Ok(())
}

impl Backend for TarBackend {
    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        let size = rec.size.unwrap_or(0);
        let Some(codec) = self.codec else {
            let slice = Slice::new(Arc::clone(&shared.source), rec.id, size)?;
            return Ok(Arc::new(slice));
        };
        let limits = shared.opts.limits;
        let progress = shared.opts.progress.clone();
        let total = rec.id.saturating_add(size);
        shared.materialize(rec.id, Some(size), &mut |out| {
            let reader = SourceReader::new(Arc::clone(&shared.source));
            let counter = reader.consumed();
            let dec = decoder(codec, reader, &limits).map_err(from_io)?;
            let mut guard = Guard::new(
                dec,
                Input::Counter(counter),
                None,
                limits,
                progress.clone(),
                Some(total),
            );
            skip(&mut guard, rec.id)?;
            let copied = copy_all(&mut (&mut guard).take(size), out)?;
            if copied == size {
                Ok(())
            } else {
                Err(Corruption::new(
                    "tar entry",
                    Location::Unspecified,
                    CorruptKind::Truncated {
                        needed: size,
                        available: copied,
                    },
                )
                .into())
            }
        })
    }
}
