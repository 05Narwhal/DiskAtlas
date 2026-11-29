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

//! Reading what the host says about mounts, as text (Y3 F3).
//!
//! Pure functions over the text of `/proc/self/mountinfo`, `/proc/swaps`,
//! the output of macOS's `mount` and `diskutil info -plist`. They take
//! hostile text (a mount point can hold any bytes) and never panic; a line
//! they cannot read is skipped, and the callers refuse to write when they
//! cannot get the text at all. Compiled everywhere so the tests run on every
//! host.

// Each platform uses a part of this file; the tests run everywhere.
#![allow(dead_code)]

use std::path::PathBuf;

use quick_xml::Reader;
use quick_xml::events::Event;

/// The most text of any host listing read: a larger one is cut here (and
/// the caller, which fails closed on a short read of a mount list, treats the
/// cut as the end of the list).
pub(super) const MAX_LISTING: usize = 8 * 1024 * 1024;

/// `text` cut to [`MAX_LISTING`] bytes at a character boundary.
fn clip(text: &str) -> &str {
    let mut end = MAX_LISTING.min(text.len());
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or("")
}

/// One line of `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MountInfo {
    /// The device number of the mounted filesystem's block device.
    pub(super) major: u32,
    pub(super) minor: u32,
    /// Where it is mounted (octal escapes decoded).
    pub(super) mount_point: PathBuf,
}

/// Decodes the `\NNN` octal escapes of mountinfo and `/proc/swaps` (a space
/// is `\040`). Anything else, including a malformed escape, is kept as is.
pub(super) fn unescape_octal(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'\\'
            && let Some(digits) = bytes.get(i.saturating_add(1)..i.saturating_add(4))
            && digits.iter().all(|d| (b'0'..=b'7').contains(d))
        {
            let value = digits.iter().fold(0u32, |acc, d| {
                acc.saturating_mul(8)
                    .saturating_add(u32::from(d.saturating_sub(b'0')))
            });
            if let Ok(byte) = u8::try_from(value) {
                out.push(byte);
                i = i.saturating_add(4);
                continue;
            }
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses `/proc/self/mountinfo`: one entry per readable line.
///
/// A line is `id parent major:minor root mount-point options [optional
/// fields] - fstype source super-options`; only the third and fifth fields
/// are used. Lines that do not have that shape are skipped.
pub(super) fn parse_mountinfo(text: &str) -> Vec<MountInfo> {
    let text = clip(text);
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let _id = fields.next()?;
            let _parent = fields.next()?;
            let (major, minor) = fields.next()?.split_once(':')?;
            let _root = fields.next()?;
            let mount_point = fields.next()?;
            Some(MountInfo {
                major: major.parse().ok()?,
                minor: minor.parse().ok()?,
                mount_point: PathBuf::from(unescape_octal(mount_point)),
            })
        })
        .collect()
}

/// Parses `/proc/swaps` into the device paths it lists (the header and any
/// line without a path are skipped).
pub(super) fn parse_swaps(text: &str) -> Vec<String> {
    let text = clip(text);
    text.lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .map(unescape_octal)
        .collect()
}

/// What Linux says about one block device of a disk: the disk itself or one
/// of its partitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BlockDev {
    /// The kernel name (`sda1`).
    pub(super) name: String,
    pub(super) major: u32,
    pub(super) minor: u32,
    /// Another device (device-mapper, LVM, md) sits on it.
    pub(super) held: bool,
}

/// Why a block device cannot be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Busy {
    pub(super) name: String,
    pub(super) mount_point: Option<PathBuf>,
    pub(super) why: &'static str,
}

/// The devices of `devs` that are mounted, used as swap or held by another
/// device. `swaps` are the device paths of `/proc/swaps`, matched by their
/// last path component.
pub(super) fn busy_devices(devs: &[BlockDev], mounts: &[MountInfo], swaps: &[String]) -> Vec<Busy> {
    devs.iter()
        .filter_map(|d| {
            if let Some(m) = mounts
                .iter()
                .find(|m| m.major == d.major && m.minor == d.minor)
            {
                return Some(Busy {
                    name: d.name.clone(),
                    mount_point: Some(m.mount_point.clone()),
                    why: "is mounted",
                });
            }
            if swaps
                .iter()
                .any(|s| s.rsplit('/').next() == Some(d.name.as_str()))
            {
                return Some(Busy {
                    name: d.name.clone(),
                    mount_point: None,
                    why: "is in use as swap",
                });
            }
            d.held.then(|| Busy {
                name: d.name.clone(),
                mount_point: None,
                why: "is in use by another device (LVM, RAID or encryption)",
            })
        })
        .collect()
}

/// The mount lines of macOS's `mount`: `/dev/disk3s1 on /Volumes/X (ntfs,
/// local)` into (device, mount point). The mount point ends at the last
/// ` (` of the line, so a mount point with spaces survives.
pub(super) fn parse_macos_mount(text: &str) -> Vec<(String, PathBuf)> {
    let text = clip(text);
    text.lines()
        .filter_map(|line| {
            let (device, rest) = line.split_once(" on ")?;
            let point = rest.rsplit_once(" (").map_or(rest, |(p, _)| p);
            device
                .starts_with("/dev/")
                .then(|| (device.to_string(), PathBuf::from(point)))
        })
        .collect()
}

/// The whole-disk identifier of a macOS device path: `disk4` for
/// `/dev/disk4`, `/dev/rdisk4`, `/dev/disk4s2` and `/dev/rdisk4s2`; `None`
/// for anything else.
pub(super) fn macos_disk_id(device: &str) -> Option<&str> {
    let name = device.strip_prefix("/dev/")?;
    let name = name.strip_prefix('r').unwrap_or(name);
    let digits = name.strip_prefix("disk")?;
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let (number, rest) = digits.split_at(end);
    let is_slice = rest.is_empty()
        || rest
            .strip_prefix('s')
            .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == 's'));
    is_slice
        .then(|| name.get(..number.len().saturating_add(4)))
        .flatten()
}

/// The arguments of `authopen` for a descriptor on `node`: `-stdoutpipe` (send
/// the descriptor back over the socket that is stdout) and `-o` with the
/// numeric open flags. Never `-w` (it truncates) and never `-c` (it creates).
pub(super) fn authopen_args(node: &str, flags: u32) -> Vec<String> {
    vec![
        "-stdoutpipe".to_string(),
        "-o".to_string(),
        flags.to_string(),
        node.to_string(),
    ]
}

/// The text after the `<key>` element named `key` in a property list, when
/// that element is an `<integer>`.
pub(super) fn plist_integer(xml: &str, key: &str) -> Option<u64> {
    let mut reader = Reader::from_str(xml);
    let mut last_key = String::new();
    let mut in_key = false;
    let mut in_integer = false;
    // A bounded walk: the input is finite and every event consumes bytes.
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                in_key = e.name().as_ref() == b"key";
                in_integer = e.name().as_ref() == b"integer" && last_key == key;
            }
            Event::Text(t) => {
                let text = t.decode().ok()?;
                if in_key {
                    last_key = text.into_owned();
                } else if in_integer {
                    return text.trim().parse().ok();
                }
            }
            Event::End(_) => {
                in_key = false;
                in_integer = false;
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountinfo_lines() {
        let text = "36 35 98:0 /mnt1 /mnt/a\\040b rw,noatime master:1 - ext3 /dev/root rw\n\
                    garbage\n\
                    40 35 8:17 / /boot/efi rw shared:2 - vfat /dev/sdb1 rw\n\
                    41 35 x:1 / /bad rw - ext4 /dev/x rw\n\
                    42 35 8:33 /";
        let entries = parse_mountinfo(text);
        assert_eq!(
            entries,
            vec![
                MountInfo {
                    major: 98,
                    minor: 0,
                    mount_point: PathBuf::from("/mnt/a b")
                },
                MountInfo {
                    major: 8,
                    minor: 17,
                    mount_point: PathBuf::from("/boot/efi")
                },
            ]
        );
    }

    #[test]
    fn mountinfo_is_bounded_and_survives_junk() {
        assert!(parse_mountinfo("").is_empty());
        assert!(parse_mountinfo("\n\n   \n- - -\n").is_empty());
        let huge = "1 2 3:4 / /m rw - x y z\n".repeat(MAX_LISTING / 20);
        assert!(parse_mountinfo(&huge).len() < huge.len());
        // A cut in the middle of a multi-byte character does not panic.
        let text = format!("{}é", "a".repeat(MAX_LISTING - 1));
        let _ = parse_mountinfo(&text);
    }

    #[test]
    fn octal_escapes() {
        assert_eq!(unescape_octal("a\\040b\\011c"), "a b\tc");
        assert_eq!(unescape_octal("\\"), "\\");
        assert_eq!(unescape_octal("\\0"), "\\0");
        assert_eq!(unescape_octal("\\089"), "\\089");
        assert_eq!(unescape_octal("\\777"), "\\777");
        assert_eq!(unescape_octal("é\\134"), "é\\");
    }

    #[test]
    fn swaps() {
        let text = "Filename\tType\tSize\tUsed\tPriority\n/dev/sda2 partition 100 0 -2\n\
                    /dev/mapper/my\\040swap partition 1 0 -3\n";
        assert_eq!(parse_swaps(text), vec!["/dev/sda2", "/dev/mapper/my swap"]);
        assert!(parse_swaps("").is_empty());
    }

    fn dev(name: &str, major: u32, minor: u32, held: bool) -> BlockDev {
        BlockDev {
            name: name.into(),
            major,
            minor,
            held,
        }
    }

    #[test]
    fn busy_finds_mounts_swap_and_holders() {
        let devs = [
            dev("sda", 8, 0, false),
            dev("sda1", 8, 1, false),
            dev("sda2", 8, 2, false),
            dev("sda3", 8, 3, true),
            dev("sda4", 8, 4, false),
        ];
        let mounts = parse_mountinfo("1 0 8:1 / /boot rw - vfat /dev/sda1 rw\n");
        let swaps = vec!["/dev/sda2".to_string()];
        let busy = busy_devices(&devs, &mounts, &swaps);
        let names: Vec<_> = busy.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["sda1", "sda2", "sda3"]);
        assert_eq!(busy[0].mount_point.as_deref(), Some("/boot".as_ref()));
        // Nothing is busy when nothing is listed.
        assert!(
            busy_devices(&devs, &[], &[])
                .iter()
                .all(|b| b.name == "sda3")
        );
        // A swap path that only ends in the same letters is not a match.
        assert!(busy_devices(&devs[..1], &[], &["/dev/xsda".to_string()]).is_empty());
    }

    #[test]
    fn macos_mount_lines() {
        let text = "/dev/disk3s1s1 on / (apfs, sealed, local)\n\
                    /dev/disk4s2 on /Volumes/My Disk (ntfs, local, read-only)\n\
                    map auto_home on /System/Volumes/Data/home (autofs)\n\
                    devfs on /dev (devfs, local)\n";
        let entries = parse_macos_mount(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].0, "/dev/disk4s2");
        assert_eq!(entries[1].1, PathBuf::from("/Volumes/My Disk"));
    }

    #[test]
    fn macos_disk_ids() {
        for (device, id) in [
            ("/dev/disk4", Some("disk4")),
            ("/dev/rdisk4", Some("disk4")),
            ("/dev/disk4s2", Some("disk4")),
            ("/dev/rdisk12s1s3", Some("disk12")),
            ("/dev/disk", None),
            ("/dev/diskx", None),
            ("/dev/disk4x", None),
            ("/dev/disk4s", None),
            ("/dev/sda", None),
            ("disk4", None),
        ] {
            assert_eq!(macos_disk_id(device), id, "{device}");
        }
        // disk4 is not disk40.
        assert_ne!(macos_disk_id("/dev/disk40s1"), Some("disk4"));
    }

    #[test]
    fn authopen_arguments_never_truncate_or_create() {
        let args = authopen_args("/dev/rdisk4", 2);
        assert_eq!(args, ["-stdoutpipe", "-o", "2", "/dev/rdisk4"]);
        assert!(!args.iter().any(|a| a == "-w" || a == "-c" || a == "-a"));
    }

    #[test]
    fn plist_integers() {
        let xml = r#"<?xml version="1.0"?><plist version="1.0"><dict>
            <key>Writable</key><true/>
            <key>DeviceBlockSize</key><integer>4096</integer>
            <key>TotalSize</key>
            <integer>  1000204886016 </integer>
            <key>Name</key><string>7</string>
            <key>Bad</key><integer>x</integer>
        </dict></plist>"#;
        assert_eq!(plist_integer(xml, "DeviceBlockSize"), Some(4096));
        assert_eq!(plist_integer(xml, "TotalSize"), Some(1_000_204_886_016));
        assert_eq!(plist_integer(xml, "Name"), None);
        assert_eq!(plist_integer(xml, "Bad"), None);
        assert_eq!(plist_integer(xml, "Missing"), None);
        assert_eq!(plist_integer("<dict><key>A</key", "A"), None);
        assert_eq!(plist_integer("", "A"), None);
    }
}
