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

//! Compress (`x2-look-reach-preview.md` 3.5): the choices the sheet offers and the names they
//! make. The archive itself is made by `disk_atlas_lib::archive::write::create` as a transfers
//! job; nothing here touches a disk.

use std::path::PathBuf;

use disk_atlas_lib::archive::WriteFormat;

/// The formats the sheet offers, in its order. The first is the one-click default.
pub const FORMATS: [WriteFormat; 6] = [
    WriteFormat::Zip,
    WriteFormat::SevenZ,
    WriteFormat::Tar,
    WriteFormat::TarGz,
    WriteFormat::TarXz,
    WriteFormat::TarZst,
];

/// The levels the sheet offers: the word and the engine's 0 to 9 level.
pub const LEVELS: [(&str, u8); 4] = [("Store", 0), ("Fast", 1), ("Normal", 6), ("Best", 9)];

/// Plain tar does not compress: no level to choose.
pub fn takes_level(format: WriteFormat) -> bool {
    !matches!(format, WriteFormat::Tar)
}

/// The volume sizes the sheet offers: the label and the bytes (`None`: one file). The sizes are
/// binary (a "700 MB" CD is 700 MiB); "4 GB" is the largest file FAT32 holds, 4 GiB less a byte.
pub const SPLITS: [(&str, Option<u64>); 5] = [
    ("Off", None),
    ("100 MB", Some(100 << 20)),
    ("700 MB", Some(700 << 20)),
    ("1 GB", Some(1 << 30)),
    ("4 GB", Some((4 << 30) - 1)),
];

/// The level of the one-click "Compress to \u{201c}name.zip\u{201d}".
pub const DEFAULT_LEVEL: u8 = 6;

/// Which index of [`LEVELS`] is the default.
pub const DEFAULT_LEVEL_INDEX: usize = 2;

/// Only zip and 7z can be encrypted.
pub fn takes_password(format: WriteFormat) -> bool {
    matches!(format, WriteFormat::Zip | WriteFormat::SevenZ)
}

/// What the sheet hands back when the user presses Compress.
#[derive(Debug, Clone)]
pub struct Request {
    pub format: WriteFormat,
    pub level: u8,
    /// The name as typed, with or without the ending.
    pub name: String,
    pub password: Option<String>,
    /// Volume size in bytes; `None` makes one file.
    pub split: Option<u64>,
}

/// The name the archive starts with, without its ending: a single file's name without its
/// extension, a single folder's whole name, or the name of the folder holding several items.
pub fn default_stem(single: Option<(&str, bool)>, parent_name: Option<&str>) -> String {
    let stem = match single {
        Some((name, true)) => name.to_owned(),
        Some((name, false)) => std::path::Path::new(name).file_stem().map_or_else(
            || name.to_owned(),
            |stem| stem.to_string_lossy().into_owned(),
        ),
        None => parent_name.unwrap_or_default().to_owned(),
    };
    if stem.trim().is_empty() {
        "Archive".to_owned()
    } else {
        stem
    }
}

/// Longest name taken from the sheet, in characters (the host's limit is in bytes; this leaves
/// room for the ending).
const MAX_NAME_CHARS: usize = 120;

/// The file name for what the user typed: characters a host refuses in a name (and so any path
/// separator) become `_`, the ending of `format` is added unless it is already there, and a name
/// with nothing in it becomes "Archive".
pub fn file_name(typed: &str, format: WriteFormat) -> String {
    let ending = format!(".{}", format.extension());
    let typed: String = typed
        .trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let stem = if typed.to_ascii_lowercase().ends_with(&ending) {
        &typed[..typed.len() - ending.len()]
    } else {
        &typed
    };
    let stem = stem.trim().trim_matches('.');
    let stem = if stem.is_empty() { "Archive" } else { stem };
    // Windows maps CON, NUL, COM1 and the rest to devices whatever the ending: keep them names.
    if is_device_name(stem) {
        return format!("_{stem}{ending}");
    }
    format!("{stem}{ending}")
}

/// A name Windows reads as a device ("CON", "nul", "COM1", "LPT9"), checked on the part before
/// the first dot, as Windows does.
fn is_device_name(stem: &str) -> bool {
    let base = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base
                .as_bytes()
                .get(3)
                .is_some_and(|digit| (b'1'..=b'9').contains(digit)))
}

/// The name a new archive made from files dropped onto `archive` starts with: the archive's own
/// name without its ending (".tar.gz" counts as one), so the writer's free-name rule offers
/// "name (2)" beside it.
pub fn archive_stem(archive: &std::path::Path) -> String {
    let name = archive
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    let cut = [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"]
        .iter()
        .find(|ending| lower.ends_with(*ending))
        .map(|ending| name.len() - ending.len())
        .or_else(|| name.rfind('.').filter(|&dot| dot > 0));
    let stem = cut.and_then(|cut| name.get(..cut)).unwrap_or(&name);
    if stem.trim().is_empty() {
        "Archive".to_owned()
    } else {
        stem.to_owned()
    }
}

/// The archive's path: beside the first item.
pub fn destination(items: &[PathBuf], name: &str) -> Option<PathBuf> {
    items.first()?.parent().map(|dir| dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_on_archive_names_the_new_one() {
        use std::path::Path;
        assert_eq!(archive_stem(Path::new("C:/a/photos.zip")), "photos");
        assert_eq!(archive_stem(Path::new("C:/a/src.TAR.GZ")), "src");
        assert_eq!(archive_stem(Path::new("C:/a/.zip")), ".zip");
        assert_eq!(archive_stem(Path::new("C:/a/ü.tar.zst")), "ü");
    }

    #[test]
    fn device_names_stay_names() {
        assert_eq!(file_name("CON", WriteFormat::Zip), "_CON.zip");
        assert_eq!(file_name("nul.tar.gz", WriteFormat::TarGz), "_nul.tar.gz");
        assert_eq!(file_name("com1", WriteFormat::SevenZ), "_com1.7z");
        assert_eq!(file_name("COM0", WriteFormat::Zip), "COM0.zip");
        assert_eq!(file_name("console", WriteFormat::Zip), "console.zip");
    }

    #[test]
    fn plain_tar_has_no_level_and_every_format_has_its_ending() {
        assert!(!takes_level(WriteFormat::Tar) && takes_level(WriteFormat::TarXz));
        assert_eq!(file_name("a", WriteFormat::TarXz), "a.tar.xz");
        assert_eq!(file_name("a.tar", WriteFormat::Tar), "a.tar");
        // Each size is above the engine minimum and FAT32 can hold a volume.
        for (_, size) in SPLITS.iter().filter_map(|(w, s)| s.map(|s| (w, s))) {
            assert!(size >= disk_atlas_lib::archive::MIN_SPLIT);
        }
        assert_eq!(SPLITS[4].1, Some(u64::from(u32::MAX)));
    }

    #[test]
    fn the_default_name_follows_the_selection() {
        assert_eq!(
            default_stem(Some(("report.final.pdf", false)), None),
            "report.final"
        );
        assert_eq!(default_stem(Some(("my.project", true)), None), "my.project");
        assert_eq!(default_stem(None, Some("Downloads")), "Downloads");
        assert_eq!(default_stem(None, None), "Archive");
        // The ending follows the format, once.
        assert_eq!(file_name("a", WriteFormat::Zip), "a.zip");
        assert_eq!(file_name("a.ZIP", WriteFormat::Zip), "a.zip");
        assert_eq!(file_name("a.zip", WriteFormat::TarGz), "a.zip.tar.gz");
        assert_eq!(file_name("  ", WriteFormat::SevenZ), "Archive.7z");
        // A name never leaves the folder it is made in.
        assert_eq!(file_name("../a/b", WriteFormat::Zip), "_a_b.zip");
        assert!(takes_password(WriteFormat::SevenZ) && !takes_password(WriteFormat::TarZst));
    }
}
