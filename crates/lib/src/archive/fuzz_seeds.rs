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

//! Builds small valid archives (with the `zip` and `tar` writers, nothing
//! checked in) for the fuzz targets and the tests, and writes them out as
//! seeds.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;

use super::{ArchiveFs, ArchiveOptions};
use crate::fs::FileSystem;
use crate::io::block::MemSource;

/// Writer options for one zip entry.
fn zip_options(method: zip::CompressionMethod) -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default().compression_method(method)
}

/// A zip with a stored file, a deflated file and a folder.
pub(super) fn zip_sample() -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file("stored.txt", zip_options(zip::CompressionMethod::Stored))
        .unwrap();
    w.write_all(b"stored bytes").unwrap();
    w.add_directory("dir/", zip_options(zip::CompressionMethod::Stored))
        .unwrap();
    w.start_file(
        "dir/deflated.txt",
        zip_options(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    w.write_all(&b"deflated text ".repeat(200)).unwrap();
    w.finish().unwrap().into_inner()
}

/// A zip with a large-file entry written the zip64 way.
pub(super) fn zip64_sample() -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    w.start_file(
        "big.bin",
        zip_options(zip::CompressionMethod::Stored).large_file(true),
    )
    .unwrap();
    w.write_all(b"zip64 entry").unwrap();
    w.finish().unwrap().into_inner()
}

/// A 7z written with `sevenz-rust2`. Names ending in `/` are folders. `solid`
/// packs all files into one folder (block). `password` is `(password,
/// encrypt_header)`; the data is then AES-encrypted.
pub(super) fn sevenz_of(
    files: &[(&str, &[u8])],
    solid: bool,
    password: Option<(&str, bool)>,
) -> Vec<u8> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, Password, SourceReader};

    let mut w = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    if let Some((pw, encrypt_header)) = password {
        w.set_content_methods(vec![
            AesEncoderOptions::new(Password::new(pw)).into(),
            Lzma2Options::from_level(1).into(),
        ]);
        w.set_encrypt_header(encrypt_header);
    } else {
        w.set_content_methods(vec![Lzma2Options::from_level(1).into()]);
    }
    if solid {
        let entries: Vec<ArchiveEntry> = files
            .iter()
            .map(|(name, _)| ArchiveEntry::new_file(name))
            .collect();
        let readers: Vec<SourceReader<&[u8]>> = files
            .iter()
            .map(|(_, data)| SourceReader::from(*data))
            .collect();
        w.push_archive_entries(entries, readers).unwrap();
    } else {
        for (name, data) in files {
            if let Some(dir) = name.strip_suffix('/') {
                w.push_archive_entry(ArchiveEntry::new_directory(dir), None::<&[u8]>)
                    .unwrap();
            } else {
                w.push_archive_entry(ArchiveEntry::new_file(name), Some(*data))
                    .unwrap();
            }
        }
    }
    w.finish().unwrap().into_inner()
}

/// A small non-solid 7z: a folder, two files and an empty file.
pub(super) fn sevenz_sample() -> Vec<u8> {
    sevenz_of(
        &[
            ("dir/", b""),
            ("dir/a.txt", b"hello 7z"),
            ("b.bin", &[7u8; 700]),
            ("empty", b""),
        ],
        false,
        None,
    )
}

/// A 7z with three files in one folder.
pub(super) fn sevenz_solid_sample() -> Vec<u8> {
    sevenz_of(
        &[
            ("one.txt", b"first file"),
            ("two.txt", &b"second file "[..].repeat(50)),
            ("three.txt", b"third file"),
        ],
        true,
        None,
    )
}

/// A 7z whose data and header are AES-encrypted with the password `secret`.
pub(super) fn sevenz_encrypted_sample() -> Vec<u8> {
    sevenz_of(
        &[("secret.txt", b"classified")],
        false,
        Some(("secret", true)),
    )
}

/// One tar entry with a name written straight into the header, so names a
/// well-behaved writer refuses (`..`, drive letters) can be tested.
pub(super) fn raw_entry(builder: &mut tar::Builder<Vec<u8>>, name: &[u8], data: &[u8]) {
    let mut header = tar::Header::new_gnu();
    header.as_old_mut().name[..name.len()].copy_from_slice(name);
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(1_700_000_000);
    header.set_entry_type(tar::EntryType::Regular);
    header.set_cksum();
    builder.append(&header, data).unwrap();
}

pub(super) fn tar_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for (name, data) in entries {
        raw_entry(&mut b, name.as_bytes(), data);
    }
    b.into_inner().unwrap()
}

/// A tar with a folder, files and a symlink.
pub(super) fn tar_sample() -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    let mut dir = tar::Header::new_gnu();
    dir.set_entry_type(tar::EntryType::Directory);
    dir.set_size(0);
    dir.set_mode(0o755);
    b.append_data(&mut dir, "d/", &b""[..]).unwrap();
    for (name, data) in [("d/a.txt", &b"hello tar"[..]), ("b.bin", &[7u8; 700][..])] {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(1_700_000_000);
        b.append_data(&mut h, name, data).unwrap();
    }
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    b.append_link(&mut link, "link", "d/a.txt").unwrap();
    b.into_inner().unwrap()
}

pub(super) fn gzip(data: &[u8], file_name: Option<&str>) -> Vec<u8> {
    let mut builder = flate2::GzBuilder::new();
    if let Some(name) = file_name {
        builder = builder.filename(name);
    }
    let mut enc = builder.write(Vec::new(), flate2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

pub(super) fn targz_sample() -> Vec<u8> {
    gzip(&tar_sample(), None)
}

/// RAR seeds: libarchive's own test files (RAR4 compressed, RAR5 stored, compressed and solid).
#[cfg(feature = "rar")]
pub(super) fn rar_seeds() -> [(&'static str, &'static [u8]); 4] {
    [
        (
            "archive-rar4.rar",
            include_bytes!("fixtures/rar/rar_compress_normal.rar"),
        ),
        (
            "archive-rar5-stored.rar",
            include_bytes!("fixtures/rar/rar5_stored.rar"),
        ),
        (
            "archive-rar5-compressed.rar",
            include_bytes!("fixtures/rar/rar5_compressed.rar"),
        ),
        (
            "archive-rar5-solid.rar",
            include_bytes!("fixtures/rar/rar5_multiple_files_solid.rar"),
        ),
    ]
}

/// Opens bytes as an archive with default options.
pub(super) fn open_bytes(bytes: Vec<u8>, name: &str) -> crate::error::Result<Arc<ArchiveFs>> {
    ArchiveFs::open(
        Arc::new(MemSource::new(bytes)),
        name,
        ArchiveOptions::default(),
    )
}

/// Writes the seeds into `$DISK_ATLAS_FUZZ_SEEDS/archive_zip`, `archive_tar`,
/// `archive_7z` and `archive_rar` (the encrypted seed's password is `secret`). Run with
/// `cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes files; run by the fuzz CI job"]
fn write_fuzz_seeds() {
    let Some(root) = std::env::var_os("DISK_ATLAS_FUZZ_SEEDS") else {
        return;
    };
    let root = Path::new(&root);
    let zip_dir = root.join("archive_zip");
    let tar_dir = root.join("archive_tar");
    let sevenz_dir = root.join("archive_7z");
    let rar_dir = root.join("archive_rar");
    for dir in [&zip_dir, &tar_dir, &sevenz_dir, &rar_dir] {
        fs::create_dir_all(dir).expect("create seed directory");
    }
    fs::write(zip_dir.join("archive-basic.zip"), zip_sample()).unwrap();
    fs::write(zip_dir.join("archive-zip64.zip"), zip64_sample()).unwrap();
    fs::write(sevenz_dir.join("archive-basic.7z"), sevenz_sample()).unwrap();
    fs::write(sevenz_dir.join("archive-solid.7z"), sevenz_solid_sample()).unwrap();
    fs::write(
        sevenz_dir.join("archive-encrypted.7z"),
        sevenz_encrypted_sample(),
    )
    .unwrap();
    #[cfg(feature = "rar")]
    for (name, bytes) in rar_seeds() {
        fs::write(rar_dir.join(name), bytes).unwrap();
    }
    fs::write(tar_dir.join("archive-plain.tar"), tar_sample()).unwrap();
    fs::write(tar_dir.join("archive-plain.tar.gz"), targz_sample()).unwrap();
    fs::write(
        tar_dir.join("archive-single.gz"),
        gzip(b"single file", Some("one.txt")),
    )
    .unwrap();
}

/// Every seed opens and lists its root, so the targets start on the valid path.
#[test]
fn seeds_are_valid() {
    for (name, bytes) in [
        ("a.zip", zip_sample()),
        ("b.zip", zip64_sample()),
        ("c.tar", tar_sample()),
        ("d.tar.gz", targz_sample()),
        ("e.gz", gzip(b"x", Some("one.txt"))),
    ] {
        let fs = open_bytes(bytes, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(fs.read_dir(fs.root()).is_ok(), "{name}");
    }
    #[cfg(feature = "rar")]
    for (name, bytes) in rar_seeds() {
        let fs = open_bytes(bytes.to_vec(), name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(fs.read_dir(fs.root()).is_ok(), "{name}");
    }
}
