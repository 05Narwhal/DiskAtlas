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

//! Times a paste of host files into a writable HFS+ image (Y2 H4, rule 5): one big file and a
//! tree of small ones, each file read from the host and streamed into the volume, the way the
//! app's `HfsWriter::copy_in` does it.
//!
//! ```text
//! cargo run --release -p disk-atlas-lib --example paste_hfs_bench -- <scratch dir> <big MiB> <small files>
//! ```
//!
//! The scratch dir gets `big.bin` and `small/<n>.dat` (4 KiB each) made once, and `bench.img`
//! made fresh for each of the two runs.

// A command line tool: printing is its job.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::fs::File;
use std::io::{BufReader, Write};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use atlas_hfsplus::test_blank::{Blank, blank};
use disk_atlas_lib::fs::probe;
use disk_atlas_lib::fs::writable::{local_utc_offset_secs, mount_writable, open_image_writable};
use disk_atlas_lib::fs::{FileSystem, NewTimes};

fn fill(path: &Path, len: u64) {
    if path.metadata().is_ok_and(|m| m.len() == len) {
        return;
    }
    let mut file = File::create(path).expect("create host file");
    let chunk: Vec<u8> = (0..1 << 20)
        .map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let mut left = len;
    while left > 0 {
        let n = usize::try_from(left.min(chunk.len() as u64)).expect("chunk");
        file.write_all(&chunk[..n]).expect("write host file");
        left -= n as u64;
    }
}

fn fresh(path: &Path, bytes: u64, journaled: bool) -> Arc<dyn FileSystem> {
    let total_blocks = u32::try_from(bytes / 4096).expect("size");
    let image = blank(&Blank {
        total_blocks,
        journal: journaled.then(|| atlas_hfsplus::test_blank::BlankJournal {
            size: 8 << 20,
            ..atlas_hfsplus::test_blank::BlankJournal::default()
        }),
        ..Blank::default()
    });
    File::create(path)
        .and_then(|mut f| f.write_all(&image))
        .expect("write blank image");
    let target = open_image_writable(path, 0, u64::from(total_blocks) * 4096).expect("open");
    let content = probe::probe(&*target).expect("probe");
    mount_writable(Arc::clone(&target), content, local_utc_offset_secs()).expect("mount")
}

fn paste(fs: &dyn FileSystem, from: &Path, names: &[String], batched: bool) -> u64 {
    let w = fs.writer().expect("writer");
    let mut bytes = 0;
    if batched {
        // As the app's `copy_in` does: one commit for many files.
        w.batch(&mut |b| {
            bytes = paste_with(b, fs, from, names);
            Ok(())
        })
        .expect("batch");
    } else {
        bytes = paste_with(w, fs, from, names);
    }
    bytes
}

fn paste_with(
    w: &dyn disk_atlas_lib::fs::FileSystemWrite,
    fs: &dyn FileSystem,
    from: &Path,
    names: &[String],
) -> u64 {
    let mut bytes = 0;
    for name in names {
        let path = from.join(name);
        let file = File::open(&path).expect("open host file");
        let len = file.metadata().expect("metadata").len();
        let mut reader = BufReader::with_capacity(256 * 1024, file);
        w.create_file(
            fs.root(),
            name,
            &mut reader,
            len,
            &NewTimes::default(),
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("create file");
        bytes += len;
    }
    bytes
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("scratch dir"));
    let big_mib: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1024);
    let small: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(2000);
    std::fs::create_dir_all(dir.join("small")).expect("scratch dir");
    fill(&dir.join("big.bin"), big_mib << 20);
    let small_names: Vec<String> = (0..small).map(|n| format!("f{n:05}.dat")).collect();
    for name in &small_names {
        fill(&dir.join("small").join(name), 4096);
    }
    let image = dir.join("bench.img");

    let fs = fresh(&image, (big_mib << 20) + (64 << 20), false);
    let t = Instant::now();
    let bytes = paste(fs.as_ref(), &dir, &["big.bin".to_owned()], true);
    fs.writer().expect("writer").close().expect("close");
    let e = t.elapsed();
    println!(
        "big: {bytes} bytes in {e:?} ({:.0} MB/s)",
        bytes as f64 / e.as_secs_f64() / 1e6
    );
    drop(fs);

    for (journaled, batched) in [(false, false), (false, true), (true, false), (true, true)] {
        let fs = fresh(&image, 256 << 20, journaled);
        let t = Instant::now();
        let bytes = paste(fs.as_ref(), &dir.join("small"), &small_names, batched);
        fs.writer().expect("writer").close().expect("close");
        let e = t.elapsed();
        println!(
            "small ({}, {}): {small} files, {bytes} bytes in {e:?} ({:.0} files/s)",
            if journaled {
                "journaled 8 MiB"
            } else {
                "plain"
            },
            if batched {
                "batched"
            } else {
                "one commit each"
            },
            small as f64 / e.as_secs_f64()
        );
    }
}
