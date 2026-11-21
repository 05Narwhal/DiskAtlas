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

//! Build script: the `disk_atlas_console` cfg (decision Y10). A build made with
//! `DISK_ATLAS_CONSOLE=1` keeps the console subsystem so debug runs print to their own window.
//! On Windows it also embeds the app icon (decision Z11): `assets/brand/disk-atlas.rc` declares
//! it as resource 1, the ID GPUI loads for the window class, so the title bar, taskbar, Alt-Tab
//! and Explorer all show it.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(disk_atlas_console)");
    println!("cargo:rerun-if-env-changed=DISK_ATLAS_CONSOLE");
    if std::env::var("DISK_ATLAS_CONSOLE").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=disk_atlas_console");
    }
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
    println!("cargo:rerun-if-changed=../../assets/brand/disk-atlas.rc");
    println!("cargo:rerun-if-changed=../../assets/brand/disk-atlas.ico");
    println!("cargo:rerun-if-changed=../../assets/brand/disk-atlas-light.ico");
    // `compile` reports a missing resource compiler as a build error; the icon is not optional.
    embed_resource::compile("../../assets/brand/disk-atlas.rc", embed_resource::NONE)
        .manifest_required()
        .expect("the icon resource did not compile");
}

#[cfg(not(windows))]
fn embed_icon() {}
