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

//! A single compressed file (`.gz`, `.bz2`, `.xz`, `.zst`) as an archive of
//! one entry. Its size is unknown until it is read (the gzip ISIZE is only a
//! hint and wraps at 4 GiB, so it is not used), so it always goes through the
//! extraction cache.

use std::sync::Arc;

use super::index::{EntryInfo, IndexBuilder};
use super::stream::{Codec, Guard, Input, SourceReader, copy_all, decoder, from_io};
use super::{Backend, Opened, Rec, Shared};
use crate::error::{Error, Result};
use crate::fs::{NodeKind, Timestamp};
use crate::io::block::BlockSource;

struct SingleBackend {
    codec: Codec,
}

/// The name stored in a gzip header (FNAME), and its modification time.
fn gzip_header(head: &[u8]) -> (Option<String>, Option<Timestamp>) {
    if head.len() < 10 || head.first() != Some(&0x1f) || head.get(1) != Some(&0x8b) {
        return (None, None);
    }
    let flags = head.get(3).copied().unwrap_or(0);
    let mtime = head
        .get(4..8)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(u32::from_le_bytes)
        .filter(|&t| t != 0)
        .map(|t| Timestamp::from_unix(i64::from(t), 0));
    let mut pos = 10usize;
    if flags & 4 != 0 {
        let Some(len) = head
            .get(pos..pos.saturating_add(2))
            .and_then(|b| <[u8; 2]>::try_from(b).ok())
            .map(u16::from_le_bytes)
        else {
            return (None, mtime);
        };
        pos = pos.saturating_add(2).saturating_add(usize::from(len));
    }
    if flags & 8 == 0 {
        return (None, mtime);
    }
    let name = head.get(pos..).and_then(|rest| {
        let end = rest.iter().position(|&b| b == 0)?;
        rest.get(..end)
    });
    // Latin-1 per RFC 1952; lossy UTF-8 is what most tools show.
    let name = name
        .filter(|n| !n.is_empty() && n.len() <= 255)
        .map(|n| String::from_utf8_lossy(n).into_owned());
    (name, mtime)
}

/// The archive's file name without its last extension.
fn stem(name_hint: &str) -> String {
    let file = name_hint.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = match file.rfind('.') {
        Some(dot) if dot > 0 => file.get(..dot).unwrap_or(file),
        _ => file,
    };
    if stem.is_empty() {
        "file".into()
    } else {
        stem.into()
    }
}

pub(crate) fn list(
    shared: &Shared,
    codec: Option<Codec>,
    head: &[u8],
    name_hint: &str,
) -> Result<Opened> {
    let codec = codec.ok_or_else(|| Error::unsupported("not a single-file compression format"))?;
    let (stored, modified) = if codec == Codec::Gzip {
        gzip_header(head)
    } else {
        (None, None)
    };
    // The stored name is a path as far as the sanitizer is concerned; only
    // its last component counts.
    let name = stored
        .as_deref()
        .and_then(|n| n.rsplit(['/', '\\']).next())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .map_or_else(|| stem(name_hint), str::to_owned);
    let mut builder = IndexBuilder::new(shared.opts.limits);
    builder.add(EntryInfo {
        path: &name,
        kind: NodeKind::File,
        size: None,
        modified,
        owner: None,
        link: None,
        rec: 0,
    })?;
    let index = builder.finish(shared.source.len())?;
    Ok(Opened {
        index,
        recs: vec![Rec {
            id: 0,
            size: None,
            encrypted: false,
        }],
        backend: Box::new(SingleBackend { codec }),
    })
}

impl Backend for SingleBackend {
    fn open(&self, shared: &Shared, _rec: &Rec) -> Result<Arc<dyn BlockSource>> {
        let limits = shared.opts.limits;
        let progress = shared.opts.progress.clone();
        shared.materialize(0, None, &mut |out| {
            let reader = SourceReader::new(Arc::clone(&shared.source));
            let counter = reader.consumed();
            let dec = decoder(self.codec, reader, &limits).map_err(from_io)?;
            let mut guard = Guard::new(
                dec,
                Input::Counter(counter),
                None,
                limits,
                progress.clone(),
                None,
            );
            copy_all(&mut guard, out).map(|_| ())
        })
    }
}
