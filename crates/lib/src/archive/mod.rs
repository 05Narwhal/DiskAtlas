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

//! The archive engine (X2 S4, part 1): zip, tar, tar.gz/bz2/xz/zst and single
//! gz/bz2/xz/zst files opened like folders.
//!
//! [`ArchiveFs`] implements the read-only [`FileSystem`] trait, so the
//! explorer, search, sizes and `extract::copy_out` work on an archive as on
//! any volume. Listing reads headers (or the central directory); stored zip
//! and plain tar entries are ranges of the archive itself, and everything else
//! is decompressed into memory (small) or the [`ExtractionCache`] (large).
//!
//! Archives are hostile input: every cap is in [`Limits`], names are
//! sanitized in `index`, links are listed but never followed, and an archive
//! inside an archive is just a file.

use std::io::{Cursor, Read, Write};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use crate::error::{Error, Result};
use crate::fs::{
    DirBatch, DirEntry, DirProgress, DirStream, EntryFlags, FileSystem, Metadata, NodeId, NodeKind,
    ScanEntry, ScanSummary, Stream, VolumeInfo,
};
use crate::io::block::{BlockSource, MemSource};

mod cache;
mod index;
mod misc;
#[cfg(feature = "rar")]
#[allow(unsafe_code)] // the libarchive FFI; every site has a SAFETY comment
mod rar;
mod sevenz;
mod single;
pub mod split;
mod stream;
mod tar;
mod wim;
mod write;
mod zip;

#[cfg(test)]
mod fuzz_seeds;
#[cfg(test)]
mod tests;

pub use cache::{DEFAULT_CACHE_BYTES, ExtractionCache, sweep_stale_temp_caches};
pub use write::{CreateOptions, CreateResult, MAX_VOLUMES, MIN_SPLIT, WriteFormat, create};

use index::{Index, NO_REC};
use stream::{Codec, decoder};

/// The archive formats this build reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    /// RAR 4 and RAR 5, read through libarchive (the `rar` feature).
    Rar,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    /// A single gzip-compressed file.
    Gz,
    Bz2,
    Xz,
    Zst,
    /// cpio (newc, crc, odc, binary), through `atlas-archive`.
    Cpio,
    /// ar (GNU and BSD), through `atlas-archive`.
    Ar,
    /// Microsoft Cabinet, through `atlas-archive`.
    Cab,
    /// LHA or LZH, through `atlas-archive`.
    Lha,
    /// StuffIt (classic and 5), through `atlas-archive`.
    Sit,
    /// Windows Imaging (WIM), through `atlas-wim`: every image is a folder.
    Wim,
}

impl ArchiveFormat {
    /// Short name for the volume info.
    pub fn name(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Rar => "rar",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::Gz => "gz",
            Self::Bz2 => "bz2",
            Self::Xz => "xz",
            Self::Zst => "zst",
            Self::Cpio => "cpio",
            Self::Ar => "ar",
            Self::Cab => "cab",
            Self::Lha => "lha",
            Self::Sit => "sit",
            Self::Wim => "wim",
        }
    }

    pub(crate) fn codec(self) -> Option<Codec> {
        match self {
            Self::TarGz | Self::Gz => Some(Codec::Gzip),
            Self::TarBz2 | Self::Bz2 => Some(Codec::Bzip2),
            Self::TarXz | Self::Xz => Some(Codec::Xz),
            Self::TarZst | Self::Zst => Some(Codec::Zstd),
            Self::Zip
            | Self::SevenZ
            | Self::Rar
            | Self::Tar
            | Self::Cpio
            | Self::Ar
            | Self::Cab
            | Self::Lha
            | Self::Sit
            | Self::Wim => None,
        }
    }
}

/// Every cap the archive engine applies. Defaults are the spec's (X2 §3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most entries (including implied folders) in one archive; more is an error.
    pub max_entries: u64,
    /// Most path components in one entry.
    pub max_depth: usize,
    /// Longest single path component, in bytes.
    pub max_name_bytes: usize,
    /// Decompressed bytes after which the ratio rule starts to apply.
    pub bomb_output: u64,
    /// Largest output/input ratio allowed once `bomb_output` is passed.
    pub bomb_ratio: u64,
    /// Floor of the cap on the total declared uncompressed size; the cap is
    /// `max(min_total_declared, bomb_ratio * archive length)`.
    pub min_total_declared: u64,
    /// Largest declared entry size extracted into memory instead of the cache.
    pub memory_entry: u64,
    /// Memory a decoder may need, in KiB: an xz, LZMA or LZMA2 dictionary, or a PPMd model.
    pub xz_memory_kib: u32,
    /// Largest 7z header (the plain header, or an encoded header once decoded), in
    /// bytes. The 7z parser sizes its tables from counts in the header, at up to
    /// about 100 bytes of memory per header byte, so this bounds that table memory.
    /// The default, 16 MiB, holds a real header for about 250k entries (about 60
    /// header bytes each) and bounds a hostile header's transient tables to
    /// about 1.6 GB, freed when the parse fails.
    pub max_header_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        const GIB: u64 = 1024 * 1024 * 1024;
        Self {
            max_entries: 1_000_000,
            max_depth: 256,
            max_name_bytes: 1024,
            bomb_output: GIB,
            bomb_ratio: 1000,
            min_total_declared: GIB,
            memory_entry: 4 * 1024 * 1024,
            xz_memory_kib: 256 * 1024,
            max_header_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Supplies the password for encrypted entries; `None` means there is none.
pub type PasswordFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Progress of an extraction: bytes done, total when known. Returns `false`
/// to cancel (the extraction then fails with [`Error::Cancelled`]).
pub type ProgressFn = Arc<dyn Fn(u64, Option<u64>) -> bool + Send + Sync>;

/// How an archive is opened.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ArchiveOptions {
    pub limits: Limits,
    /// Where extracted entries go. `None`: a private cache in the system
    /// temp folder, made on first use.
    pub cache: Option<Arc<ExtractionCache>>,
    pub password: Option<PasswordFn>,
    pub progress: Option<ProgressFn>,
}

impl std::fmt::Debug for ArchiveOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArchiveOptions")
            .field("limits", &self.limits)
            .field("cache", &self.cache)
            .field("password", &self.password.is_some())
            .field("progress", &self.progress.is_some())
            .finish()
    }
}

/// What a format reader needs when it opens an entry.
pub(crate) struct Shared {
    pub source: Arc<dyn BlockSource>,
    pub opts: ArchiveOptions,
    cache: Mutex<Option<Arc<ExtractionCache>>>,
    id: Mutex<Option<u64>>,
}

impl Shared {
    fn cache(&self) -> Result<Arc<ExtractionCache>> {
        let mut slot = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cache) = &*slot {
            return Ok(Arc::clone(cache));
        }
        let cache = match &self.opts.cache {
            Some(cache) => Arc::clone(cache),
            None => {
                let nanos = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |d| d.subsec_nanos());
                let dir: PathBuf = std::env::temp_dir().join(format!(
                    "{}{}-{nanos:x}",
                    cache::TEMP_DIR_PREFIX,
                    std::process::id()
                ));
                Arc::new(ExtractionCache::temporary(dir, DEFAULT_CACHE_BYTES)?)
            }
        };
        *slot = Some(Arc::clone(&cache));
        Ok(cache)
    }

    fn archive_id(&self, cache: &ExtractionCache) -> u64 {
        let mut id = self.id.lock().unwrap_or_else(PoisonError::into_inner);
        *id.get_or_insert_with(|| cache.register())
    }

    /// The password from the callback, or [`Error::PasswordRequired`].
    pub(crate) fn password(&self) -> Result<String> {
        self.opts
            .password
            .as_ref()
            .and_then(|f| f())
            .ok_or(Error::PasswordRequired)
    }

    /// The bytes an entry decompresses to, in memory when `declared` is small
    /// and in the extraction cache otherwise. `fill` writes the bytes.
    pub(crate) fn materialize(
        &self,
        entry: u64,
        declared: Option<u64>,
        fill: &mut dyn FnMut(&mut dyn Write) -> Result<()>,
    ) -> Result<Arc<dyn BlockSource>> {
        if let Some(d) = declared
            && d <= self.opts.limits.memory_entry
        {
            // `d` is at most the memory threshold; the guards keep output <= d.
            let mut out: Vec<u8> = Vec::with_capacity(usize::try_from(d).unwrap_or(0));
            fill(&mut out)?;
            return Ok(Arc::new(MemSource::new(out)));
        }
        let cache = self.cache()?;
        let id = self.archive_id(&cache);
        cache.get_or_extract(id, entry, declared, fill)
    }
}

/// How the content of one file is found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rec {
    /// Zip: entry index. 7z: file index. Tar: offset of the data in the (decompressed)
    /// stream. Single file: 0. Also the cache key.
    pub id: u64,
    pub size: Option<u64>,
    pub encrypted: bool,
}

/// Format-specific entry opening.
pub(crate) trait Backend: Send + Sync {
    fn open(&self, shared: &Shared, rec: &Rec) -> Result<Arc<dyn BlockSource>>;

    /// True when the entries' times are wall-clock times of the maker's zone.
    fn local_times(&self) -> bool {
        false
    }
}

/// What a format reader returns after listing.
pub(crate) struct Opened {
    pub index: Index,
    pub recs: Vec<Rec>,
    pub backend: Box<dyn Backend>,
}

/// Magic of RAR 1.5 to 4.x and of RAR 5 archives.
const RAR4_MAGIC: &[u8] = b"Rar!\x1A\x07\x00";
const RAR5_MAGIC: &[u8] = b"Rar!\x1A\x07\x01\x00";

/// Bytes read from the archive's start to detect its format.
const HEAD: u64 = 64 * 1024;

/// Which format `head` (the archive's first bytes, at least 512 if there are
/// that many) is. Magic bytes decide; the name only tells an empty tar from
/// other all-zero data. A compressed stream is tar when its first 512
/// decompressed bytes hold a valid tar header (checksum), else a single file.
pub fn detect(head: &[u8], name_hint: &str) -> Option<ArchiveFormat> {
    let name = name_hint.to_ascii_lowercase();
    if head.starts_with(b"PK\x03\x04")
        || head.starts_with(b"PK\x05\x06")
        || head.starts_with(b"PK\x07\x08")
    {
        return Some(ArchiveFormat::Zip);
    }
    if head.starts_with(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        return Some(ArchiveFormat::SevenZ);
    }
    if head.starts_with(RAR4_MAGIC) || head.starts_with(RAR5_MAGIC) {
        return Some(ArchiveFormat::Rar);
    }
    if head.starts_with(b"MSCF") && atlas_archive::cab::sniff(head) {
        return Some(ArchiveFormat::Cab);
    }
    if atlas_wim::sniff(head) {
        return Some(ArchiveFormat::Wim);
    }
    if atlas_archive::ar::sniff(head) {
        return Some(ArchiveFormat::Ar);
    }
    if atlas_archive::lha::sniff(head) {
        return Some(ArchiveFormat::Lha);
    }
    if atlas_archive::sit::sniff(head) {
        return Some(ArchiveFormat::Sit);
    }
    let codec = if head.starts_with(&[0x1f, 0x8b]) {
        Codec::Gzip
    } else if head.starts_with(b"BZh") && head.get(3).is_some_and(|b| (b'1'..=b'9').contains(b)) {
        Codec::Bzip2
    } else if head.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        Codec::Xz
    } else if head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Codec::Zstd
    } else {
        if tar_like(head, &name) {
            return Some(ArchiveFormat::Tar);
        }
        return atlas_archive::cpio::sniff(head).then_some(ArchiveFormat::Cpio);
    };
    let (tar, single) = match codec {
        Codec::Gzip => (ArchiveFormat::TarGz, ArchiveFormat::Gz),
        Codec::Bzip2 => (ArchiveFormat::TarBz2, ArchiveFormat::Bz2),
        Codec::Xz => (ArchiveFormat::TarXz, ArchiveFormat::Xz),
        Codec::Zstd => (ArchiveFormat::TarZst, ArchiveFormat::Zst),
    };
    let mut first = Vec::with_capacity(512);
    if let Ok(dec) = decoder(codec, Cursor::new(head), &Limits::default()) {
        // A cut-off or damaged head is fine: what decoded is what we test.
        let _ = dec.take(512).read_to_end(&mut first);
    }
    // Incompressible data is stored in LZMA2 chunks of up to 64 KiB (a first file that is
    // already compressed): the 64 KiB head can end before the first one does, and nothing
    // decodes. A name that says tar then decides (a stream that really is not tar fails to
    // list, with an error, instead of showing as a single file).
    let undecoded_tar_name = first.len() < 512
        && (name.ends_with(".tar.xz") || name.ends_with(".txz") || name.ends_with(".tar.zst"));
    Some(if tar_like(&first, &name) || undecoded_tar_name {
        tar
    } else {
        single
    })
}

fn tar_like(block: &[u8], lower_name: &str) -> bool {
    if tar_checksum_ok(block) {
        return true;
    }
    // An empty tar is zero blocks; only its name can say it is one.
    let named_tar = lower_name.contains(".tar") || lower_name.ends_with(".tgz");
    named_tar && block.len() >= 512 && block.iter().take(512).all(|&b| b == 0)
}

/// A tar header block: non-empty name and a matching header checksum.
fn tar_checksum_ok(block: &[u8]) -> bool {
    let (Some(block), Some(field)) = (block.get(..512), block.get(148..156)) else {
        return false;
    };
    if block.first().is_none_or(|&b| b == 0) {
        return false;
    }
    let text: Vec<u8> = field
        .iter()
        .copied()
        .skip_while(|&b| b == b' ')
        .take_while(|b| (b'0'..=b'7').contains(b))
        .collect();
    let Some(stored) = std::str::from_utf8(&text)
        .ok()
        .and_then(|t| u64::from_str_radix(t, 8).ok())
    else {
        return false;
    };
    let sum = block.iter().enumerate().fold(0u64, |acc, (i, &b)| {
        let v = if (148..156).contains(&i) { b' ' } else { b };
        acc.saturating_add(u64::from(v))
    });
    sum == stored
}

/// An opened archive.
pub struct ArchiveFs {
    name: String,
    format: ArchiveFormat,
    shared: Shared,
    index: Arc<Index>,
    recs: Vec<Rec>,
    backend: Box<dyn Backend>,
}

impl ArchiveFs {
    /// Opens the archive in `source`. `name_hint` is the file's name (used for
    /// the volume name, the single-file entry name and tar disambiguation).
    ///
    /// Fails with `Unsupported` when no format matches, and with a corruption
    /// or limit error for damaged or hostile archives.
    pub fn open(
        source: Arc<dyn BlockSource>,
        name_hint: &str,
        opts: ArchiveOptions,
    ) -> Result<Arc<Self>> {
        let head_len = usize::try_from(source.len().min(HEAD)).unwrap_or(0);
        let mut head = vec![0u8; head_len];
        source.read_at(0, &mut head)?;
        let format = detect(&head, name_hint)
            .ok_or_else(|| Error::unsupported("not a supported archive format"))?;
        let shared = Shared {
            source,
            opts,
            cache: Mutex::new(None),
            id: Mutex::new(None),
        };
        let opened = match format {
            ArchiveFormat::Zip => zip::list(&shared)?,
            ArchiveFormat::SevenZ => sevenz::list(&shared)?,
            #[cfg(feature = "rar")]
            ArchiveFormat::Rar => rar::list(&shared)?,
            #[cfg(not(feature = "rar"))]
            ArchiveFormat::Rar => {
                return Err(Error::unsupported(
                    "RAR support was not built (feature `rar`)",
                ));
            }
            ArchiveFormat::Cpio
            | ArchiveFormat::Ar
            | ArchiveFormat::Cab
            | ArchiveFormat::Lha
            | ArchiveFormat::Sit => misc::list(&shared, format)?,
            ArchiveFormat::Wim => wim::list(&shared)?,
            ArchiveFormat::Tar => tar::list(&shared, None)?,
            ArchiveFormat::TarGz
            | ArchiveFormat::TarBz2
            | ArchiveFormat::TarXz
            | ArchiveFormat::TarZst => tar::list(&shared, format.codec())?,
            ArchiveFormat::Gz | ArchiveFormat::Bz2 | ArchiveFormat::Xz | ArchiveFormat::Zst => {
                single::list(&shared, format.codec(), &head, name_hint)?
            }
        };
        let name = name_hint
            .rsplit(['/', '\\'])
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or("archive")
            .to_owned();
        Ok(Arc::new(Self {
            name,
            format,
            shared,
            index: Arc::new(opened.index),
            recs: opened.recs,
            backend: opened.backend,
        }))
    }

    /// Sum of the declared uncompressed sizes of all files (not trusted for allocation).
    pub fn declared_size(&self) -> u64 {
        self.index.total_declared
    }

    /// The format that was detected.
    pub fn format(&self) -> ArchiveFormat {
        self.format
    }

    fn id(&self, node: NodeId) -> Result<u32> {
        u32::try_from(node.0)
            .ok()
            .filter(|&id| self.index.node(id).is_some())
            .ok_or(Error::NotFound { node: node.0 })
    }
}

struct ArchiveDir {
    index: Arc<Index>,
    dir: u32,
    next: usize,
}

impl DirStream for ArchiveDir {
    fn next_batch(&mut self, out: &mut DirBatch, max: usize) -> Result<DirProgress> {
        let Some(node) = self.index.node(self.dir) else {
            return Ok(DirProgress::Done);
        };
        let mut pushed = 0;
        while pushed < max {
            let Some(&child_id) = node.children.get(self.next) else {
                return Ok(DirProgress::Done);
            };
            self.next = self.next.saturating_add(1);
            let Some(child) = self.index.node(child_id) else {
                continue;
            };
            out.push(DirEntry {
                node: NodeId(u64::from(child_id)),
                name: &child.name,
                kind: child.kind,
                size: child.size,
                resource_size: None,
                modified: child.modified,
                flags: EntryFlags::EMPTY,
            });
            pushed = pushed.saturating_add(1);
        }
        if self.next >= node.children.len() {
            Ok(DirProgress::Done)
        } else {
            Ok(DirProgress::More)
        }
    }
}

impl FileSystem for ArchiveFs {
    fn info(&self) -> VolumeInfo {
        let mut info = VolumeInfo::new(self.name.clone());
        info.format = Some(self.format.name());
        // Zip keeps MS-DOS times on the creator's clock (`zip::timestamp` reads them as UTC);
        // tar and 7z keep UTC, and libarchive turns RAR's into UTC.
        info.local_times = matches!(self.format, ArchiveFormat::Zip) || self.backend.local_times();
        info
    }

    fn root(&self) -> NodeId {
        NodeId(0)
    }

    fn metadata(&self, node: NodeId) -> Result<Metadata> {
        let id = self.id(node)?;
        let n = self
            .index
            .node(id)
            .ok_or(Error::NotFound { node: node.0 })?;
        Ok(Metadata {
            node,
            kind: n.kind,
            size: n.size,
            resource_size: None,
            created: None,
            modified: n.modified,
            accessed: None,
            flags: EntryFlags::EMPTY,
            link_target: n.link.as_deref().map(str::to_owned),
            finder_codes: None,
            owner: n.owner,
            attributes: None,
            finder_info: None,
        })
    }

    fn lookup(&self, dir: NodeId, name: &str) -> Result<Option<NodeId>> {
        let id = self.id(dir)?;
        if self
            .index
            .node(id)
            .is_some_and(|n| n.kind != NodeKind::Directory)
        {
            return Err(Error::NotADirectory { node: dir.0 });
        }
        Ok(self.index.lookup(id, name).map(|c| NodeId(u64::from(c))))
    }

    fn read_dir(&self, dir: NodeId) -> Result<Box<dyn DirStream>> {
        let id = self.id(dir)?;
        if self
            .index
            .node(id)
            .is_some_and(|n| n.kind != NodeKind::Directory)
        {
            return Err(Error::NotADirectory { node: dir.0 });
        }
        Ok(Box::new(ArchiveDir {
            index: Arc::clone(&self.index),
            dir: id,
            next: 0,
        }))
    }

    fn open(&self, node: NodeId, stream: Stream) -> Result<Arc<dyn BlockSource>> {
        if stream != Stream::Data {
            return Err(Error::NoSuchStream { node: node.0 });
        }
        let id = self.id(node)?;
        let n = self
            .index
            .node(id)
            .ok_or(Error::NotFound { node: node.0 })?;
        match n.kind {
            NodeKind::File => {}
            NodeKind::Directory => return Err(Error::IsADirectory { node: node.0 }),
            // A link's data is its stored target path (the rule of `FileSystem::open`), not the file it names.
            NodeKind::Symlink => {
                let target = n
                    .link
                    .as_deref()
                    .ok_or_else(|| Error::unsupported("a link with no stored target"))?;
                return Ok(Arc::new(MemSource::new(target.as_bytes().to_vec())));
            }
            NodeKind::Other => {
                return Err(Error::unsupported("opening a special entry"));
            }
        }
        if n.size == Some(0) {
            return Ok(Arc::new(MemSource::new(Vec::new())));
        }
        let rec = (n.rec != NO_REC)
            .then(|| usize::try_from(n.rec).ok().and_then(|i| self.recs.get(i)))
            .flatten()
            .ok_or_else(|| Error::unsupported("entry has no content"))?;
        self.backend.open(&self.shared, rec)
    }

    fn scan(&self, visit: &mut dyn FnMut(ScanEntry<'_>) -> ControlFlow<()>) -> Result<ScanSummary> {
        let mut summary = ScanSummary::default();
        for (id, node) in self.index.iter().skip(1) {
            summary.entries = summary.entries.saturating_add(1);
            let flow = visit(ScanEntry {
                node: NodeId(u64::from(id)),
                parent: NodeId(u64::from(node.parent)),
                name: &node.name,
                kind: node.kind,
                size: node.size,
                resource_size: None,
                modified: node.modified,
                flags: EntryFlags::EMPTY,
                finder_type: None,
            });
            if flow.is_break() {
                break;
            }
        }
        Ok(summary)
    }
}
