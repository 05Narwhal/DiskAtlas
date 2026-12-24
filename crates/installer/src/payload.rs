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
///
/// An Authenticode signature is appended to the file it signs, so in a signed setup exe the trailer
/// is not last: it ends where the certificate table starts, less the zeros that align the table.
pub fn locate<R: Read + Seek>(file: &mut R) -> Result<Option<Layout>> {
    let len = file.seek(SeekFrom::End(0))?;
    let end = certificate(file, len)?.map_or(len, |c| c.start);
    if end < TRAILER_LEN {
        return Ok(None);
    }
    // The last 16 bytes of the signed part, and up to 7 bytes of padding after them.
    let mut tail = [0u8; 23];
    let have = end.min(tail.len() as u64);
    let tail = &mut tail[..have as usize];
    file.seek(SeekFrom::Start(end - have))?;
    file.read_exact(tail)?;
    let most = if end == len { 0 } else { tail.len() - 16 };
    for pad in 0..=most {
        let at = tail.len() - 16 - pad;
        let (trailer, padding) = tail[at..].split_at(16);
        if &trailer[..8] != MAGIC || padding.iter().any(|&b| b != 0) {
            continue;
        }
        let mut size = [0u8; 8];
        size.copy_from_slice(&trailer[8..]);
        let payload_len = u64::from_le_bytes(size);
        let body = end - TRAILER_LEN - pad as u64;
        if payload_len == 0 || payload_len > body {
            bail!("the installer's payload is damaged (bad length)");
        }
        return Ok(Some(Layout {
            exe_len: body - payload_len,
            payload_len,
        }));
    }
    Ok(None)
}

/// Where a PE file's signature is.
struct Certificate {
    /// File offset of the certificate table.
    start: u64,
    /// File offset of the header entry that points to it.
    entry: u64,
    /// File offset of the header's checksum.
    checksum: u64,
}

/// Reads the PE headers. `None` for anything that is not a signed PE file.
fn certificate<R: Read + Seek>(file: &mut R, len: u64) -> Result<Option<Certificate>> {
    fn field<R: Read + Seek, const N: usize>(file: &mut R, len: u64, at: u64) -> Result<[u8; N]> {
        let mut bytes = [0u8; N];
        if at.checked_add(N as u64).is_some_and(|end| end <= len) {
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(&mut bytes)?;
        }
        // Past the end reads as zeros, which match no signature below.
        Ok(bytes)
    }
    if &field::<R, 2>(file, len, 0)? != b"MZ" {
        return Ok(None);
    }
    let pe = u64::from(u32::from_le_bytes(field(file, len, 0x3c)?));
    if &field::<R, 4>(file, len, pe)? != b"PE\0\0" {
        return Ok(None);
    }
    // The optional header follows the signature (4 bytes) and the file header (20).
    let optional = pe + 24;
    let directories = match u16::from_le_bytes(field(file, len, optional)?) {
        0x10b => optional + 96,
        0x20b => optional + 112,
        _ => return Ok(None),
    };
    // The count sits just before the directories; the certificate table is entry 4.
    if u32::from_le_bytes(field(file, len, directories - 4)?) <= 4 {
        return Ok(None);
    }
    let entry = directories + 4 * 8;
    let start = u64::from(u32::from_le_bytes(field(file, len, entry)?));
    let size = u64::from(u32::from_le_bytes(field(file, len, entry + 4)?));
    // A signature that does not fit the file is not one to skip.
    if start == 0 || size == 0 || start.checked_add(size).is_none_or(|end| end > len) {
        return Ok(None);
    }
    Ok(Some(Certificate {
        start,
        entry,
        checksum: optional + 64,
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

/// Copies the program part of `exe` (no payload) to `dest`: the uninstaller. A signature covers the
/// whole setup exe, so the copy's header must stop pointing to it; the copy is unsigned.
pub fn copy_program(exe: &Path, dest: &Path) -> Result<u64> {
    let mut file = File::open(exe)?;
    let total = file.metadata()?.len();
    let signed = certificate(&mut file, total)?;
    let len = match locate(&mut file)? {
        Some(layout) => layout.exe_len,
        None => total,
    };
    file.seek(SeekFrom::Start(0))?;
    let mut target = File::create(dest)?;
    let copied = io::copy(&mut file.take(len), &mut target)?;
    if let Some(c) = signed
        && c.start >= len
    {
        target.seek(SeekFrom::Start(c.entry))?;
        target.write_all(&[0; 8])?;
        target.seek(SeekFrom::Start(c.checksum))?;
        target.write_all(&[0; 4])?;
    }
    Ok(copied)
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

    /// A PE32+ header and nothing else, 256 bytes long.
    fn pe_stub() -> Vec<u8> {
        let mut pe = vec![0u8; 0x200];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3c] = 0x40;
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x58..0x5a].copy_from_slice(&0x20bu16.to_le_bytes());
        pe[0x58 + 108] = 16; // NumberOfRvaAndSizes
        pe
    }

    /// Signs the way signtool does: zeros to an 8-byte boundary, a certificate table, its header entry.
    fn sign(path: &Path) {
        let mut bytes = std::fs::read(path).unwrap();
        bytes.resize(bytes.len().next_multiple_of(8), 0);
        let start = bytes.len() as u32;
        bytes.extend_from_slice(&[0xAA; 64]);
        let entry = 0x58 + 112 + 32;
        bytes[entry..entry + 4].copy_from_slice(&start.to_le_bytes());
        bytes[entry + 4..entry + 8].copy_from_slice(&64u32.to_le_bytes());
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn a_signed_setup_still_finds_its_payload_and_the_copy_drops_the_signature() {
        let dir = scratch("signed");
        // Every length of padding signtool may add.
        for extra in 0..8 {
            let archive = zip_of(&[("c.bin", &b"1234567890"[..extra + 1])]);
            let out = setup_file(&dir, &pe_stub(), &archive);
            sign(&out);
            let payload = Payload::open(&out).unwrap();
            assert_eq!(payload.layout.exe_len, 0x200);
            assert_eq!(payload.layout.payload_len, archive.len() as u64);
            let copy = dir.join("uninstall.exe");
            copy_program(&out, &copy).unwrap();
            assert_eq!(std::fs::read(&copy).unwrap(), pe_stub());
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn hostile_pe_headers_are_not_taken_for_a_signature() {
        let none = |bytes: Vec<u8>| assert!(locate(&mut Cursor::new(bytes)).unwrap().is_none());
        let mut far = pe_stub();
        far[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        none(far);
        let mut past = pe_stub();
        past[0xe8..0xf0].copy_from_slice(&[0xff; 8]);
        none(past);
        none(b"MZ".to_vec());
        // A table at offset 4 leaves no room for a trailer.
        let mut early = pe_stub();
        early[0xe8] = 4;
        early[0xec] = 8;
        none(early);
    }
}
