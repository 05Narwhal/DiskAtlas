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

//! Ignored timing tests on real host trees (X3 S3 slice 4). Paths come from
//! environment variables; a test prints "skipped" and passes when its
//! variable is unset. Run in release, one at a time:
//!
//! ```text
//! DA_BENCH_FOLDER=C:\Users\me\Downloads cargo test -p disk-atlas-lib --release --lib host_bench_scoped -- --ignored --nocapture --test-threads=1
//! DA_BENCH_DRIVE=D:\ cargo test -p disk-atlas-lib --release --lib host_bench_drive -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Nothing is written outside `target/host_bench`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::fs::VolumeIdentity;
use crate::fs::native::NativeFs;
use crate::search::build::build;
use crate::search::index::Index;
use crate::search::persist;
use crate::search::query::Query;
use crate::search::refresh::{Refreshed, refresh, refresh_checked, refresh_dirty};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// CPU time of this process in milliseconds, through PowerShell (std only).
/// `None` off Windows or when PowerShell fails.
fn cpu_ms() -> Option<f64> {
    if !cfg!(windows) {
        return None;
    }
    let script = format!(
        "(Get-Process -Id {}).TotalProcessorTime.TotalMilliseconds",
        std::process::id()
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

fn first_hit(index: &Index, text: &str) -> usize {
    let query = Query {
        text: text.to_owned(),
        ..Query::default()
    };
    index
        .search(&query, None, &AtomicBool::new(false))
        .unwrap()
        .len()
}

/// Walk of one folder in foreground mode, index build, one query.
#[test]
#[ignore = "timing on a real folder; needs DA_BENCH_FOLDER"]
#[allow(clippy::print_stdout)]
fn host_bench_scoped() {
    let Some(folder) = std::env::var_os("DA_BENCH_FOLDER") else {
        println!("host_bench_scoped: skipped (DA_BENCH_FOLDER unset)");
        return;
    };
    let text = std::env::var("DA_BENCH_QUERY").unwrap_or_else(|_| "e".to_owned());
    for run in 1..=3 {
        let started = Instant::now();
        let fs = NativeFs::new(&folder, "Downloads")
            .unwrap()
            .with_foreground_scan();
        let index = build(&fs, &AtomicBool::new(false), &mut |_| {})
            .unwrap()
            .unwrap();
        let built = ms(started);
        let hits = first_hit(&index, &text);
        println!(
            "host_bench_scoped: run {run}: {} entries, walk+build {built:.1} ms, +query {:.1} ms total, {hits} hits for {text:?}",
            index.len(),
            ms(started),
        );
    }
}

fn first_folder(root: &Path) -> Option<PathBuf> {
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .find(|p| {
            // skip system folders that may refuse listing
            p.file_name()
                .is_some_and(|n| !n.to_string_lossy().starts_with('$'))
        })
}

/// Build, save, load, refresh and one dirty refresh of a whole drive.
#[test]
#[ignore = "timing on a real drive; needs DA_BENCH_DRIVE"]
#[allow(clippy::print_stdout)]
fn host_bench_drive() {
    let Some(root) = std::env::var_os("DA_BENCH_DRIVE").map(PathBuf::from) else {
        println!("host_bench_drive: skipped (DA_BENCH_DRIVE unset)");
        return;
    };
    let never = AtomicBool::new(false);
    let identity = VolumeIdentity {
        id: [0x5a; 16],
        change: [0; 16],
    };
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/host_bench");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("drive.idx");

    let reuse = std::env::var_os("DA_BENCH_REUSE").is_some() && file.exists();
    if reuse {
        println!("host_bench_drive: reusing the saved file, no build");
    }
    if !reuse {
        let t = Instant::now();
        let mut fs = NativeFs::new(&root, "Drive").unwrap();
        if std::env::var_os("DA_BENCH_FOREGROUND").is_some() {
            println!("host_bench_drive: foreground scan");
            fs = fs.with_foreground_scan();
        }
        let index = build(&fs, &never, &mut |_| {})
            .unwrap()
            .unwrap()
            .with_identity(identity);
        println!(
            "host_bench_drive: build {:.0} ms, {} entries, heap {} bytes ({:.1} per entry), skipped {}",
            ms(t),
            index.len(),
            index.heap_bytes(),
            index.heap_bytes() as f64 / f64::from(index.len()),
            index.summary().skipped,
        );

        let t = Instant::now();
        let mut out = std::io::BufWriter::new(std::fs::File::create(&file).unwrap());
        persist::save(&index, &mut out).unwrap();
        drop(out);
        let len = std::fs::metadata(&file).unwrap().len();
        println!("host_bench_drive: save {:.0} ms, file {len} bytes", ms(t));
    }
    let len = std::fs::metadata(&file).unwrap().len();

    let t = Instant::now();
    let loaded = persist::load_by_id(
        &mut std::io::BufReader::new(std::fs::File::open(&file).unwrap()),
        len,
        identity.id,
    )
    .unwrap()
    .unwrap();
    println!(
        "host_bench_drive: load {:.0} ms, {} entries",
        ms(t),
        loaded.len()
    );

    let t = Instant::now();
    let (fresh, listed) = refresh(&root, "Drive", &loaded, &never, &mut |_| {})
        .unwrap()
        .unwrap();
    println!(
        "host_bench_drive: refresh by folder time (nothing changed) {:.0} ms, {listed} folders listed, {} entries",
        ms(t),
        fresh.len()
    );

    for run in 1..=2 {
        let t = Instant::now();
        let out = refresh_checked(&root, "Drive", &loaded, &never, &mut |_| {})
            .unwrap()
            .unwrap();
        let what = match &out {
            Refreshed::Unchanged => "unchanged, no index built".to_owned(),
            Refreshed::Changed(index, listed) => {
                format!("changed, {listed} folders listed, {} entries", index.len())
            }
        };
        println!(
            "host_bench_drive: catch-up (refresh_checked) run {run}: {:.0} ms, {what}",
            ms(t)
        );
    }

    let fresh = fresh.with_identity(identity);
    let dirty: HashSet<PathBuf> = first_folder(&root).into_iter().collect();
    println!("host_bench_drive: dirty set {dirty:?}");
    for run in 1..=3 {
        let (cpu0, t) = (cpu_ms(), Instant::now());
        let (again, listed) = refresh_dirty(&root, "Drive", &fresh, &dirty, &never, &mut |_| {})
            .unwrap()
            .unwrap();
        let wall = ms(t);
        let cpu = cpu_ms().zip(cpu0).map(|(a, b)| a - b);
        println!(
            "host_bench_drive: refresh_dirty run {run}: wall {wall:.0} ms, process cpu {} ms, {listed} folders listed, {} entries",
            cpu.map_or("n/a".to_owned(), |c| format!("{c:.0}")),
            again.len()
        );
    }
}
