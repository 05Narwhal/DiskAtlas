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

//! Split sets (`name.ext.001`, `.002`, ...): the volumes read as one archive, with no joined copy.

use std::path::Path;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::io::block::BlockSource;
use crate::io::file::FileSource;

/// The most volumes read as one set (the writer's limit).
const MAX_VOLUMES: u32 = 9999;

/// Volumes laid end to end.
struct Joined {
    /// Each volume with the offset it starts at.
    parts: Vec<(u64, Arc<dyn BlockSource>)>,
    total: u64,
}

impl BlockSource for Joined {
    fn len(&self) -> u64 {
        self.total
    }

    fn sector_size(&self) -> u32 {
        512
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        let end = offset.checked_add(len);
        if end.is_none_or(|e| e > self.total) {
            return Err(Error::OutOfBounds {
                offset,
                len,
                size: self.total,
            });
        }
        let mut pos = offset;
        let mut rest: &mut [u8] = buf;
        // The last volume that starts at or before `pos`.
        let mut i = self
            .parts
            .partition_point(|(start, _)| *start <= pos)
            .saturating_sub(1);
        while !rest.is_empty() {
            let Some((start, part)) = self.parts.get(i) else {
                break;
            };
            let inside = pos.saturating_sub(*start);
            let room = part.len().saturating_sub(inside);
            let take = usize::try_from(room).unwrap_or(usize::MAX).min(rest.len());
            i = i.saturating_add(1);
            if take == 0 {
                continue;
            }
            let (chunk, tail) = std::mem::take(&mut rest).split_at_mut(take);
            part.read_at(inside, chunk)?;
            rest = tail;
            pos = pos.saturating_add(take as u64);
        }
        Ok(())
    }
}

/// The volume number in a name like `a.7z.001`: the name without it and the number.
fn volume_of(name: &str) -> Option<(&str, u32)> {
    let (stem, digits) = name.rsplit_once('.')?;
    if digits.len() < 3 || !digits.bytes().all(|b| b.is_ascii_digit()) || stem.is_empty() {
        return None;
    }
    Some((stem, digits.parse().ok()?))
}

/// True when `path` is the first volume of a split set that has a second one next to it.
#[must_use]
pub fn is_split_first(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    matches!(volume_of(name), Some((_, 1))) && sibling(path, 2).is_some_and(|p| p.is_file())
}

fn sibling(first: &Path, n: u32) -> Option<std::path::PathBuf> {
    let name = first.file_name()?.to_str()?;
    let (stem, _) = volume_of(name)?;
    Some(first.with_file_name(format!("{stem}.{n:03}")))
}

/// Opens the set whose first volume is `first` as one source, reading on while the next
/// number exists. The archive's name is the first volume's name without the number.
///
/// # Errors
/// An unreadable volume, or more than 9999 volumes.
pub fn open_set(first: &Path) -> Result<Arc<dyn BlockSource>> {
    let mut parts: Vec<(u64, Arc<dyn BlockSource>)> = Vec::new();
    let mut total = 0u64;
    for n in 1..=MAX_VOLUMES + 1 {
        let Some(path) = sibling(first, n) else {
            return Err(Error::unsupported("not the first volume of a split set"));
        };
        if n > 1 && !path.is_file() {
            break;
        }
        if n > MAX_VOLUMES {
            return Err(Error::unsupported("a split set has too many volumes"));
        }
        let part: Arc<dyn BlockSource> = Arc::new(FileSource::open(&path)?);
        let len = part.len();
        parts.push((total, part));
        total = total
            .checked_add(len)
            .ok_or_else(|| Error::unsupported("a split set is too large"))?;
    }
    Ok(Arc::new(Joined { parts, total }))
}

/// The name a split set's archive goes by: `a.7z.001` is `a.7z`.
#[must_use]
pub fn set_name(first_name: &str) -> &str {
    volume_of(first_name).map_or(first_name, |(stem, _)| stem)
}
