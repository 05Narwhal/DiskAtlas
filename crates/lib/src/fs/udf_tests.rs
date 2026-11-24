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

//! UDF tests that need the app engine (the probe), so they cannot live in
//! the `atlas-udf` crate.

use std::sync::Arc;

use crate::fs::probe::{self, Content};
use crate::fs::udf::test_image::{Entry, Opts, build};
use crate::io::block::{BlockSource, MemSource};

#[test]
fn probe_mounts_udf() {
    let image = build(
        &[
            Entry::file("readme.txt", b"hello disc"),
            Entry::dir("Docs", vec![Entry::file("Report.txt", &[7u8; 3000])]),
        ],
        &Opts::default(),
    );
    let source: Arc<dyn BlockSource> = Arc::new(MemSource::new(image));
    let mount = probe::mount(source, Content::Udf).unwrap().unwrap();
    assert!(matches!(mount, probe::Mount::Volume(_)));
}
