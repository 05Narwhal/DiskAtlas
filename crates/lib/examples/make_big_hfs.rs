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

//! Builds a scratch HFS+ image holding one large file, for the large-pull
//! responsiveness check of a virtual drag (Y1 T1).
//!
//! ```text
//! cargo run --release -p disk-atlas-lib --example make_big_hfs -- <image> <file GiB> [many]
//! ```
//!
//! `<file GiB>` 0 leaves big.bin out. With `many` the image also holds `many/a` and `many/b`
//! with 1,000 files of 4 KiB each (the 2,000-file paste timing), and `deep`, three nested
//! folders of 100 characters each with one file inside: a path of about 310 UTF-16 units, past
//! what a drag can offer as virtual files (the stage fallback check).

// A command line tool: printing is its job.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::sync::Arc;

use atlas_hfsplus::test_blank::{Blank, blank};
use disk_atlas_lib::fs::NewTimes;
use disk_atlas_lib::fs::probe;
use disk_atlas_lib::fs::writable::{local_utc_offset_secs, mount_writable, open_image_writable};

/// A repeating, position-dependent pattern (so a wrong chunk shows).
struct Pattern(u64);

impl Read for Pattern {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = ((self.0 + i as u64).wrapping_mul(0x9E37_79B1) >> 13) as u8;
        }
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("image path");
    let gib: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let file_len = gib << 30;
    // The file plus 256 MiB of room.
    let total_blocks = u32::try_from((file_len + (256 << 20)) / 4096).expect("size");
    let image = blank(&Blank {
        total_blocks,
        ..Blank::default()
    });
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(&image))
        .expect("write blank image");
    drop(image);

    let target =
        open_image_writable(path.as_ref(), 0, u64::from(total_blocks) * 4096).expect("open");
    let content = probe::probe(&*target).expect("probe");
    let fs = mount_writable(Arc::clone(&target), content, local_utc_offset_secs()).expect("mount");
    let w = fs.writer().expect("writer");
    let root = fs.root();
    let t = std::time::Instant::now();
    let times = NewTimes::default();
    let file = |parent, name: &str, len: u64| {
        w.create_file(
            parent,
            name,
            &mut Pattern(0),
            len,
            &times,
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("create file")
    };
    if file_len > 0 {
        file(root, "big.bin", file_len);
    }
    if args.next().as_deref() == Some("many") {
        let many = w.create_dir(root, "many", &times).expect("many");
        for folder in ["a", "b"] {
            let dir = w.create_dir(many, folder, &times).expect("folder");
            for n in 0..1000 {
                file(dir, &format!("f{n:04}.dat"), 4096);
            }
        }
        let mut dir = w.create_dir(root, "deep", &times).expect("deep");
        for level in ["x", "y", "z"] {
            dir = w
                .create_dir(dir, &level.repeat(100), &times)
                .expect("deep level");
        }
        file(dir, "leaf.txt", 10);
    }
    w.close().expect("close");
    println!(
        "{path}: big.bin {file_len} bytes written in {:?}",
        t.elapsed()
    );
}
