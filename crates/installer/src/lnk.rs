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

//! Writes a Windows shortcut (`.lnk`) as bytes, with no COM and no `unsafe`.
//!
//! The format is [MS-SHLLINK]. The shell resolves a shortcut from its target ID list (a chain of
//! shell items: This PC, the drive, each folder, the file), so the link carries one, built the way
//! `mslnk` builds it (found by experiment: a LinkInfo-only link reads back with an empty target and
//! does not launch). It also carries a LinkInfo block with the local path, in ANSI and in Unicode,
//! and the Unicode strings of the optional StringData: description, working folder and icon. Explorer reads such a file like any other shortcut. The real check is in the install
//! test of `tools/package-windows.ps1`, which reads a written link back through `WScript.Shell`.

use std::path::Path;

/// What a shortcut points at.
pub struct Shortcut<'a> {
    /// The program.
    pub target: &'a Path,
    /// The working folder.
    pub working_dir: &'a Path,
    /// The tooltip.
    pub description: &'a str,
    /// The file that holds the icon (resource 0), usually the program.
    pub icon: &'a Path,
}

const HAS_ID_LIST: u32 = 0x1;
const HAS_LINK_INFO: u32 = 0x2;
const HAS_NAME: u32 = 0x4;
const HAS_WORKING_DIR: u32 = 0x10;
const HAS_ICON_LOCATION: u32 = 0x40;
const IS_UNICODE: u32 = 0x80;

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A counted UTF-16 string, as StringData has them (no terminator).
fn counted(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(usize::from(u16::MAX)).collect();
    out.extend_from_slice(&(units.len() as u16).to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn ansi(text: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = text
        .chars()
        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
        .collect();
    bytes.push(0);
    bytes
}

/// One file-system shell item: a folder (`dir`) or a file, with its long name.
fn file_item(name: &str, dir: bool) -> Vec<u8> {
    let ascii = name.is_ascii();
    let kind: u8 = match (dir, ascii) {
        (true, true) => 0x31,
        (true, false) => 0x35,
        (false, true) => 0x32,
        (false, false) => 0x36,
    };
    let short: Vec<u8> = if ascii {
        let mut bytes = name.as_bytes().to_vec();
        bytes.push(0);
        bytes
    } else {
        utf16z(name)
    };
    let wide = utf16z(name);
    // Extension block 0xBEEF0004: 22 bytes of fixed fields, the wide name, the offset back.
    let block_len = 24 + wide.len();
    let total = 14 + short.len() + block_len;
    let mut item = Vec::with_capacity(total);
    item.extend_from_slice(&(total as u16).to_le_bytes());
    item.push(kind);
    item.push(0);
    item.extend_from_slice(&[0u8; 8]); // file size, modified time
    item.extend_from_slice(&(if dir { 0x10u16 } else { 0x20u16 }).to_le_bytes());
    item.extend_from_slice(&short);
    item.extend_from_slice(&(block_len as u16).to_le_bytes());
    item.extend_from_slice(&8u16.to_le_bytes()); // version
    item.extend_from_slice(&0xBEEF_0004u32.to_le_bytes());
    item.extend_from_slice(&[0u8; 8]); // created, accessed
    item.extend_from_slice(&0x2Au16.to_le_bytes());
    item.extend_from_slice(&[0u8; 4]);
    item.extend_from_slice(&wide);
    item.extend_from_slice(&0x14u16.to_le_bytes());
    item
}

/// The target ID list for an absolute `X:olderile` path; `None` for any other form (a share).
fn id_list(target: &str) -> Option<Vec<u8>> {
    let mut parts = target.split('\\');
    let drive = parts.next()?;
    let mut letters = drive.chars();
    let letter = letters.next().filter(char::is_ascii_alphabetic)?;
    if letters.as_str() != ":" {
        return None;
    }
    let names: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    if names.is_empty() {
        return None;
    }
    let mut items: Vec<Vec<u8>> = Vec::new();
    // This PC.
    items.push(vec![
        0x14, 0x00, 0x1F, 0x50, 0xE0, 0x4F, 0xD0, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD8, 0x08,
        0x00, 0x2B, 0x30, 0x30, 0x9D,
    ]);
    // The drive: 25 bytes, the drive root (such as `C:\`) and padding.
    let mut drive_item = vec![0u8; 25];
    drive_item[0] = 0x19;
    drive_item[2] = 0x2F;
    drive_item[3] = letter.to_ascii_uppercase() as u8;
    drive_item[4] = b':';
    drive_item[5] = b'\\';
    items.push(drive_item);
    let last = names.len() - 1;
    for (index, name) in names.iter().enumerate() {
        items.push(file_item(name, index != last));
    }
    let size: usize = items.iter().map(Vec::len).sum::<usize>() + 2;
    let mut out = Vec::with_capacity(size + 2);
    out.extend_from_slice(&(u16::try_from(size).ok()?).to_le_bytes());
    for item in items {
        out.extend_from_slice(&item);
    }
    out.extend_from_slice(&[0, 0]);
    Some(out)
}

/// The bytes of the `.lnk` file.
pub fn encode(link: &Shortcut<'_>) -> Vec<u8> {
    let target = link.target.to_string_lossy();
    let mut out = Vec::new();
    // ShellLinkHeader (76 bytes).
    push_u32(&mut out, 0x4C);
    out.extend_from_slice(&[
        0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ]);
    let ids = id_list(&target);
    let mut flags = HAS_LINK_INFO | HAS_NAME | HAS_WORKING_DIR | HAS_ICON_LOCATION | IS_UNICODE;
    if ids.is_some() {
        flags |= HAS_ID_LIST;
    }
    push_u32(&mut out, flags);
    push_u32(&mut out, 0x20); // FILE_ATTRIBUTE_ARCHIVE
    out.extend_from_slice(&[0u8; 24]); // creation, access, write time
    push_u32(&mut out, 0); // file size
    push_u32(&mut out, 0); // icon index
    push_u32(&mut out, 1); // SW_SHOWNORMAL
    out.extend_from_slice(&[0u8; 2 + 2 + 4 + 4]); // hot key and three reserved fields

    if let Some(ids) = &ids {
        out.extend_from_slice(ids);
    }

    // LinkInfo.
    let base_ansi = ansi(&target);
    let suffix_ansi = [0u8];
    let base_unicode = utf16z(&target);
    let suffix_unicode = [0u8, 0u8];
    let volume_id_len: u32 = 17;
    let header_len: u32 = 0x24;
    let base_off = header_len + volume_id_len;
    let suffix_off = base_off + base_ansi.len() as u32;
    let base_unicode_off = suffix_off + suffix_ansi.len() as u32;
    let suffix_unicode_off = base_unicode_off + base_unicode.len() as u32;
    let total = suffix_unicode_off + suffix_unicode.len() as u32;
    push_u32(&mut out, total);
    push_u32(&mut out, header_len);
    push_u32(&mut out, 1); // VolumeIDAndLocalBasePath
    push_u32(&mut out, header_len); // VolumeIDOffset
    push_u32(&mut out, base_off);
    push_u32(&mut out, 0); // CommonNetworkRelativeLinkOffset
    push_u32(&mut out, suffix_off);
    push_u32(&mut out, base_unicode_off);
    push_u32(&mut out, suffix_unicode_off);
    // VolumeID: fixed drive, no serial, empty label.
    push_u32(&mut out, volume_id_len);
    push_u32(&mut out, 3);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0x10);
    out.push(0);
    out.extend_from_slice(&base_ansi);
    out.extend_from_slice(&suffix_ansi);
    out.extend_from_slice(&base_unicode);
    out.extend_from_slice(&suffix_unicode);

    // StringData, in the order the format fixes: name, working directory, icon.
    counted(&mut out, link.description);
    counted(&mut out, &link.working_dir.to_string_lossy());
    counted(&mut out, &link.icon.to_string_lossy());
    // TerminalBlock.
    push_u32(&mut out, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn the_header_and_link_info_are_consistent() {
        let bytes = encode(&Shortcut {
            target: Path::new(r"C:\Program Files\Disk Atlas\disk-atlas.exe"),
            working_dir: Path::new(r"C:\Program Files\Disk Atlas"),
            description: "Disk Atlas",
            icon: Path::new(r"C:\Program Files\Disk Atlas\disk-atlas.exe"),
        });
        assert_eq!(u32_at(&bytes, 0), 0x4C);
        assert_eq!(bytes[4], 0x01);
        let ids = usize::from(u16::from_le_bytes([bytes[76], bytes[77]]));
        assert_eq!(bytes[20] & 1, 1, "has an ID list");
        let info = 76 + 2 + ids;
        let size = u32_at(&bytes, info) as usize;
        // Every offset the LinkInfo gives stays inside it.
        for field in [16, 24, 28, 32] {
            assert!((u32_at(&bytes, info + field) as usize) < size);
        }
        let base = info + u32_at(&bytes, info + 16) as usize;
        let text = &bytes[base..base + 4];
        assert_eq!(text, b"C:\\P");
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);
    }

    /// Writes `%TEMP%\da-sample.lnk` (to notepad) for the manual check in the install test: read it
    /// back with `WScript.Shell` and launch it. Run with `-- --ignored`.
    #[test]
    #[ignore = "writes a file to the temp folder; for the manual shortcut check"]
    fn write_sample_for_manual_check() {
        let notepad = Path::new(r"C:\Windows\System32\notepad.exe");
        let bytes = encode(&Shortcut {
            target: notepad,
            working_dir: Path::new(r"C:\Windows\System32"),
            description: "Sample",
            icon: notepad,
        });
        std::fs::write(std::env::temp_dir().join("da-sample.lnk"), bytes).unwrap();
    }
}
