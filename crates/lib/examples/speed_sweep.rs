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

//! Timings for the Y1 S4 speed sweep: one command per long task, one line
//! of output, so the numbers can be set against `performance.md`.
//!
//! ```text
//! cargo run --release -p disk-atlas-lib --example speed_sweep -- list  <folder>
//! cargo run --release -p disk-atlas-lib --example speed_sweep -- sizes <folder>
//! cargo run --release -p disk-atlas-lib --example speed_sweep -- index <folder>
//! cargo run --release -p disk-atlas-lib --example speed_sweep -- copy  <folder> <dest>
//! cargo run --release -p disk-atlas-lib --example speed_sweep -- hfs   <image>  <dest>
//! cargo run --release -p disk-atlas-lib --example speed_sweep -- archive <file> <dest>
//! ```
//!
//! `copy` and `hfs` write into `<dest>` (a new folder is made inside it).

// A command line tool: printing is its job.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use disk_atlas_lib::archive::{ArchiveFs, ArchiveOptions};
use disk_atlas_lib::extract::{CopyEvent, CopyOptions, Item, copy_out};
use disk_atlas_lib::fs::native::NativeFs;
use disk_atlas_lib::fs::probe::{self, Mount};
use disk_atlas_lib::fs::{DirBatch, DirProgress, FileSystem};
use disk_atlas_lib::image;
use disk_atlas_lib::io::block::BlockSource;
use disk_atlas_lib::io::cache::{CachedSource, ChunkCache};
use disk_atlas_lib::search::build;
use disk_atlas_lib::sizes::host::{HostSizes, Priority, SizeState};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// Lists the root of `fs` to the end; returns (entries, first page ms, total ms, items).
fn list_root(fs: &dyn FileSystem) -> (usize, f64, f64, Vec<Item>) {
    let t = Instant::now();
    let mut stream = fs.read_dir(fs.root()).expect("read_dir");
    let (mut count, mut first, mut items) = (0usize, None, Vec::new());
    loop {
        let mut batch = DirBatch::new();
        let progress = stream.next_batch(&mut batch, 512).expect("next_batch");
        first.get_or_insert_with(|| ms(t));
        count += batch.len();
        items.extend(batch.iter().map(|e| Item {
            node: e.node,
            name: e.name.to_owned(),
        }));
        if progress == DirProgress::Done {
            break;
        }
    }
    (count, first.unwrap_or(0.0), ms(t), items)
}

fn copy_all(fs: &dyn FileSystem, items: &[Item], dest: &Path) {
    let cancel = AtomicBool::new(false);
    let t = Instant::now();
    let summary = copy_out(
        fs,
        items,
        dest,
        &CopyOptions::default(),
        &cancel,
        &mut |_: CopyEvent<'_>| {},
    )
    .expect("copy_out");
    let secs = t.elapsed().as_secs_f64();
    println!(
        "copy: files={} folders={} bytes={} failed={} {:.2} s = {:.0} MB/s, {:.0} files/s",
        summary.files,
        summary.folders,
        summary.bytes,
        summary.failed,
        secs,
        summary.bytes as f64 / 1e6 / secs,
        summary.files as f64 / secs
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, path) = match (args.first(), args.get(1)) {
        (Some(c), Some(p)) => (c.as_str(), PathBuf::from(p)),
        _ => {
            eprintln!("usage: speed_sweep list|sizes|index|copy|hfs <path> [dest]");
            std::process::exit(2);
        }
    };
    match cmd {
        "list" => {
            let fs = NativeFs::new(&path, "root").expect("open");
            let (n, first, total, _) = list_root(&fs);
            println!(
                "list {}: entries={n} first_page_ms={first:.1} total_ms={total:.1}",
                path.display()
            );
        }
        "sizes" => {
            let done = Arc::new(AtomicBool::new(false));
            let sizes = HostSizes::new(path.clone(), Box::new(|| {}));
            let t = Instant::now();
            sizes.request(&path, Priority::Visible);
            let totals = loop {
                match sizes.state(&path) {
                    SizeState::Exact(t) | SizeState::AtLeast(t) => break t,
                    _ => std::thread::sleep(Duration::from_millis(2)),
                }
            };
            let _ = done;
            println!("sizes {}: {:.0} ms, {totals:?}", path.display(), ms(t));
        }
        "index" => {
            let fs = NativeFs::new(&path, "root").expect("open");
            let t = Instant::now();
            let index = build(&fs, &AtomicBool::new(false), &mut |_| {})
                .expect("build")
                .expect("index");
            println!(
                "index {}: entries={} {:.0} ms",
                path.display(),
                index.len(),
                ms(t)
            );
        }
        "copy" => {
            let dest = PathBuf::from(args.get(2).expect("dest"));
            let fs = NativeFs::new(&path, "root").expect("open");
            let (_, _, _, items) = list_root(&fs);
            copy_all(&fs, &items, &dest);
        }
        "hfs" => {
            let dest = PathBuf::from(args.get(2).expect("dest"));
            let t = Instant::now();
            let opened = image::open(&path).expect("image");
            let source: Arc<dyn BlockSource> = Arc::new(
                CachedSource::new(opened.source, Arc::new(ChunkCache::new(256 << 20)))
                    .expect("cache"),
            );
            let content = probe::probe(source.as_ref()).expect("probe");
            let Some(Mount::Volume(fs)) = probe::mount(source, content).expect("mount") else {
                panic!("not one volume");
            };
            println!("hfs open+mount: {:.1} ms", ms(t));
            let (n, first, total, items) = list_root(fs.as_ref());
            println!("hfs root list: entries={n} first_page_ms={first:.2} total_ms={total:.2}");
            copy_all(fs.as_ref(), &items, &dest);
        }
        "archive" => {
            let dest = PathBuf::from(args.get(2).expect("dest"));
            let t = Instant::now();
            let opened = image::open(&path).expect("file");
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            let fs = ArchiveFs::open(
                Arc::from(opened.source),
                name.as_deref().unwrap_or(""),
                ArchiveOptions::default(),
            )
            .expect("archive");
            println!("archive open: {:.1} ms", ms(t));
            let (n, _, _, items) = list_root(fs.as_ref());
            println!("archive root: entries={n}");
            copy_all(fs.as_ref(), &items, &dest);
        }
        other => {
            eprintln!("unknown command {other}");
            std::process::exit(2);
        }
    }
}
