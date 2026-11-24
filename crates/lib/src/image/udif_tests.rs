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

//! UDIF test that needs the format sniffer (`image::open`), so it cannot
//! live in the `atlas-dmg` crate.

use crate::image::udif::tests::{Block, ChunkSpec, build};
use crate::image::{self, ImageFormat};

#[test]
fn sniffer_opens_an_image_file_as_udif() {
    let built = build(
        &[Block {
            first: 0,
            chunks: vec![
                ChunkSpec::raw(0, vec![0x5A; 1024]),
                ChunkSpec::zlib(2, vec![0xA5; 1024]),
            ],
        }],
        4,
    );
    let path =
        std::env::temp_dir().join(format!("disk-atlas-udif-sniff-{}.dmg", std::process::id()));
    std::fs::write(&path, &built.bytes).unwrap();
    let image = image::open(&path);
    let _ = std::fs::remove_file(&path);
    let image = image.unwrap();
    assert_eq!(image.format, ImageFormat::Udif);
    assert_eq!(image.source.len(), 4 * 512);
    let mut out = vec![0u8; 4 * 512];
    image.source.read_at(0, &mut out).unwrap();
    assert_eq!(out, built.disk);
}
