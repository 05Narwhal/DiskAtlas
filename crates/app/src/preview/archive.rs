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

//! An archive file of the host as the list of what it holds at its top level
//! (`x2-look-reach-preview.md` 3.5): names, sizes and folders, as text. An encrypted archive says
//! so and never asks for a password here.

use std::sync::atomic::AtomicBool;

use anyhow::bail;
use disk_atlas_lib::archive::{ArchiveFs, ArchiveOptions, detect};
use disk_atlas_lib::error::Error;
use disk_atlas_lib::fs::{DirBatch, DirProgress, FileSystem, NodeKind, Stream};
use disk_atlas_lib::io::block::BlockSource;

use super::{Content, PreviewProvider, Sniff, Subject, TextPreview};
use crate::format;
use crate::state::archives::is_archive_name;

/// Most entries listed; the line after them says how many more there are.
const MAX_LISTED: usize = 2000;

/// The provider.
pub struct ArchiveProvider;

impl PreviewProvider for ArchiveProvider {
    fn name(&self) -> &'static str {
        "archive"
    }

    fn accepts(&self, subject: &Subject, sniff: &Sniff) -> bool {
        subject.host_path.is_some()
            && is_archive_name(&subject.name)
            && detect(&sniff.head, &subject.name).is_some()
    }

    fn load(
        &self,
        subject: &Subject,
        _sniff: &Sniff,
        _source: &dyn BlockSource,
        _cancel: &AtomicBool,
    ) -> anyhow::Result<Option<Content>> {
        let source = subject.fs.open(subject.node, Stream::Data)?;
        let archive = match ArchiveFs::open(source, &subject.name, ArchiveOptions::default()) {
            Ok(archive) => archive,
            Err(Error::PasswordRequired | Error::WrongPassword) => {
                return Ok(Some(Content::Text(TextPreview::new(
                    "Encrypted archive".to_owned(),
                    "UTF-8",
                    false,
                ))));
            }
            Err(Error::Unsupported(what)) if what.contains("RAR") => {
                bail!("This RAR archive is not supported: {what}.");
            }
            Err(error) => bail!("This archive could not be read ({error})."),
        };
        let mut folders: Vec<(String, u64)> = Vec::new();
        let mut files: Vec<(String, u64)> = Vec::new();
        let mut total = 0usize;
        let mut stream = archive.read_dir(archive.root())?;
        let mut batch = DirBatch::new();
        loop {
            batch.clear();
            let progress = stream.next_batch(&mut batch, 512)?;
            for entry in batch.iter() {
                total = total.saturating_add(1);
                if folders.len() + files.len() >= MAX_LISTED {
                    continue;
                }
                let size = entry.size.unwrap_or(0);
                if entry.kind == NodeKind::Directory {
                    folders.push((entry.name.to_owned(), size));
                } else {
                    files.push((entry.name.to_owned(), size));
                }
            }
            if matches!(progress, DirProgress::Done) {
                break;
            }
        }
        Ok(Some(Content::Text(TextPreview::new(
            listing_text(
                &subject.name,
                archive.format().name(),
                folders,
                files,
                total,
            ),
            "UTF-8",
            false,
        ))))
    }
}

/// The text: a heading, then folders first, then files with their sizes, in name order.
fn listing_text(
    name: &str,
    format: &str,
    mut folders: Vec<(String, u64)>,
    mut files: Vec<(String, u64)>,
    total: usize,
) -> String {
    folders.sort_by_key(|(name, _)| name.to_lowercase());
    files.sort_by_key(|(name, _)| name.to_lowercase());
    let mut text = format!(
        "{name}  \u{00b7}  {format}  \u{00b7}  {}\n\n",
        format::items(total)
    );
    let listed = folders.len() + files.len();
    for (folder, _) in &folders {
        text.push_str(folder);
        text.push_str("/\n");
    }
    for (file, size) in &files {
        text.push_str(&format!("{file}  \u{00b7}  {}\n", format::size(*size)));
    }
    if total > listed {
        text.push_str(&format!(
            "\n\u{2026} and {} more\n",
            format::grouped((total - listed) as u64)
        ));
    }
    text.trim_end().to_owned()
}
