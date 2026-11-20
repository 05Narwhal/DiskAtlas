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

//! `disk-atlas-pack <setup.exe> <stage-dir> <out.exe>`: zips every file under `stage-dir` (zstd)
//! and appends the archive to a copy of `setup.exe`. Run by `tools/package-windows.ps1`.

#![allow(clippy::print_stderr)]

#[allow(dead_code)]
#[path = "../payload.rs"]
mod payload;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

fn collect(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, String)>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect(&path, base, out)?;
        } else {
            let relative = path
                .strip_prefix(base)?
                .to_string_lossy()
                .replace('\\', "/");
            out.push((path, relative));
        }
    }
    Ok(())
}

fn pack(setup: &Path, stage: &Path, out: &Path) -> Result<()> {
    let mut files = Vec::new();
    collect(stage, stage, &mut files)?;
    if files.is_empty() {
        bail!("{} has no files", stage.display());
    }
    let archive_path = out.with_extension("payload.tmp");
    let mut writer = zip::ZipWriter::new(File::create(&archive_path)?);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Zstd)
        .compression_level(Some(9))
        .large_file(true);
    for (path, name) in &files {
        writer.start_file(name, options)?;
        io::copy(&mut File::open(path)?, &mut writer).with_context(|| name.clone())?;
    }
    writer.finish()?;
    payload::append(setup, &archive_path, out)?;
    fs::remove_file(&archive_path).ok();
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [setup, stage, out] = args.as_slice() else {
        eprintln!("usage: disk-atlas-pack <setup.exe> <stage-dir> <out.exe>");
        return ExitCode::from(2);
    };
    match pack(Path::new(setup), Path::new(stage), Path::new(out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pack failed: {error:#}");
            ExitCode::FAILURE
        }
    }
}
