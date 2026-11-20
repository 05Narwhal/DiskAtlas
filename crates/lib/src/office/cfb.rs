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

//! OLE2 compound file reader ([MS-CFB]), the container of Word 97, Excel 97 and PowerPoint 97
//! documents.
//!
//! Reads the header, the FAT (with its DIFAT chain), the directory, the mini FAT and the mini
//! stream, and hands out root-level streams by name. Every sector number and chain is validated
//! against the file length, and every chain walk is bounded by the number of sectors the file
//! can hold, so a cycle or an absurd count is an error, never a hang or a huge allocation.

use super::{OfficeError, Result};

const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const FREESECT: u32 = 0xFFFF_FFFF;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
/// Sector ids above this are markers (FAT, DIFAT, end of chain, free), not sectors.
const MAXREGSECT: u32 = 0xFFFF_FFFA;
const NOSTREAM: u32 = 0xFFFF_FFFF;
const HEADER_SIZE: usize = 512;
const DIR_ENTRY_SIZE: usize = 128;
const MINI_SECTOR_SIZE: usize = 64;
/// Streams below this size live in the mini stream.
const MINI_CUTOFF: u64 = 4096;
const TYPE_STREAM: u8 = 2;
const TYPE_ROOT: u8 = 5;

/// Most bytes [`Cfb::stream`] will return for one stream.
pub const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;

fn corrupt(why: &'static str) -> OfficeError {
    OfficeError::Corrupt {
        format: "OLE2",
        why,
    }
}

/// Little-endian `u16` at `off`, or `None` past the end.
pub(crate) fn le_u16(d: &[u8], off: usize) -> Option<u16> {
    let b = d.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes(b.try_into().ok()?))
}

/// Little-endian `u32` at `off`, or `None` past the end.
pub(crate) fn le_u32(d: &[u8], off: usize) -> Option<u32> {
    let b = d.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes(b.try_into().ok()?))
}

/// Little-endian `u64` at `off`, or `None` past the end.
pub(crate) fn le_u64(d: &[u8], off: usize) -> Option<u64> {
    let b = d.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes(b.try_into().ok()?))
}

struct Entry {
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

/// An open OLE2 compound file. Borrows the file bytes.
pub struct Cfb<'a> {
    data: &'a [u8],
    sector_size: usize,
    /// Sectors the file can hold after the header sector.
    sector_count: usize,
    fat: Vec<u32>,
    minifat: Vec<u32>,
    /// Sector chain of the mini stream (the root entry's data).
    mini_chain: Vec<u32>,
    mini_size: usize,
    entries: Vec<Entry>,
}

/// Follows a chain through `table`. Every id must be below `limit`; a chain longer than `limit`
/// must repeat a sector, so it is a cycle.
fn chain(table: &[u32], start: u32, limit: usize) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    let mut cur = start;
    while cur != ENDOFCHAIN {
        if cur > MAXREGSECT {
            return Err(corrupt("bad sector id in chain"));
        }
        let idx = usize::try_from(cur).map_err(|_| corrupt("bad sector id in chain"))?;
        if idx >= limit {
            return Err(corrupt("sector id past the end of the file"));
        }
        if out.len() >= limit {
            return Err(corrupt("sector chain loops"));
        }
        out.push(cur);
        cur = *table
            .get(idx)
            .ok_or(corrupt("sector chain leaves the allocation table"))?;
    }
    Ok(out)
}

fn decode_name(raw: &[u8], len: u16) -> String {
    let bytes = usize::from(len).min(64);
    let units = raw
        .get(..bytes)
        .unwrap_or_default()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0);
    char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .collect()
}

impl<'a> Cfb<'a> {
    /// Opens a compound file from its bytes.
    pub fn open(data: &'a [u8]) -> Result<Self> {
        if data.len() < HEADER_SIZE || data.get(..8) != Some(&SIGNATURE[..]) {
            return Err(corrupt("bad signature"));
        }
        let rd16 = |o| le_u16(data, o).ok_or(corrupt("truncated header"));
        let rd32 = |o| le_u32(data, o).ok_or(corrupt("truncated header"));
        let major = rd16(26)?;
        let sector_shift = rd16(30)?;
        let mini_shift = rd16(32)?;
        let sector_size: usize = match (major, sector_shift) {
            (3, 9) => 512,
            (4, 12) => 4096,
            _ => return Err(corrupt("unsupported version or sector size")),
        };
        if mini_shift != 6 {
            return Err(corrupt("unsupported mini sector size"));
        }
        let sector_count = data
            .len()
            .checked_sub(sector_size)
            .map(|n| n.checked_div(sector_size).unwrap_or(0))
            .filter(|&n| n > 0)
            .ok_or(corrupt("file holds no sectors"))?;
        let first_dir = rd32(48)?;
        let first_minifat = rd32(60)?;
        let first_difat = rd32(68)?;
        let num_difat = usize::try_from(rd32(72)?).map_err(|_| corrupt("bad DIFAT count"))?;
        if num_difat > sector_count {
            return Err(corrupt("DIFAT count exceeds the file"));
        }

        let mut ctx = Self {
            data,
            sector_size,
            sector_count,
            fat: Vec::new(),
            minifat: Vec::new(),
            mini_chain: Vec::new(),
            mini_size: 0,
            entries: Vec::new(),
        };

        // FAT sector list: 109 entries in the header, then the DIFAT chain.
        let mut fat_sectors: Vec<u32> = Vec::new();
        for i in 0..109usize {
            let id = rd32(76usize.saturating_add(i.saturating_mul(4)))?;
            if id != FREESECT {
                fat_sectors.push(id);
            }
        }
        let per = (sector_size / 4).saturating_sub(1);
        let mut next = first_difat;
        for _ in 0..num_difat {
            if next == ENDOFCHAIN || next == FREESECT {
                break;
            }
            let sec = ctx
                .sector(next)
                .ok_or(corrupt("DIFAT sector out of range"))?;
            for i in 0..per {
                let id = le_u32(sec, i.saturating_mul(4)).ok_or(corrupt("short DIFAT sector"))?;
                if id != FREESECT {
                    fat_sectors.push(id);
                }
            }
            next = le_u32(sec, per.saturating_mul(4)).ok_or(corrupt("short DIFAT sector"))?;
            if fat_sectors.len() > sector_count {
                return Err(corrupt("more FAT sectors than the file holds"));
            }
        }
        if fat_sectors.len() > sector_count {
            return Err(corrupt("more FAT sectors than the file holds"));
        }
        let mut fat = Vec::with_capacity(fat_sectors.len().saturating_mul(sector_size / 4));
        for &id in &fat_sectors {
            let sec = ctx.sector(id).ok_or(corrupt("FAT sector out of range"))?;
            for i in 0..sector_size / 4 {
                fat.push(le_u32(sec, i.saturating_mul(4)).unwrap_or(FREESECT));
            }
        }
        ctx.fat = fat;

        // Directory.
        let dir_chain = chain(&ctx.fat, first_dir, sector_count)?;
        let mut entries = Vec::new();
        for &id in &dir_chain {
            let sec = ctx
                .sector(id)
                .ok_or(corrupt("directory sector out of range"))?;
            for raw in sec.as_chunks::<DIR_ENTRY_SIZE>().0 {
                let raw = raw.as_slice();
                let kind = raw.get(66).copied().unwrap_or(0);
                let name_len = le_u16(raw, 64).unwrap_or(0);
                let mut size = le_u64(raw, 120).unwrap_or(0);
                if major == 3 {
                    size &= 0xFFFF_FFFF;
                }
                entries.push(Entry {
                    name: if kind == 0 {
                        String::new()
                    } else {
                        decode_name(raw, name_len)
                    },
                    kind,
                    left: le_u32(raw, 68).unwrap_or(NOSTREAM),
                    right: le_u32(raw, 72).unwrap_or(NOSTREAM),
                    child: le_u32(raw, 76).unwrap_or(NOSTREAM),
                    start: le_u32(raw, 116).unwrap_or(ENDOFCHAIN),
                    size,
                });
            }
        }
        let root = entries.first().ok_or(corrupt("empty directory"))?;
        if root.kind != TYPE_ROOT {
            return Err(corrupt("no root entry"));
        }

        // Mini stream (the root entry's data) and mini FAT.
        let mini_size = usize::try_from(root.size).map_err(|_| corrupt("bad mini stream size"))?;
        if mini_size > 0 {
            if mini_size > data.len() {
                return Err(corrupt("mini stream larger than the file"));
            }
            let mc = chain(&ctx.fat, root.start, sector_count)?;
            if mc.len().saturating_mul(sector_size) < mini_size {
                return Err(corrupt("mini stream chain too short"));
            }
            ctx.mini_chain = mc;
            ctx.mini_size = mini_size;
        }
        if first_minifat != ENDOFCHAIN && first_minifat != FREESECT {
            let mf = chain(&ctx.fat, first_minifat, sector_count)?;
            let mut minifat = Vec::with_capacity(mf.len().saturating_mul(sector_size / 4));
            for &id in &mf {
                let sec = ctx
                    .sector(id)
                    .ok_or(corrupt("mini FAT sector out of range"))?;
                for i in 0..sector_size / 4 {
                    minifat.push(le_u32(sec, i.saturating_mul(4)).unwrap_or(FREESECT));
                }
            }
            ctx.minifat = minifat;
        }
        ctx.entries = entries;
        Ok(ctx)
    }

    /// The bytes of sector `id`, or `None` when it lies outside the file.
    fn sector(&self, id: u32) -> Option<&'a [u8]> {
        let idx = usize::try_from(id).ok()?;
        if idx >= self.sector_count {
            return None;
        }
        let start = idx.checked_add(1)?.checked_mul(self.sector_size)?;
        self.data.get(start..start.checked_add(self.sector_size)?)
    }

    /// Indexes of the root entry's children, found by walking the red-black tree links with a
    /// visited set (a malformed tree cannot loop).
    fn root_children(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let Some(root) = self.entries.first() else {
            return out;
        };
        let mut visited = vec![false; self.entries.len()];
        if let Some(v) = visited.first_mut() {
            *v = true;
        }
        let mut stack = vec![root.child];
        while let Some(id) = stack.pop() {
            if id == NOSTREAM {
                continue;
            }
            let Ok(idx) = usize::try_from(id) else {
                continue;
            };
            let Some(seen) = visited.get_mut(idx) else {
                continue;
            };
            if *seen {
                continue;
            }
            *seen = true;
            let Some(e) = self.entries.get(idx) else {
                continue;
            };
            if e.kind != 0 {
                out.push(idx);
            }
            stack.push(e.left);
            stack.push(e.right);
        }
        out.sort_unstable();
        out
    }

    /// Names of the root entry's children (streams and storages).
    pub fn names(&self) -> Vec<String> {
        self.root_children()
            .into_iter()
            .filter_map(|i| self.entries.get(i).map(|e| e.name.clone()))
            .collect()
    }

    /// The bytes of the root-level stream called `name` (case-insensitive), `Ok(None)` when
    /// there is none. Streams over 64 MiB are an error.
    pub fn stream(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let found = self
            .root_children()
            .into_iter()
            .filter_map(|i| self.entries.get(i))
            .find(|e| e.kind == TYPE_STREAM && e.name.eq_ignore_ascii_case(name));
        match found {
            Some(e) => self.read_entry(e).map(Some),
            None => Ok(None),
        }
    }

    fn read_entry(&self, e: &Entry) -> Result<Vec<u8>> {
        let size = usize::try_from(e.size)
            .ok()
            .filter(|&s| s <= MAX_STREAM_BYTES)
            .ok_or(corrupt("stream too large"))?;
        if size == 0 {
            return Ok(Vec::new());
        }
        if e.size < MINI_CUTOFF {
            let mini_count = self.mini_size / MINI_SECTOR_SIZE;
            let ids = chain(&self.minifat, e.start, mini_count)?;
            if ids.len().saturating_mul(MINI_SECTOR_SIZE) < size {
                return Err(corrupt("stream chain too short"));
            }
            let mut out = Vec::with_capacity(size);
            for &id in &ids {
                let off = usize::try_from(id)
                    .ok()
                    .and_then(|i| i.checked_mul(MINI_SECTOR_SIZE))
                    .ok_or(corrupt("bad mini sector"))?;
                let sec_idx = off.checked_div(self.sector_size).unwrap_or(0);
                let within = off.checked_rem(self.sector_size).unwrap_or(0);
                let sec_id = *self
                    .mini_chain
                    .get(sec_idx)
                    .ok_or(corrupt("mini sector outside the mini stream"))?;
                let sec = self
                    .sector(sec_id)
                    .ok_or(corrupt("mini stream sector out of range"))?;
                let piece = sec
                    .get(within..within.saturating_add(MINI_SECTOR_SIZE))
                    .ok_or(corrupt("mini sector outside its sector"))?;
                out.extend_from_slice(piece);
            }
            out.truncate(size);
            Ok(out)
        } else {
            let ids = chain(&self.fat, e.start, self.sector_count)?;
            if ids.len().saturating_mul(self.sector_size) < size {
                return Err(corrupt("stream chain too short"));
            }
            let mut out = Vec::with_capacity(size);
            for &id in &ids {
                let sec = self
                    .sector(id)
                    .ok_or(corrupt("stream sector out of range"))?;
                out.extend_from_slice(sec);
            }
            out.truncate(size);
            Ok(out)
        }
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    //! A minimal compound file writer (version 3, 512-byte sectors, one FAT sector run) so the
    //! document tests can build tiny valid files in memory.

    use super::*;

    fn dir_entry(name: &str, kind: u8, right: u32, child: u32, start: u32, size: u32) -> [u8; 128] {
        let mut e = [0u8; 128];
        let mut n = 0;
        for (i, u) in name.encode_utf16().enumerate() {
            e[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            n = i + 1;
        }
        let name_len = u16::try_from((n + 1) * 2).unwrap();
        e[64..66].copy_from_slice(&name_len.to_le_bytes());
        e[66] = kind;
        e[67] = 1;
        e[68..72].copy_from_slice(&NOSTREAM.to_le_bytes());
        e[72..76].copy_from_slice(&right.to_le_bytes());
        e[76..80].copy_from_slice(&child.to_le_bytes());
        e[116..120].copy_from_slice(&start.to_le_bytes());
        e[120..124].copy_from_slice(&size.to_le_bytes());
        e
    }

    fn fill_chain(fat: &mut [u32], first: usize, n: usize) {
        for i in 0..n {
            fat[first + i] = if i + 1 == n {
                ENDOFCHAIN
            } else {
                u32::try_from(first + i + 1).unwrap()
            };
        }
    }

    /// Builds a compound file whose root holds the given streams. Streams under 4096 bytes go
    /// through the mini stream, the rest through the FAT.
    pub(crate) fn build(streams: &[(&str, &[u8])]) -> Vec<u8> {
        const SS: usize = 512;
        let mut mini: Vec<u8> = Vec::new();
        let mut minifat: Vec<u32> = Vec::new();
        // (start sector or mini sector, size, is_mini)
        let mut info: Vec<(usize, usize, bool)> = Vec::new();
        for (_, d) in streams {
            if d.is_empty() {
                info.push((usize::MAX, 0, true));
            } else if d.len() < 4096 {
                let first = minifat.len();
                let n = d.len().div_ceil(64);
                for i in 0..n {
                    minifat.push(if i + 1 == n {
                        ENDOFCHAIN
                    } else {
                        u32::try_from(first + i + 1).unwrap()
                    });
                }
                mini.extend_from_slice(d);
                mini.resize(mini.len().next_multiple_of(64), 0);
                info.push((first, d.len(), true));
            } else {
                info.push((0, d.len(), false));
            }
        }
        let dir_n = (streams.len() + 1).div_ceil(4);
        let minifat_n = (minifat.len() * 4).div_ceil(SS);
        let mini_n = mini.len().div_ceil(SS);
        let big_n: Vec<usize> = info
            .iter()
            .map(|&(_, s, m)| if m { 0 } else { s.div_ceil(SS) })
            .collect();
        let other = dir_n + minifat_n + mini_n + big_n.iter().sum::<usize>();
        let mut nfat = 1;
        while nfat * (SS / 4) < other + nfat {
            nfat += 1;
        }
        assert!(nfat <= 109);
        let dir_at = nfat;
        let minifat_at = dir_at + dir_n;
        let mini_at = minifat_at + minifat_n;
        let mut next = mini_at + mini_n;
        let mut fat = vec![FREESECT; nfat * (SS / 4)];
        for f in fat.iter_mut().take(nfat) {
            *f = 0xFFFF_FFFD;
        }
        fill_chain(&mut fat, dir_at, dir_n);
        if minifat_n > 0 {
            fill_chain(&mut fat, minifat_at, minifat_n);
        }
        if mini_n > 0 {
            fill_chain(&mut fat, mini_at, mini_n);
        }
        let mut big_start = Vec::new();
        for &n in &big_n {
            big_start.push(next);
            if n > 0 {
                fill_chain(&mut fat, next, n);
            }
            next += n;
        }

        let mut body: Vec<u8> = Vec::new();
        for v in &fat {
            body.extend_from_slice(&v.to_le_bytes());
        }
        // Directory.
        let mut dir = Vec::new();
        let mini_start = if mini_n > 0 {
            u32::try_from(mini_at).unwrap()
        } else {
            ENDOFCHAIN
        };
        dir.extend_from_slice(&dir_entry(
            "Root Entry",
            TYPE_ROOT,
            NOSTREAM,
            if streams.is_empty() { NOSTREAM } else { 1 },
            mini_start,
            u32::try_from(mini.len()).unwrap(),
        ));
        for (i, (name, _)) in streams.iter().enumerate() {
            let (start, size, is_mini) = info[i];
            let start = if size == 0 {
                ENDOFCHAIN
            } else if is_mini {
                u32::try_from(start).unwrap()
            } else {
                u32::try_from(big_start[i]).unwrap()
            };
            let right = if i + 1 < streams.len() {
                u32::try_from(i + 2).unwrap()
            } else {
                NOSTREAM
            };
            dir.extend_from_slice(&dir_entry(
                name,
                TYPE_STREAM,
                right,
                NOSTREAM,
                start,
                u32::try_from(size).unwrap(),
            ));
        }
        dir.resize(dir_n * SS, 0);
        for chunk in dir
            .as_chunks_mut::<DIR_ENTRY_SIZE>()
            .0
            .iter_mut()
            .skip(streams.len() + 1)
        {
            chunk[..64].fill(0);
            chunk[68..80].copy_from_slice(&[0xFF; 12]);
        }
        body.extend_from_slice(&dir);
        let mut mf = Vec::new();
        for v in &minifat {
            mf.extend_from_slice(&v.to_le_bytes());
        }
        mf.resize(minifat_n * SS, 0xFF);
        body.extend_from_slice(&mf);
        let mut ms = mini.clone();
        ms.resize(mini_n * SS, 0);
        body.extend_from_slice(&ms);
        for (i, (_, d)) in streams.iter().enumerate() {
            if !info[i].2 {
                let mut b = d.to_vec();
                b.resize(big_n[i] * SS, 0);
                body.extend_from_slice(&b);
            }
        }

        let mut out = vec![0u8; SS];
        out[..8].copy_from_slice(&SIGNATURE);
        out[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
        out[26..28].copy_from_slice(&3u16.to_le_bytes());
        out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        out[30..32].copy_from_slice(&9u16.to_le_bytes());
        out[32..34].copy_from_slice(&6u16.to_le_bytes());
        out[44..48].copy_from_slice(&u32::try_from(nfat).unwrap().to_le_bytes());
        out[48..52].copy_from_slice(&u32::try_from(dir_at).unwrap().to_le_bytes());
        out[56..60].copy_from_slice(&4096u32.to_le_bytes());
        let mf_first = if minifat_n > 0 {
            u32::try_from(minifat_at).unwrap()
        } else {
            ENDOFCHAIN
        };
        out[60..64].copy_from_slice(&mf_first.to_le_bytes());
        out[64..68].copy_from_slice(&u32::try_from(minifat_n).unwrap().to_le_bytes());
        out[68..72].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        for i in 0..109 {
            let v = if i < nfat {
                u32::try_from(i).unwrap()
            } else {
                FREESECT
            };
            out[76 + i * 4..80 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&body);
        out
    }

    /// Runs `f` over every prefix of `data` and over `data` with each byte set to 0xFF and to
    /// 0x00 in turn. The only assertion is that nothing panics. Long inputs are sampled.
    pub(crate) fn hostile<F: Fn(&[u8])>(data: &[u8], f: F) {
        let step = (data.len() / 4000).max(1);
        for end in (0..data.len()).step_by(step) {
            f(&data[..end]);
        }
        let mut copy = data.to_vec();
        for i in (0..data.len()).step_by(step) {
            let orig = copy[i];
            for v in [0xFFu8, 0x00] {
                copy[i] = v;
                f(&copy);
            }
            copy[i] = orig;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::build;
    use super::*;

    #[test]
    fn reads_mini_and_fat_streams() {
        let big: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let small = b"hello mini world".to_vec();
        let file = build(&[("Small", &small), ("Big", &big), ("Empty", &[])]);
        let cfb = Cfb::open(&file).unwrap();
        assert_eq!(cfb.stream("small").unwrap().unwrap(), small);
        assert_eq!(cfb.stream("BIG").unwrap().unwrap(), big);
        assert_eq!(cfb.stream("empty").unwrap().unwrap(), Vec::<u8>::new());
        assert_eq!(cfb.stream("missing").unwrap(), None);
        let mut names = cfb.names();
        names.sort();
        assert_eq!(names, ["Big", "Empty", "Small"]);
    }

    #[test]
    fn cycles_and_absurd_counts_fail_fast() {
        let big = vec![7u8; 5000];
        let file = build(&[("Big", &big)]);
        // FAT cycle: make the directory sector point at itself. FAT is sector 0, directory
        // sector 1; the FAT array starts at file offset 512.
        let mut cyc = file.clone();
        cyc[512 + 4..512 + 8].copy_from_slice(&1u32.to_le_bytes());
        assert!(Cfb::open(&cyc).is_err());
        // Big stream chain that loops back on itself.
        let mut cyc2 = file.clone();
        // Directory is sector 1, the big stream starts at sector 2 (no mini stream).
        cyc2[512 + 8..512 + 12].copy_from_slice(&2u32.to_le_bytes());
        let cfb = Cfb::open(&cyc2).unwrap();
        assert!(cfb.stream("Big").is_err());
        // Huge DIFAT count and huge FAT count claims.
        let mut huge = file.clone();
        huge[72..76].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
        assert!(Cfb::open(&huge).is_err());
        let mut huge2 = file;
        huge2[68..72].copy_from_slice(&0u32.to_le_bytes());
        huge2[72..76].copy_from_slice(&1u32.to_le_bytes());
        // A DIFAT sector (the FAT itself) full of sector ids: must not loop or blow up.
        let _ = Cfb::open(&huge2);
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let file = build(&[("Small", b"abc"), ("Big", &[1u8; 6000])]);
        super::testutil::hostile(&file, |d| {
            if let Ok(c) = Cfb::open(d) {
                let _ = c.names();
                let _ = c.stream("Small");
                let _ = c.stream("Big");
            }
        });
    }
}
