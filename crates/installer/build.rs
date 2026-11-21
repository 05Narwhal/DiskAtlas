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

//! Build script: on Windows the setup exe carries the app icon (resource 1, the one GPUI loads for
//! the window class). The exe has no elevation manifest: it starts unelevated and relaunches only
//! its worker when "For everyone" needs administrator rights.

fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../assets/brand/disk-atlas.rc");
        println!("cargo:rerun-if-changed=../../assets/brand/disk-atlas.ico");
        println!("cargo:rerun-if-changed=../../assets/brand/disk-atlas-light.ico");
        embed_resource::compile("../../assets/brand/disk-atlas.rc", embed_resource::NONE)
            .manifest_required()
            .expect("the icon resource did not compile");
    }
}
