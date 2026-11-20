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

//! Fuzzes the Office readers that take raw bytes: the OLE2 container, Word 97, Excel 97,
//! PowerPoint 97 and RTF.
//!
//! Input: the file's bytes, given to every reader.

#![no_main]

use disk_atlas_lib::office::{cfb::Cfb, doc, ppt, rtf, xls};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(container) = Cfb::open(data) {
        let _ = container.names();
    }
    let _ = doc::read(data);
    let _ = xls::read(data);
    let _ = ppt::read(data);
    let _ = rtf::read(data);
});
