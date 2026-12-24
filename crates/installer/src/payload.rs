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

//! The payload: a zip archive appended to the setup exe, followed by a 16-byte trailer
//! (`DAPAYLD1` and the archive's length as a little-endian u64). One file carries everything, and
//! the same exe, cut off before the archive, is the uninstaller.
//!
//! The setup exe is ours, but the code still treats the archive as hostile: names must stay inside
//! the destination, and the entry count and total size are capped.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use zip::ZipArchive;

/// The last 16 bytes of a setup exe: this, then the archive length.
pub const MAGIC: &[u8; 8] = b"DAPAYLD1";
const TRAILER_LEN: u64 = 16;
/// Most entries in the archive.
const MAX_ENTRIES: usize = 4096;
/// Most bytes all entries may add up to once unpacked.
const MAX_TOTAL: u64 = 3 << 30;

/// Where the parts of a setup exe are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Length of the program itself: what is copied as the uninstaller.
    pub exe_len: u64,
    /// Length of the archive.
    pub payload_len: u64,
}

/// Reads the trailer. `None` when the file has no payload (the uninstaller copy).
pub fn locate<R: Read + Seek>(file: &mut R) -> Result<Option<Layout>> {
    let len = file.seek(SeekFrom::End(0))?;
    if len < TRAILER_LEN {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(len - TRAILER_LEN))?;
    let mut trailer = [0u8; 16];
    file.read_exact(&mut trailer)?;
    if &trailer[..8] != MAGIC {
        return Ok(None);
    }
    let mut size = [0u8; 8];
    size.copy_from_slice(&trailer[8..]);
    let payload_len = u64::from_le_bytes(size);
    let body = len - TRAILER_LEN;
    if payload_len == 0 || payload_len > body {
        bail!("the installer's payload is damaged (bad length)");
    }
    Ok(Some(Layout {
        exe_len: body - payload_len,
        payload_len,
    }))
}

/// A window onto a part of a file, so the zip reader sees only the archive.
struct Window<R> {
    inner: R,
    start: u64,
    len: u64,
    pos: u64,
}

impl<R: Read + Seek> Read for Window<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.len.saturating_sub(self.pos);
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        if want == 0 {
            return Ok(0);
        }
        self.inner
            .seek(SeekFrom::Start(self.start.saturating_add(self.pos)))?;
        let got = self.inner.read(&mut buf[..want])?;
        self.pos = self.pos.saturating_add(got as u64);
        Ok(got)
    }
}

impl<R: Read + Seek> Seek for Window<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        match target {
            Some(n) => {
                self.pos = n;
                Ok(n)
            }
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before start",
            )),
        }
    }
}

/// One file of the payload.
#[derive(Debug, Clone)]
pub struct Entry {
    index: usize,
    /// Path inside the install folder.
    pub path: PathBuf,
    /// Unpacked size.
    pub size: u64,
}

/// The opened archive.
pub struct Payload {
    archive: ZipArchive<Window<File>>,
    /// Every file, in archive order.
    pub entries: Vec<Entry>,
    /// Sum of the sizes of `entries`.
    pub total: u64,
    /// Where the parts of the exe are.
    pub layout: Layout,
}

impl Payload {
    /// Opens the payload of `exe`; an error when it has none.
    pub fn open(exe: &Path) -> Result<Payload> {
        let mut file = File::open(exe).with_context(|| format!("opening {}", exe.display()))?;
        let layout = locate(&mut file)?.context("this installer carries no payload")?;
        let window = Window {
            inner: file,
            start: layout.exe_len,
            len: layout.payload_len,
            pos: 0,
        };
        let mut archive = ZipArchive::new(window).context("the payload is not a valid archive")?;
        if archive.len() > MAX_ENTRIES {
            bail!("the payload has too many files");
        }
        let mut entries = Vec::new();
        let mut total: u64 = 0;
        for index in 0..archive.len() {
            let item = archive
                .by_index(index)
                .context("reading the payload list")?;
            if item.is_dir() {
                continue;
            }
            let Some(path) = item.enclosed_name() else {
                bail!("the payload has a file name that leaves the folder");
            };
            total = total.saturating_add(item.size());
            if total > MAX_TOTAL {
                bail!("the payload is larger than the installer allows");
            }
            entries.push(Entry {
                index,
                path,
                size: item.size(),
            });
        }
        Ok(Payload {
            archive,
            entries,
            total,
            layout,
        })
    }

    /// Copies one file's bytes to `out`, returning how many were written.
    pub fn copy_entry(&mut self, entry: &Entry, out: &mut impl Write) -> Result<u64> {
        let item = self.archive.by_index(entry.index)?;
        // Bounded by the size the list promised: a lying archive cannot write more.
        let mut limited = item.take(entry.size);
        Ok(io::copy(&mut limited, out)?)
    }
}

#[allow(dead_code)] // used by `disk-atlas-pack` and the tests
/// Writes `exe` + `archive` + trailer to `out`. `exe` must not carry a payload already.
pub fn append(exe: &Path, archive: &Path, out: &Path) -> Result<()> {
    let mut stub = File::open(exe)?;
    if locate(&mut stub)?.is_some() {
        bail!("{} already carries a payload", exe.display());
    }
    stub.seek(SeekFrom::Start(0))?;
    let mut zip = File::open(archive)?;
    let size = zip.metadata()?.len();
    let mut target = File::create(out)?;
    io::copy(&mut stub, &mut target)?;
    io::copy(&mut zip, &mut target)?;
    target.write_all(MAGIC)?;
    target.write_all(&size.to_le_bytes())?;
    Ok(())
}

/// Copies the program part of `exe` (no payload) to `dest`: the uninstaller.
pub fn copy_program(exe: &Path, dest: &Path) -> Result<u64> {
    let mut file = File::open(exe)?;
    let len = match locate(&mut file)? {
        Some(layout) => layout.exe_len,
        None => file.metadata()?.len(),
    };
    file.seek(SeekFrom::Start(0))?;
    let mut target = File::create(dest)?;
    Ok(io::copy(&mut file.take(len), &mut target)?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::write::SimpleFileOptions;

    pub(crate) fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("da-payload-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn setup_file(dir: &Path, program: &[u8], archive: &[u8]) -> PathBuf {
        let stub = dir.join("stub.exe");
        let zip = dir.join("p.zip");
        let out = dir.join("setup.exe");
        std::fs::write(&stub, program).unwrap();
        std::fs::write(&zip, archive).unwrap();
        append(&stub, &zip, &out).unwrap();
        out
    }

    #[test]
    fn appended_payload_round_trips_and_the_program_part_is_copied_alone() {
        let dir = scratch("ok");
        let archive = zip_of(&[("a/b.txt", b"hello"), ("c.bin", b"123")]);
        let out = setup_file(&dir, b"MZ-program", &archive);
        let mut payload = Payload::open(&out).unwrap();
        assert_eq!(payload.layout.exe_len, 10);
        assert_eq!(payload.total, 8);
        let mut got = Vec::new();
        let first = payload.entries[0].clone();
        payload.copy_entry(&first, &mut got).unwrap();
        assert_eq!(got, b"hello");
        let copy = dir.join("uninstall.exe");
        copy_program(&out, &copy).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"MZ-program");
        assert!(Payload::open(&copy).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_name_that_climbs_out_of_the_folder_is_refused() {
        let dir = scratch("slip");
        let out = setup_file(&dir, b"MZ", &zip_of(&[("../evil.dll", b"x")]));
        assert!(Payload::open(&out).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_damaged_trailer_is_an_error_and_no_trailer_is_none() {
        let mut bad = b"MZxxxxxxxxxxxxxx".to_vec();
        bad.extend_from_slice(MAGIC);
        bad.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(locate(&mut Cursor::new(bad)).is_err());
        assert!(
            locate(&mut Cursor::new(b"plain exe".to_vec()))
                .unwrap()
                .is_none()
        );
        assert!(
            locate(&mut Cursor::new(b"tiny".to_vec()))
                .unwrap()
                .is_none()
        );
    }
}
