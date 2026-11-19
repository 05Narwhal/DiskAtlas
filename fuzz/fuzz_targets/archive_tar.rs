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

//! Fuzzes opening a tar archive (plain or compressed) and reading its entries.
//!
//! The input is the archive. It is opened through a memory source, every entry
//! listed, and every file opened and read up to a small byte budget. Errors are
//! fine; a panic is the bug.

#![no_main]

use std::sync::Arc;

use disk_atlas_lib::archive::{ArchiveFs, ArchiveOptions};
use disk_atlas_lib::fs::{DirBatch, DirProgress, FileSystem, NodeId, NodeKind, Stream};
use disk_atlas_lib::io::block::{BlockSource, MemSource};
use libfuzzer_sys::fuzz_target;

const MAX_ENTRIES: usize = 2000;
const MAX_DEPTH: usize = 16;
const READ_LIMIT: u64 = 256 * 1024;

fuzz_target!(|data: &[u8]| {
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(data));
    let Ok(fs) = ArchiveFs::open(source, "fuzz.tar.gz", ArchiveOptions::default()) else {
        return;
    };
    let mut budget = MAX_ENTRIES;
    walk(&*fs, fs.root(), 0, &mut budget);
});

fn walk(fs: &ArchiveFs, dir: NodeId, depth: usize, budget: &mut usize) {
    let Ok(mut stream) = fs.read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    let mut batch = DirBatch::new();
    loop {
        batch.clear();
        let progress = stream.next_batch(&mut batch, 64);
        for entry in batch.iter() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let _ = fs.metadata(entry.node);
            let _ = fs.lookup(dir, entry.name);
            match entry.kind {
                NodeKind::Directory => subdirs.push(entry.node),
                NodeKind::File => read_some(fs, entry.node),
                _ => {}
            }
        }
        match progress {
            Ok(DirProgress::More) => {}
            Ok(DirProgress::Done) | Err(_) => break,
        }
    }
    if depth < MAX_DEPTH {
        for sub in subdirs {
            walk(fs, sub, depth + 1, budget);
        }
    }
}

fn read_some(fs: &ArchiveFs, node: NodeId) {
    let Ok(content) = fs.open(node, Stream::Data) else {
        return;
    };
    let n = usize::try_from(content.len().min(READ_LIMIT)).unwrap_or(0);
    let mut buf = vec![0u8; n];
    let _ = content.read_at(0, &mut buf);
}
