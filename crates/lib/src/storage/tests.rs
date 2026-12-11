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

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::search::kind::KindClass;

/// A tree made of numbers: the bytes per kind of each folder.
#[derive(Default)]
struct Fake(HashMap<PathBuf, ClassBytes>);

impl Fake {
    fn with(mut self, path: &str, parts: &[(KindClass, u64)]) -> Self {
        let mut classes = ClassBytes::default();
        for &(class, bytes) in parts {
            classes.by_class[usize::from(class.bits())] += bytes;
        }
        self.0.insert(PathBuf::from(path), classes);
        self
    }
}

impl Measured for Fake {
    fn classes_of(&self, dir: &Path) -> Option<ClassBytes> {
        self.0.get(dir).copied()
    }
}

fn rule(path: &str, category: Category) -> Rule {
    Rule {
        path: PathBuf::from(path),
        category,
    }
}

#[test]
fn kinds_go_to_their_categories_and_the_gap_is_other() {
    let tree = Fake::default().with(
        "/v",
        &[
            (KindClass::Document, 10),
            (KindClass::Code, 5),
            (KindClass::Image, 20),
            (KindClass::Video, 30),
            (KindClass::Audio, 40),
            (KindClass::Archive, 50),
            (KindClass::DiskImage, 60),
            (KindClass::Application, 7),
            (KindClass::Other, 3),
        ],
    );
    let b = breakdown(&tree, Path::new("/v"), &[], &[], 1000, 500, false);
    assert_eq!(b.of(Category::Documents), 15);
    assert_eq!(b.of(Category::Pictures), 20);
    assert_eq!(b.of(Category::Movies), 30);
    assert_eq!(b.of(Category::Music), 40);
    assert_eq!(b.of(Category::Archives), 50);
    assert_eq!(b.of(Category::DiskImages), 60);
    // An application outside an Apps folder is Other, and so is the unexplained rest of used.
    assert_eq!(b.of(Category::Other), 500 - (15 + 20 + 30 + 40 + 50 + 60));
    assert_eq!(b.of(Category::Free), 500);
    assert_eq!(b.used(), 500);
    assert_eq!(b.over, 0);
}

#[test]
fn the_most_specific_rule_wins_and_each_byte_counts_once() {
    // /v/win holds 100 (40 of it in /v/win/temp); /v/apps holds 30; the volume holds 200.
    let tree = Fake::default()
        .with(
            "/v",
            &[
                (KindClass::Document, 50),
                (KindClass::Other, 120),
                (KindClass::Application, 30),
            ],
        )
        .with("/v/win", &[(KindClass::Other, 100)])
        .with("/v/win/temp", &[(KindClass::Other, 40)])
        .with("/v/apps", &[(KindClass::Application, 30)]);
    let rules = [
        rule("/v/win/temp", Category::TempCaches),
        rule("/v/win", Category::System),
        rule("/v/apps", Category::Apps),
    ];
    let b = breakdown(&tree, Path::new("/v"), &rules, &[], 400, 200, false);
    assert_eq!(b.of(Category::System), 60);
    assert_eq!(b.of(Category::TempCaches), 40);
    assert_eq!(b.of(Category::Apps), 30);
    assert_eq!(b.of(Category::Documents), 50);
    // 200 used: 60 + 40 + 30 + 50 = 180 by place and kind, and the 20 bytes of Other kind left.
    assert_eq!(b.of(Category::Other), 20);
    assert_eq!(b.used(), 200);
}

#[test]
fn rule_folders_the_tree_lacks_or_outside_the_volume_are_skipped() {
    let tree = Fake::default().with("/v", &[(KindClass::Image, 10)]);
    let rules = [
        rule("/v/missing", Category::System),
        rule("/other/win", Category::System),
        rule("/v", Category::System),
    ];
    let b = breakdown(&tree, Path::new("/v"), &rules, &[], 100, 50, false);
    assert_eq!(b.of(Category::System), 0);
    assert_eq!(b.of(Category::Pictures), 10);
}

#[test]
fn hard_links_that_count_twice_show_as_over_and_never_underflow() {
    let tree = Fake::default()
        .with("/v", &[(KindClass::Other, 300)])
        .with("/v/win", &[(KindClass::Other, 300)]);
    let b = breakdown(
        &tree,
        Path::new("/v"),
        &[rule("/v/win", Category::System)],
        &[],
        400,
        200,
        false,
    );
    assert_eq!(b.of(Category::System), 300);
    assert_eq!(b.over, 100);
    assert_eq!(b.of(Category::Other), 0);
    assert_eq!(b.of(Category::Free), 200);
}

#[test]
fn single_files_move_out_of_other_into_system() {
    let tree = Fake::default().with("/v", &[(KindClass::Other, 100)]);
    let b = breakdown(
        &tree,
        Path::new("/v"),
        &[],
        &[(Category::System, 60), (Category::System, 80)],
        100,
        0,
        false,
    );
    // Only 100 bytes of Other exist in the tree: 60 then 40 of the second file.
    assert_eq!(b.of(Category::System), 100);
    assert_eq!(b.of(Category::Other), 0);
}

#[test]
fn unknown_capacity_and_hostile_numbers_do_not_panic() {
    let tree = Fake::default()
        .with(
            "/v",
            &[(KindClass::Image, u64::MAX), (KindClass::Video, u64::MAX)],
        )
        .with("/v/a", &[(KindClass::Image, u64::MAX)]);
    let b = breakdown(
        &tree,
        Path::new("/v"),
        &[rule("/v/a", Category::Apps)],
        &[],
        0,
        0,
        true,
    );
    assert!(b.partial);
    assert_eq!(b.capacity, 0);
    assert_eq!(b.of(Category::Apps), u64::MAX);
    let nothing = breakdown(&Fake::default(), Path::new("/v"), &[], &[], 10, 4, false);
    assert_eq!(nothing.used(), 6);
}

#[test]
fn a_rule_listed_twice_counts_once() {
    let tree = Fake::default()
        .with("/v", &[(KindClass::Other, 50)])
        .with("/v/t", &[(KindClass::Other, 20)]);
    let rules = [
        rule("/v/t", Category::TempCaches),
        rule("/v/t", Category::TempCaches),
    ];
    let b = breakdown(&tree, Path::new("/v"), &rules, &[], 100, 50, false);
    assert_eq!(b.of(Category::TempCaches), 20);
}

#[test]
fn category_indexes_round_trip() {
    for (i, c) in Category::ALL.iter().enumerate() {
        assert_eq!(c.index(), i);
        assert_eq!(Category::from_index(i), Some(*c));
    }
    assert_eq!(Category::from_index(13), None);
}

#[cfg(windows)]
#[test]
fn windows_rules_name_the_system_folders_of_the_volume_only() {
    let env = Env {
        windows: Some(PathBuf::from(r"C:\Windows")),
        temp: Some(PathBuf::from(r"C:\Users\a\AppData\Local\Temp")),
        local_data: Some(PathBuf::from(r"C:\Users\a\AppData\Local")),
        own: vec![
            PathBuf::from(r"C:\Users\a\AppData\Local\disk-atlas"),
            PathBuf::from(r"D:\elsewhere"),
        ],
        ..Env::default()
    };
    let on_c = rules_for(Path::new(r"C:\"), &env);
    let has = |path: &str, category| {
        on_c.iter()
            .any(|r| r.path == Path::new(path) && r.category == category)
    };
    assert!(has(r"C:\Windows", Category::System));
    assert!(has(r"C:\Windows\Temp", Category::TempCaches));
    assert!(has(r"C:\Program Files", Category::Apps));
    assert!(has(r"C:\$Recycle.Bin", Category::RecycleBins));
    assert!(has(
        r"C:\Users\a\AppData\Local\disk-atlas",
        Category::DiskAtlas
    ));
    assert!(!on_c.iter().any(|r| r.path.starts_with("D:")));
    // On D: only the D: folder applies.
    let on_d = rules_for(Path::new(r"D:\"), &env);
    assert!(on_d.iter().any(|r| r.path == Path::new(r"D:\elsewhere")));
    assert!(!on_d.iter().any(|r| r.path.starts_with("C:")));
}

#[cfg(unix)]
#[test]
fn unix_rules_name_the_system_folders_of_the_volume_only() {
    let env = Env {
        home: Some(PathBuf::from("/home/a")),
        temp: Some(PathBuf::from("/tmp")),
        cache_home: Some(PathBuf::from("/home/a/.cache")),
        own: vec![PathBuf::from("/home/a/.cache/disk-atlas")],
        ..Env::default()
    };
    let rules = rules_for(Path::new("/"), &env);
    let has = |path: &str, category| {
        rules
            .iter()
            .any(|r| r.path == Path::new(path) && r.category == category)
    };
    assert!(has("/usr", Category::System));
    assert!(has("/opt", Category::Apps));
    assert!(has("/var/cache", Category::TempCaches));
    assert!(has("/home/a/.local/share/Trash", Category::RecycleBins));
    assert!(has("/home/a/.cache/disk-atlas", Category::DiskAtlas));
    // A volume mounted elsewhere takes only the rules below its mount point.
    let mounted = rules_for(Path::new("/mnt/usb"), &env);
    assert!(mounted.iter().all(|r| r.path.starts_with("/mnt/usb")));
}

fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("da-storage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_real_tree_is_scanned_to_the_end_with_nested_rules() {
    use std::sync::atomic::AtomicBool;
    let root = fixture("scan");
    let bin = root.join("bin");
    let nested = bin.join("deep");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(root.join("a.jpg"), vec![0u8; 1000]).unwrap();
    std::fs::write(root.join("b.txt"), vec![0u8; 200]).unwrap();
    std::fs::write(bin.join("old.zip"), vec![0u8; 3000]).unwrap();
    std::fs::write(nested.join("x.mp4"), vec![0u8; 5000]).unwrap();
    let env = Env {
        own: vec![nested.clone()],
        temp: Some(bin.clone()),
        ..Env::default()
    };
    let tree = crate::sizes::HostSizes::new(root.clone(), Box::new(|| {}));
    let mut ticks = 0;
    let done = scan_host(&tree, &root, &env, &AtomicBool::new(false), &mut |_| {
        ticks += 1
    })
    .expect("not cancelled");
    tree.shutdown();
    assert!(done.done && ticks >= 1);
    let b = done.breakdown;
    // The bin folder is Temp (minus the nested Disk Atlas folder), the rest goes by kind.
    assert_eq!(b.of(Category::TempCaches), 3000);
    assert_eq!(b.of(Category::DiskAtlas), 5000);
    assert_eq!(b.of(Category::Pictures), 1000);
    assert_eq!(b.of(Category::Documents), 200);
    assert_eq!(b.of(Category::Movies), 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_cancelled_scan_returns_nothing() {
    use std::sync::atomic::AtomicBool;
    let root = fixture("cancel");
    let tree = crate::sizes::HostSizes::new(root.clone(), Box::new(|| {}));
    let out = scan_host(
        &tree,
        &root,
        &Env::default(),
        &AtomicBool::new(true),
        &mut |_| {},
    );
    tree.shutdown();
    assert!(out.is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_index_answers_the_same_breakdown_without_reading_the_disk() {
    use crate::search::query::fixtures::{dir, file, index, root};
    let idx = index(&[
        root("vol"),
        dir("docs", 0),
        file("a.png", 1).size(100),
        dir("Mine", 1),
        file("big.png", 3).size(40),
        dir("other", 0),
        file("d.png", 5).size(1000),
        file("e.txt", 5).size(7),
        file("nosize.png", 5).no_size(),
    ]);
    let vol = PathBuf::from("/vol");
    let env = Env {
        own: vec![vol.join("docs").join("mine")],
        ..Env::default()
    };
    let done = scan_index(&idx, &vol, &env);
    assert!(done.done && !done.breakdown.partial);
    assert_eq!(done.files, 4);
    // The folder is found whatever its case on a case-insensitive system, and its bytes leave
    // Pictures for Disk Atlas.
    let at_case = if cfg!(any(windows, target_os = "macos")) {
        40
    } else {
        0
    };
    assert_eq!(done.breakdown.of(Category::DiskAtlas), at_case);
    assert_eq!(done.breakdown.of(Category::Pictures), 1140 - at_case);
    assert_eq!(done.breakdown.of(Category::Documents), 7);
    // An empty index is an empty volume, not a failure.
    let none = scan_index(&index(&[root("vol")]), &vol, &env);
    assert_eq!(none.breakdown.used(), 0);
}

#[test]
fn a_breakdown_that_counted_too_much_scales_to_what_is_used() {
    let mut bytes = [0u64; 13];
    bytes[Category::Pictures.index()] = 600;
    bytes[Category::Other.index()] = 600;
    bytes[Category::Free.index()] = 200;
    let b = Breakdown {
        bytes,
        capacity: 1000,
        over: 400,
        partial: true,
    };
    let s = b.scaled();
    assert_eq!(s.over, 0);
    assert_eq!(s.of(Category::Pictures), 400);
    assert_eq!(s.of(Category::Other), 400);
    assert_eq!(s.of(Category::Free), 200);
    assert_eq!(s.used(), 800);
    assert!(s.partial);
    // One that fits, or has no capacity, is unchanged; hostile numbers do not panic.
    let fits = Breakdown { over: 0, ..b };
    assert_eq!(fits.scaled(), fits);
    let unknown = Breakdown { capacity: 0, ..b };
    assert_eq!(unknown.scaled(), unknown);
    let hostile = Breakdown {
        bytes: [u64::MAX; 13],
        capacity: u64::MAX,
        over: u64::MAX,
        partial: false,
    };
    assert_eq!(hostile.scaled().over, 0);
}

#[test]
fn the_biggest_things_of_a_category_come_with_their_paths() {
    use crate::search::query::fixtures::{dir, file, index, root};
    let idx = index(&[
        root("vol"),
        dir("pics", 0),
        file("a.png", 1).size(100),
        file("b.png", 1).size(300),
        file("c.txt", 1).size(9),
        dir("Mine", 1),
        file("big.png", 5).size(50),
        file("log.txt", 5).size(70),
    ]);
    let vol = PathBuf::from("/vol");
    let env = Env {
        own: vec![vol.join("pics").join("mine")],
        ..Env::default()
    };
    // By kind: the pictures, largest first, whatever folder they are in.
    let pictures = biggest(&idx, &vol, &env, Category::Pictures, 2);
    assert_eq!(pictures.files.len(), 2);
    assert_eq!(pictures.files[0].1, 300);
    assert!(pictures.files[0].0.ends_with("b.png"));
    assert!(pictures.folders.is_empty());
    // By place (case-insensitive systems only find "mine" for "Mine"): the files in it and the
    // folders directly inside it.
    let own = biggest(&idx, &vol, &env, Category::DiskAtlas, 5);
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(own.files[0].1, 70);
        assert!(own.files[0].0.ends_with("log.txt"));
    } else {
        assert!(own.files.is_empty());
    }
    // Free has nothing, and a limit of 0 gives nothing.
    assert_eq!(
        biggest(&idx, &vol, &env, Category::Free, 5),
        Biggest::default()
    );
    assert!(
        biggest(&idx, &vol, &env, Category::Pictures, 0)
            .files
            .is_empty()
    );
}

/// Measurement (rule 5): the breakdown from an index of 6,000,000 entries, the size of Julian's C:
/// (the rule folders are not in it, so every rule folder is a full miss: the slowest case).
#[test]
#[ignore = "builds a 6,000,000-entry index: run by hand"]
#[allow(clippy::print_stdout)]
fn the_breakdown_from_a_large_index_is_quick() {
    let idx = crate::search::bench::synthetic(6_000_000, 7);
    let root = PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" });
    let env = Env::current(vec![root.join("Atlas").join("data")]);
    let start = std::time::Instant::now();
    let done = scan_index(&idx, &root, &env);
    println!(
        "scan_index over {} entries: {:?}, {} files, used {}",
        idx.len(),
        start.elapsed(),
        done.files,
        done.breakdown.used()
    );
}

/// Measurement (rule 5): a full scan of the volumes in `DISK_ATLAS_SCAN_ROOTS` (`;` separated),
/// timing the first progress and the end. `cargo test -p disk-atlas-lib --release --lib
/// scans_the_volumes_it_is_told_to -- --ignored --nocapture`.
#[test]
#[ignore = "reads whole volumes: run by hand"]
#[allow(clippy::print_stdout)]
fn scans_the_volumes_it_is_told_to() {
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;
    let Some(roots) = std::env::var_os("DISK_ATLAS_SCAN_ROOTS") else {
        return;
    };
    for root in roots.to_string_lossy().split(';').filter(|r| !r.is_empty()) {
        let root = PathBuf::from(root);
        let env = Env::current(Vec::new());
        let tree = crate::sizes::HostSizes::new(root.clone(), Box::new(|| {}));
        let start = Instant::now();
        let mut first = None;
        let done = scan_host(&tree, &root, &env, &AtomicBool::new(false), &mut |p| {
            first.get_or_insert((start.elapsed(), p.breakdown.used()));
        })
        .unwrap();
        let took = start.elapsed();
        let b = done.breakdown;
        println!(
            "{}: first progress {:?}, done {:?}, {} files, capacity {}, over {}, partial {}",
            root.display(),
            first.map(|f| f.0),
            took,
            done.files,
            b.capacity,
            b.over,
            b.partial
        );
        for c in Category::ALL {
            println!("  {:<16}{:>16}", c.label(), b.of(c));
        }
        tree.shutdown();
    }
}
