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

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use disk_atlas_lib::fs::VolumeIdentity;
use disk_atlas_lib::fs::native::NativeFs;
use disk_atlas_lib::search::{build, refresh};

use super::*;

const ID: [u8; 16] = [7; 16];

/// A host folder to index and an index folder to save in, both removed at the end.
struct Scene {
    tree: PathBuf,
    cache: PathBuf,
}

impl Scene {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let at = std::env::temp_dir().join(format!(
            "disk-atlas-index-save-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&at);
        let tree = at.join("tree");
        fs::create_dir_all(tree.join("a")).expect("the tree");
        for n in 0..40 {
            fs::write(tree.join("a").join(format!("file-{n}.txt")), b"x").expect("a file");
        }
        Self {
            tree,
            cache: at.join("index"),
        }
    }

    fn scan(&self) -> Index {
        let fs = NativeFs::new(self.tree.clone(), "T").expect("the folder");
        build(&fs, &AtomicBool::new(false), &mut |_| {})
            .expect("a scan")
            .expect("not cancelled")
            .with_identity(VolumeIdentity {
                id: ID,
                change: [0; 16],
            })
    }

    /// `old` brought up to date after a file of this name was added.
    fn with_file(&self, old: &Index, name: &str) -> Index {
        fs::write(self.tree.join(name), b"new").expect("the file");
        let (new, _) = refresh(&self.tree, "T", old, &AtomicBool::new(false), &mut |_| {})
            .expect("a refresh")
            .expect("not cancelled");
        new.with_identity(old.identity().expect("an identity"))
    }

    fn file(&self) -> PathBuf {
        self.cache.join(cache_file_name(&ID))
    }

    fn save(&self, saved: &SavedIndex, index: &Index) -> bool {
        saved.save(&self.cache, index, &Dictionaries::of(index))
    }

    fn loaded(&self) -> Index {
        SavedIndex::default()
            .load(&self.file(), ID)
            .expect("the saved index loads")
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = self.tree.parent().map(fs::remove_dir_all);
    }
}

fn holds(index: &Index, name: &str) -> bool {
    (0..index.len()).any(|i| index.name(i) == name)
}

#[test]
fn a_change_is_appended_behind_the_base_and_loads_back() {
    let scene = Scene::new();
    let saved = SavedIndex::default();
    let first = scene.scan();
    assert!(scene.save(&saved, &first));
    let base = fs::read(scene.file()).expect("the base");

    let second = scene.with_file(&first, "second.txt");
    saved.push(&first, &second);
    assert!(scene.save(&saved, &second));
    let after = fs::read(scene.file()).expect("the file");
    assert_eq!(&after[..base.len()], &base[..], "the base is not rewritten");
    assert!(after.len() > base.len() && after.len() - base.len() < 1024);
    assert!(holds(&scene.loaded(), "second.txt"));

    // Quit writes what was logged and not yet saved.
    let third = scene.with_file(&second, "third.txt");
    saved.push(&second, &third);
    saved.flush();
    assert!(holds(&scene.loaded(), "third.txt"));

    // A later run goes on with the same log.
    let next = SavedIndex::default();
    let loaded = next.load(&scene.file(), ID).expect("loads");
    // As `run_job` does with a loaded index, before the first change is logged.
    let identity = loaded.identity().expect("an identity");
    let loaded = loaded.with_identity(identity);
    let fourth = scene.with_file(&loaded, "fourth.txt");
    next.push(&loaded, &fourth);
    assert!(scene.save(&next, &fourth));
    let now = scene.loaded();
    assert!(holds(&now, "third.txt") && holds(&now, "fourth.txt"));
    assert_eq!(
        &fs::read(scene.file()).expect("the file")[..base.len()],
        &base[..]
    );
}

#[test]
fn a_log_that_does_not_fit_gets_a_new_base_at_most_once_an_hour() {
    let scene = Scene::new();
    let saved = SavedIndex::default();
    let first = scene.scan();
    assert!(scene.save(&saved, &first));
    let base = fs::read(scene.file()).expect("the base");

    let second = scene.with_file(&first, "second.txt");
    // Not the index the log describes: the log is dropped.
    saved.push(&second, &second);
    assert!(!scene.save(&saved, &second), "a base was just written");
    assert_eq!(fs::read(scene.file()).expect("the file"), base);

    saved.lock().base_written = None;
    assert!(scene.save(&saved, &second));
    assert!(holds(&scene.loaded(), "second.txt"));
}

#[test]
fn a_second_instance_writes_nothing() {
    let scene = Scene::new();
    fs::create_dir_all(&scene.cache).expect("the index folder");
    let other = File::create(scene.cache.join(LOCK_FILE)).expect("the lock file");
    other.try_lock().expect("locked by the other instance");
    let saved = SavedIndex::default();
    let index = scene.scan();
    assert!(!scene.save(&saved, &index));
    assert!(!scene.file().exists());

    // That one exits: this one takes over.
    drop(other);
    assert!(scene.save(&saved, &index));
    assert!(scene.file().exists());
}
