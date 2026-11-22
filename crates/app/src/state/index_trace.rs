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

//! A timing trace of the resident indexes (X4 S2), off unless `DISK_ATLAS_TRACE_INDEX` is set.
//! Lines go to stderr as `[index +<ms>] text`, with the time since the process started.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static ON: OnceLock<bool> = OnceLock::new();
/// Set while the first frame of a window asked for through a request is waiting.
static REQUEST_AT: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
static SEEN: AtomicBool = AtomicBool::new(false);

/// Starts the clock; call once early in `main`.
pub fn init() {
    START.get_or_init(Instant::now);
}

/// True when the trace is on.
pub fn enabled() -> bool {
    *ON.get_or_init(|| std::env::var_os("DISK_ATLAS_TRACE_INDEX").is_some_and(|v| v != "0"))
}

/// Prints one line when the trace is on. The text is built only then.
#[allow(clippy::print_stderr, reason = "the trace is the point")]
pub fn line(text: impl FnOnce() -> String) {
    if !enabled() {
        return;
    }
    let ms = START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3;
    eprintln!("[index +{ms:.0} ms] {}", text());
}

/// A window request arrived now.
pub fn request_received(what: &str) {
    if !enabled() {
        return;
    }
    if let Ok(mut at) = REQUEST_AT.lock() {
        *at = Some(Instant::now());
    }
    SEEN.store(true, Ordering::Relaxed);
    line(|| format!("request {what} received"));
}

/// The first frame of a window drew: reports the time since the request, if one was waiting.
pub fn first_frame() {
    if !enabled() || !SEEN.load(Ordering::Relaxed) {
        return;
    }
    let at = REQUEST_AT.lock().ok().and_then(|mut at| at.take());
    if let Some(at) = at {
        line(|| {
            format!(
                "window first frame {:.1} ms after the request",
                at.elapsed().as_secs_f64() * 1e3
            )
        });
    }
}
