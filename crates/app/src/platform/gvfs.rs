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

//! Phones and cameras on Linux (x2 §3.6): GVfs already mounts MTP and PTP devices under
//! `$XDG_RUNTIME_DIR/gvfs/` (`/run/user/<uid>/gvfs/`), as `mtp:host=<name>` and
//! `gphoto2:host=<name>`. They are listed as devices and used as host folders; there is no libmtp.
//!
//! The parsing is pure and builds everywhere; only the folder scan is Linux-only.

use std::path::PathBuf;

/// Longest device name kept, in characters.
const MAX_NAME_CHARS: usize = 96;

/// Most entries read from the gvfs folder.
const MAX_ENTRIES: usize = 256;

/// What kind of device a gvfs entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GvfsKind {
    /// An MTP device (`mtp:`).
    Phone,
    /// A PTP camera (`gphoto2:`).
    Camera,
}

/// A phone or camera GVfs has mounted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GvfsDevice {
    /// The mount folder, to browse as a host folder.
    pub path: PathBuf,
    /// The name to show.
    pub name: String,
    /// Phone or camera.
    pub kind: GvfsKind,
}

/// The device a gvfs entry name (`mtp:host=SAMSUNG_Android_R58M123`) stands for, as its kind and
/// display name. `None` for any other entry.
pub fn parse_entry(entry: &str) -> Option<(GvfsKind, String)> {
    let (kind, rest) = if let Some(rest) = entry.strip_prefix("mtp:") {
        (GvfsKind::Phone, rest)
    } else {
        let rest = entry.strip_prefix("gphoto2:")?;
        (GvfsKind::Camera, rest)
    };
    // `host=<percent-encoded name>`, possibly followed by more `,key=value` pairs.
    let host = rest
        .split(',')
        .find_map(|part| part.strip_prefix("host="))
        .unwrap_or("");
    let name = decode_host(host);
    let name = if name.is_empty() {
        match kind {
            GvfsKind::Phone => "Phone".to_owned(),
            GvfsKind::Camera => "Camera".to_owned(),
        }
    } else {
        name
    };
    Some((kind, name))
}

/// Percent-decodes `host`, turns underscores into spaces, drops control characters and caps the
/// length. A bad escape is kept as written.
fn decode_host(host: &str) -> String {
    let bytes = host.as_bytes();
    let mut raw: Vec<u8> = Vec::with_capacity(bytes.len().min(512));
    let mut i = 0;
    while i < bytes.len() && raw.len() < 512 {
        let b = bytes[i];
        if b == b'%'
            && let Some(hex) = bytes.get(i + 1..i + 3)
            && let Some(v) = std::str::from_utf8(hex)
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            raw.push(v);
            i += 3;
        } else {
            raw.push(b);
            i += 1;
        }
    }
    let text = String::from_utf8_lossy(&raw);
    text.chars()
        .map(|c| if c == '_' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The phones and cameras GVfs has mounted for this user. Empty when GVfs is not running, off
/// Linux, and on any error.
#[cfg(target_os = "linux")]
pub fn gvfs_devices() -> Vec<GvfsDevice> {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return Vec::new();
    };
    let dir = PathBuf::from(runtime).join("gvfs");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let file_name = entry.file_name();
        let Some((kind, name)) = file_name.to_str().and_then(parse_entry) else {
            continue;
        };
        out.push(GvfsDevice {
            path: entry.path(),
            name,
            kind,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// GVfs is a Linux thing: nothing here.
#[cfg(not(target_os = "linux"))]
pub fn gvfs_devices() -> Vec<GvfsDevice> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_decode() {
        assert_eq!(
            parse_entry("mtp:host=SAMSUNG_SAMSUNG_Android_R58M"),
            Some((GvfsKind::Phone, "SAMSUNG SAMSUNG Android R58M".to_owned()))
        );
        assert_eq!(
            parse_entry("gphoto2:host=Canon_Inc._Canon_Digital_Camera"),
            Some((
                GvfsKind::Camera,
                "Canon Inc. Canon Digital Camera".to_owned()
            ))
        );
        // Percent escapes, UTF-8 and a bad escape kept as written.
        assert_eq!(
            parse_entry("mtp:host=Pixel%205%C3%A9_100%"),
            Some((GvfsKind::Phone, "Pixel 5\u{e9} 100%".to_owned()))
        );
    }

    #[test]
    fn other_entries_and_odd_names() {
        assert_eq!(parse_entry("sftp:host=example.org"), None);
        assert_eq!(parse_entry(""), None);
        assert_eq!(
            parse_entry("mtp:"),
            Some((GvfsKind::Phone, "Phone".to_owned()))
        );
        // Control characters are dropped and the length is capped.
        let (_, name) = parse_entry("mtp:host=a%00b%0Ac").unwrap();
        assert_eq!(name, "abc");
        let long = format!("mtp:host={}", "x".repeat(10_000));
        assert_eq!(
            parse_entry(&long).unwrap().1.chars().count(),
            MAX_NAME_CHARS
        );
    }

    #[test]
    #[allow(clippy::print_stdout)] // Shows what this machine has.
    fn listing_does_not_fail_here() {
        let found = gvfs_devices();
        println!("gvfs devices: {found:?}");
    }
}
