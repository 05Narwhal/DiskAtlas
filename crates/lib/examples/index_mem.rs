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

//! Memory of a search index built over a host folder (X2 S1, Y12): prints the
//! entry count and the index's own bytes, then pauses after the build and
//! after the drop so `tools/memwatch/memwatch.ps1` can read the process.
//!
//! ```text
//! cargo run --release -p disk-atlas-lib --example index_mem -- <folder> [pause-seconds]
//! ```

// A command line tool: printing is its job.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use disk_atlas_lib::fs::native::NativeFs;
use disk_atlas_lib::search::build;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: index_mem <folder> [pause-seconds]");
        std::process::exit(2);
    };
    let pause = Duration::from_secs(args.next().and_then(|s| s.parse().ok()).unwrap_or(15));
    let fs = match NativeFs::new(&root, "root") {
        Ok(fs) => fs,
        Err(error) => {
            eprintln!("cannot open {root}: {error}");
            std::process::exit(1);
        }
    };
    println!("pid {} building", std::process::id());
    let started = Instant::now();
    let index = match build(&fs, &AtomicBool::new(false), &mut |_| {}) {
        Ok(Some(index)) => index,
        Ok(None) => return,
        Err(error) => {
            eprintln!("build failed: {error}");
            std::process::exit(1);
        }
    };
    let entries = index.len();
    let bytes = index.heap_bytes();
    println!(
        "built entries={entries} heap_mb={:.1} bytes_per_entry={:.1} secs={:.1}",
        bytes as f64 / 1_048_576.0,
        bytes as f64 / f64::from(entries.max(1)),
        started.elapsed().as_secs_f64()
    );
    std::thread::sleep(pause);
    drop(index);
    println!("dropped");
    std::thread::sleep(pause);
}
