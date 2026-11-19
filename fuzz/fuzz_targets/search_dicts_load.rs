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


//! Fuzzes loading saved search dictionaries, then uses what loaded.
//!
//! Dictionaries that load are asked for suggestions in every field, saved again and loaded
//! back (the second load must succeed and agree). Errors are fine; a panic is the bug.

#![no_main]

use disk_atlas_lib::search::dict::{Dictionaries, Field};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(Some(dicts)) = Dictionaries::load(&mut &*data, data.len() as u64) else {
        return;
    };
    for field in Field::ALL {
        let dict = dicts.get(field);
        let _ = dict.suggest("a", 8);
        let _ = dict.suggest("é 12", 8);
        if let Some(first) = dict.values().next() {
            let _ = dict.suggest(first.text, 8);
        }
    }
    let mut again = Vec::new();
    dicts.save(&mut again).expect("saving what loaded");
    let back = Dictionaries::load(&mut again.as_slice(), again.len() as u64)
        .expect("loading what was saved")
        .expect("ours");
    assert_eq!(back.heap_bytes(), dicts.heap_bytes());
});
