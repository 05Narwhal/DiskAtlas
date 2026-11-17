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

//! Compress to ZIP (`x1-explorer-parity.md` 3.3): the selection goes into a new archive beside
//! the first item. Links are stored as the file or folder they are not: they are skipped, so an
//! archive never follows a link out of the tree. Run off the UI thread.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

/// Most entries one archive takes; more is refused before any work.
const MAX_ENTRIES: usize = 500_000;

/// The archive's name: the single item's name, or the folder's for several; always new.
pub fn archive_path(items: &[PathBuf]) -> Option<PathBuf> {
    let first = items.first()?;
    let dir = first.parent()?;
    let stem = if items.len() == 1 {
        first.file_stem()?.to_string_lossy().into_owned()
    } else {
        dir.file_name().map_or_else(
            || "Archive".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        )
    };
    let name = super::unique_name(dir, &format!("{stem}.zip"));
    Some(dir.join(name))
}

/// Collects `(path on disk, name in the archive)`, folders as `name/`. Skips links.
fn collect(root: &Path, base: &Path, out: &mut Vec<(PathBuf, String, bool)>) -> io::Result<()> {
    let meta = root.symlink_metadata()?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let rel = root.strip_prefix(base).unwrap_or(root);
    let name = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if out.len() >= MAX_ENTRIES {
        return Err(io::Error::other(
            "There are too many files for one archive.",
        ));
    }
    if meta.is_dir() {
        out.push((root.to_path_buf(), format!("{name}/"), true));
        let mut kids: Vec<PathBuf> = std::fs::read_dir(root)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        kids.sort();
        for kid in kids {
            collect(&kid, base, out)?;
        }
    } else {
        out.push((root.to_path_buf(), name, false));
    }
    Ok(())
}

/// Writes `items` (all in one folder) to `archive`. On any error the half-written file is
/// removed. Returns the number of files stored.
pub fn compress(items: &[PathBuf], archive: &Path) -> io::Result<usize> {
    let base = items
        .first()
        .and_then(|p| p.parent())
        .ok_or_else(|| io::Error::other("Nothing to compress."))?;
    let mut entries = Vec::new();
    for item in items {
        collect(item, base, &mut entries)?;
        // The archive may sit in the tree being read: never store it in itself.
    }
    entries.retain(|(path, _, _)| path != archive);
    let result = write_archive(&entries, archive);
    if result.is_err() {
        let _ = std::fs::remove_file(archive);
    }
    result
}

fn write_archive(entries: &[(PathBuf, String, bool)], archive: &Path) -> io::Result<usize> {
    let mut zip = zip::ZipWriter::new(File::create(archive)?);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    let mut files = 0;
    for (path, name, dir) in entries {
        if *dir {
            zip.add_directory(name.as_str(), options)
                .map_err(io::Error::other)?;
        } else {
            zip.start_file(name.as_str(), options)
                .map_err(io::Error::other)?;
            io::copy(&mut File::open(path)?, &mut zip)?;
            files += 1;
        }
    }
    zip.finish().map_err(io::Error::other)?.flush()?;
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zips_a_tree_and_picks_a_new_name() {
        let dir = std::env::temp_dir().join(format!("da-zip-{}", std::process::id()));
        let tree = dir.join("docs");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("a.txt"), b"hello hello hello").unwrap();
        std::fs::write(tree.join("sub").join("b.txt"), b"b").unwrap();
        let archive = archive_path(std::slice::from_ref(&tree)).unwrap();
        assert_eq!(archive, dir.join("docs.zip"));
        assert_eq!(compress(std::slice::from_ref(&tree), &archive).unwrap(), 2);
        let mut read = zip::ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        let mut names: Vec<String> = (0..read.len())
            .map(|i| read.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["docs/", "docs/a.txt", "docs/sub/", "docs/sub/b.txt"]
        );
        // The name is taken now, so the next archive gets another.
        assert_ne!(archive_path(&[tree]).unwrap(), archive);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failure_leaves_no_half_archive() {
        let dir = std::env::temp_dir().join(format!("da-zip-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("x.zip");
        assert!(compress(&[dir.join("missing")], &archive).is_err());
        assert!(!archive.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
