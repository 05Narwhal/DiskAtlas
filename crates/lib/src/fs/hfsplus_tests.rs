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

//! HFS+ tests that need the app engine (the probe and the search index),
//! so they cannot live in the `atlas-hfsplus` crate.

use std::sync::atomic::AtomicBool;

use crate::fs::NodeId;
use crate::fs::hfsplus::mount;
use crate::fs::hfsplus::test_volume::{FileSpec, ROOT, VolumeBuilder, finder_volume, source, wrap};
use crate::fs::probe::{self, Content};
use crate::search::kind::KindClass;

fn small_volume() -> VolumeBuilder {
    let mut v = VolumeBuilder::new("Test Volume");
    v.folder(ROOT, "Docs", 16)
        .file(16, "a.txt", 17, FileSpec::regular(1))
        .file(ROOT, "readme.txt", 18, FileSpec::regular(100));
    v
}

#[test]
fn wrapped_volume_mounts_through_the_probe() {
    let src = source(wrap(&small_volume().build()));
    assert_eq!(probe::probe(&*src).unwrap(), Content::HfsWrapped);
    let fs = probe::mount(src, Content::HfsWrapped)
        .unwrap()
        .and_then(probe::Mount::into_volume)
        .unwrap();
    assert_eq!(fs.info().name, "Test Volume");
    assert_eq!(fs.info().format, Some("HFS+"));
    assert_eq!(fs.lookup(NodeId(16), "a.txt").unwrap(), Some(NodeId(17)));
}

#[test]
fn probe_mount_routes_by_content() {
    let bytes = small_volume().build();
    for content in [Content::HfsPlus, Content::Hfsx] {
        let fs = probe::mount(source(bytes.clone()), content)
            .unwrap()
            .and_then(probe::Mount::into_volume);
        assert_eq!(fs.unwrap().info().name, "Test Volume");
    }
    // APFS has a reader: HFS+ bytes are no container.
    assert!(probe::mount(source(bytes.clone()), Content::Apfs).is_err());
    // NTFS has a reader too: HFS+ bytes are no NTFS volume.
    assert!(probe::mount(source(bytes.clone()), Content::Ntfs).is_err());
    for content in [Content::Empty, Content::Unknown] {
        assert!(
            probe::mount(source(bytes.clone()), content)
                .unwrap()
                .is_none()
        );
    }
    // A mount error comes back as an error.
    assert!(probe::mount(source(vec![0u8; 8192]), Content::HfsPlus).is_err());
}

#[test]
fn index_of_a_classic_volume() {
    let fs = mount(source(finder_volume().build())).unwrap();
    let index = crate::search::build::build(&fs, &AtomicBool::new(false), &mut |_| {})
        .unwrap()
        .unwrap();
    assert_eq!(index.verify(), Ok(()));
    let find = |parent: u32, name: &str| {
        (1..index.len())
            .find(|&i| index.name(i) == name && index.parent(i) == Some(parent))
            .unwrap_or_else(|| panic!("{name}"))
    };
    let flags = |i: u32| index.flags(i).unwrap();

    let readme = find(0, "ReadMe");
    assert_eq!(index.kind_class(readme), KindClass::Document);
    assert_eq!(flags(readme).label(), 7);

    let bundle = find(0, "Bundle Folder");
    assert!(flags(bundle).is_package());
    assert_eq!(flags(bundle).label(), 2);
    assert_eq!(index.kind_class(bundle), KindClass::Folder);

    let app = find(0, "SimpleText");
    assert_eq!(index.kind_class(app), KindClass::Application);
    assert!(!flags(app).is_package(), "a file is never a package");

    let link = find(0, "Picture link");
    assert_eq!(index.kind_class(link), KindClass::Image);
    assert_eq!(flags(link).label(), 5);

    let alias = find(0, "My Alias");
    assert_eq!(index.kind_class(alias), KindClass::Other);
    assert!(flags(alias).is_hidden());

    let spotlight = find(0, ".Spotlight-V100");
    let store = find(spotlight, "Store-V2");
    let a = find(store, "a");
    let deep = find(a, "deep");
    for i in [spotlight, store, a, deep] {
        assert!(flags(i).is_system_item(), "{}", index.name(i));
    }
    assert_eq!(index.kind_class(deep), KindClass::Document);
    let sibling = find(0, "Sibling");
    assert!(!flags(sibling).is_system_item());
    assert!(!flags(find(sibling, "x")).is_system_item());
    for i in [readme, bundle, app, link, alias] {
        assert!(!flags(i).is_system_item(), "{}", index.name(i));
    }
}
