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

//! The pure part of the Linux disk listing (Y4 F5, writers §9): which
//! `/sys/block` entries are disks a person would open, and what the
//! [`DeviceInfo`] of one says. `linux.rs` reads sysfs and `/dev/disk/by-id`
//! and hands the values here; everything here is a function of those values,
//! so it is tested on every system.

use std::path::PathBuf;

use super::{Bus, DeviceInfo, is_legal_sector_size};

/// What the listing read of one `/sys/block/<name>` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct BlockEntry {
    /// The kernel name (`sda`, `nvme0n1`, `mmcblk0`, `sr0`, `loop3`).
    pub name: String,
    /// The entry's canonical sysfs path, which names the bus it hangs off
    /// (`/sys/devices/pci0000:00/.../usb2/...`).
    pub devpath: String,
    /// `removable` is `1`.
    pub removable: bool,
    /// `size`, in 512-byte units whatever the sector size.
    pub size_units: u64,
    /// `queue/logical_block_size`.
    pub logical_block: u32,
    /// `device/vendor`, trimmed.
    pub vendor: Option<String>,
    /// `device/model` (or `device/name` for MMC and SD), trimmed.
    pub model: Option<String>,
    /// `device/type`: a SCSI peripheral type number (5 = CD/DVD) or, for MMC,
    /// `SD` or `MMC`.
    pub device_type: Option<String>,
    /// `loop/backing_file`, for a loop device that has one.
    pub loop_backing: Option<String>,
    /// A `/dev/disk/by-id` link to the disk, when udev made one.
    pub by_id: Option<PathBuf>,
    /// `/proc/sys/dev/cdrom/info` says this drive writes some kind of disc.
    pub burner: bool,
}

/// The drives of `/proc/sys/dev/cdrom/info` that can write a disc: one column per drive, one row
/// per capability (`drive name:` then `Can write CD-R:`, `Can write CD-RW:`, `Can write DVD-R:`,
/// `Can write DVD-RAM:` with 0 or 1 each). Anything else in the text is ignored; a row with
/// fewer columns than the names leaves the later drives at 0.
pub(super) fn cdrom_writers(text: &str) -> Vec<String> {
    let mut names: Vec<&str> = Vec::new();
    let mut writes: Vec<bool> = Vec::new();
    for line in text.lines().take(64) {
        let Some((label, rest)) = line.split_once(':') else {
            continue;
        };
        let columns = || rest.split_whitespace().take(256);
        if label == "drive name" {
            names = columns().collect();
            writes = vec![false; names.len()];
        } else if matches!(
            label,
            "Can write CD-R" | "Can write CD-RW" | "Can write DVD-R" | "Can write DVD-RAM"
        ) {
            for (i, column) in columns().enumerate() {
                if column == "1"
                    && let Some(w) = writes.get_mut(i)
                {
                    *w = true;
                }
            }
        }
    }
    names
        .into_iter()
        .zip(writes)
        .filter(|(_, w)| *w)
        .map(|(n, _)| n.to_owned())
        .collect()
}

/// Kernel names that are never a disk to open: RAM disks, compressed swap,
/// device-mapper and MD volumes (their members are listed instead), network
/// block devices, floppies, MTD and ZFS volumes.
pub(super) fn is_skipped_name(name: &str) -> bool {
    const SKIPPED: [&str; 8] = ["ram", "zram", "dm-", "md", "nbd", "fd", "mtdblock", "zd"];
    name.is_empty() || SKIPPED.iter().any(|prefix| name.starts_with(prefix))
}

/// True for a loop device the listing shows: one with a backing file that is
/// not a snap package (Ubuntu mounts every snap on a loop device).
pub(super) fn is_listed_loop(backing: Option<&str>) -> bool {
    backing
        .map(str::trim)
        .is_some_and(|b| !b.is_empty() && !b.ends_with(".snap") && !b.contains("/snapd/"))
}

/// The bus, from the kernel name and the sysfs path the entry resolves to.
pub(super) fn bus_of(name: &str, devpath: &str, device_type: Option<&str>) -> Bus {
    if devpath.contains("/usb") {
        return Bus::Usb;
    }
    if name.starts_with("nvme") {
        return Bus::Nvme;
    }
    if name.starts_with("mmcblk") {
        return match device_type.map(str::trim) {
            Some("SD") => Bus::Sd,
            _ => Bus::Mmc,
        };
    }
    if devpath.contains("/ata") {
        return Bus::Sata;
    }
    if name.starts_with("sd") || name.starts_with("sr") {
        return Bus::Scsi;
    }
    Bus::Other
}

/// The entry as a listed disk, or `None` when it is not one to list (a
/// skipped kind, a loop device without a file, a disk with no media, an
/// unusable geometry).
pub(super) fn device_info(entry: &BlockEntry) -> Option<DeviceInfo> {
    let name = entry.name.as_str();
    if is_skipped_name(name) {
        return None;
    }
    let is_loop = name.starts_with("loop");
    if is_loop && !is_listed_loop(entry.loop_backing.as_deref()) {
        return None;
    }
    let device_type = entry.device_type.as_deref().map(str::trim);
    let optical = name.starts_with("sr") || device_type == Some("5");
    let bus = bus_of(name, &entry.devpath, device_type);
    let size = entry.size_units.checked_mul(512)?;
    let (size, sector_size, media_present) = if size == 0 {
        if !optical {
            // A card reader with no card, or a disk the kernel gave up on.
            return None;
        }
        (0, 2048, false)
    } else {
        if !is_legal_sector_size(entry.logical_block)
            || !size.is_multiple_of(u64::from(entry.logical_block))
        {
            return None;
        }
        (size, entry.logical_block, true)
    };
    let model = if is_loop {
        let file = entry.loop_backing.as_deref().unwrap_or("").trim();
        let file = file.rsplit('/').next().unwrap_or(file);
        Some(format!("Loop device ({file})"))
    } else {
        let parts: Vec<&str> = [entry.vendor.as_deref(), entry.model.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    };
    Some(DeviceInfo {
        path: PathBuf::from("/dev").join(name),
        model,
        size,
        sector_size,
        removable: entry.removable || matches!(bus, Bus::Usb | Bus::Sd),
        bus,
        optical,
        burner: optical && entry.burner,
        media_present,
        stable_path: entry.by_id.clone(),
    })
}

/// Of the `/dev/disk/by-id` names that lead to one disk, the one to show:
/// a bus-and-model name (`usb-…`, `ata-…`, `nvme-Samsung…`) before a bare
/// identifier (`wwn-…`, `nvme-eui.…`), then the first in name order.
pub(super) fn preferred_by_id<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let bare = |n: &str| n.starts_with("wwn-") || n.starts_with("nvme-eui.");
    names
        .into_iter()
        .min_by(|a, b| (bare(a), *a).cmp(&(bare(b), *b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, devpath: &str) -> BlockEntry {
        BlockEntry {
            name: name.into(),
            devpath: devpath.into(),
            size_units: 2048 * 1024,
            logical_block: 512,
            ..BlockEntry::default()
        }
    }

    #[test]
    fn a_usb_stick_is_listed_removable_with_its_model() {
        let mut e = entry(
            "sdb",
            "/sys/devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host3/target3:0:0/3:0:0:0/block/sdb",
        );
        e.vendor = Some("SanDisk ".into());
        e.model = Some("Cruzer Blade    ".into());
        e.by_id = Some("/dev/disk/by-id/usb-SanDisk_Cruzer_Blade_0123-0:0".into());
        let info = device_info(&e).unwrap();
        assert_eq!(info.path, PathBuf::from("/dev/sdb"));
        assert_eq!(info.model.as_deref(), Some("SanDisk Cruzer Blade"));
        assert_eq!((info.size, info.sector_size), (1 << 30, 512));
        assert_eq!(info.bus, Bus::Usb);
        assert!(info.removable && info.media_present && !info.optical);
        assert!(info.stable_path.is_some());
    }

    #[test]
    fn buses_follow_the_name_and_the_sysfs_path() {
        assert_eq!(
            bus_of(
                "sda",
                "/sys/devices/pci0000:00/0000:00:17.0/ata1/host0/target0:0:0/0:0:0:0/block/sda",
                None
            ),
            Bus::Sata
        );
        assert_eq!(
            bus_of(
                "nvme0n1",
                "/sys/devices/pci0000:00/0000:00:1d.0/0000:3d:00.0/nvme/nvme0/nvme0n1",
                None
            ),
            Bus::Nvme
        );
        assert_eq!(
            bus_of(
                "mmcblk0",
                "/sys/devices/platform/mmc0/block/mmcblk0",
                Some("SD\n")
            ),
            Bus::Sd
        );
        assert_eq!(
            bus_of(
                "mmcblk1",
                "/sys/devices/platform/mmc1/block/mmcblk1",
                Some("MMC")
            ),
            Bus::Mmc
        );
        // A USB card reader is USB first.
        assert_eq!(
            bus_of("sdc", "/sys/devices/x/usb1/1-2/host5/block/sdc", Some("0")),
            Bus::Usb
        );
        assert_eq!(
            bus_of("sdd", "/sys/devices/virtual/hostX/block/sdd", None),
            Bus::Scsi
        );
        assert_eq!(
            bus_of("loop0", "/sys/devices/virtual/block/loop0", None),
            Bus::Other
        );
        assert_eq!(
            bus_of("vda", "/sys/devices/pci0000:00/virtio1/block/vda", None),
            Bus::Other
        );
    }

    #[test]
    fn ram_mapper_raid_and_fileless_loops_are_left_out() {
        for name in [
            "ram0",
            "zram0",
            "dm-0",
            "md127",
            "nbd0",
            "fd0",
            "mtdblock0",
            "zd16",
            "",
        ] {
            assert!(
                device_info(&entry(name, "/sys/devices/virtual/block/x")).is_none(),
                "{name}"
            );
        }
        let mut lo = entry("loop0", "/sys/devices/virtual/block/loop0");
        assert!(device_info(&lo).is_none());
        lo.loop_backing = Some("  \n".into());
        assert!(device_info(&lo).is_none());
        lo.loop_backing = Some("/var/lib/snapd/snaps/core22_1380.snap\n".into());
        assert!(device_info(&lo).is_none());
        lo.loop_backing = Some("/root/y4/fat32.img\n".into());
        let info = device_info(&lo).unwrap();
        assert_eq!(info.model.as_deref(), Some("Loop device (fat32.img)"));
        assert_eq!(info.bus, Bus::Other);
        assert!(!info.removable);
    }

    #[test]
    fn an_empty_optical_drive_is_listed_and_an_empty_reader_is_not() {
        let mut sr = entry("sr0", "/sys/devices/pci0000:00/ata2/host1/block/sr0");
        sr.size_units = 0;
        sr.logical_block = 2048;
        let info = device_info(&sr).unwrap();
        assert!(info.optical && !info.media_present);
        assert_eq!((info.size, info.sector_size), (0, 2048));
        // With a disc in it.
        sr.size_units = 4 * 1024 * 1024;
        let info = device_info(&sr).unwrap();
        assert!(info.optical && info.media_present);
        assert_eq!(info.sector_size, 2048);
        // A SCSI peripheral of type 5 is optical whatever its name.
        let mut cd = entry("sdz", "/sys/devices/x/usb1/block/sdz");
        cd.device_type = Some("5\n".into());
        assert!(device_info(&cd).unwrap().optical);
        // A card reader with no card.
        let mut reader = entry("sde", "/sys/devices/x/usb1/block/sde");
        reader.size_units = 0;
        assert!(device_info(&reader).is_none());
    }

    #[test]
    fn hostile_geometry_is_left_out_without_panicking() {
        let mut e = entry("sdb", "/sys/devices/x/ata1/block/sdb");
        e.logical_block = 3;
        assert!(device_info(&e).is_none());
        e.logical_block = 0;
        assert!(device_info(&e).is_none());
        e.logical_block = 4096;
        e.size_units = 9; // 4608 bytes: not a whole number of 4 KiB sectors
        assert!(device_info(&e).is_none());
        e.size_units = u64::MAX;
        assert!(device_info(&e).is_none());
    }

    #[test]
    fn the_by_id_name_with_a_model_wins() {
        assert_eq!(
            preferred_by_id([
                "wwn-0x5000",
                "ata-Samsung_SSD_870_S123",
                "ata-Samsung_SSD_870_S123"
            ]),
            Some("ata-Samsung_SSD_870_S123")
        );
        assert_eq!(
            preferred_by_id(["nvme-eui.0025", "nvme-WD_Black_SN850_2104"]),
            Some("nvme-WD_Black_SN850_2104")
        );
        assert_eq!(preferred_by_id(["wwn-0x2", "wwn-0x1"]), Some("wwn-0x1"));
        assert_eq!(preferred_by_id([]), None);
    }
}

#[cfg(test)]
mod cdrom_info_tests {
    use super::cdrom_writers;

    /// The file as the kernel prints it with two drives, a DVD writer and a DVD reader.
    const TWO_DRIVES: &str = "CD-ROM information, Id: cdrom.c 3.20 2003/12/17\n\ndrive name:\t\tsr1\tsr0\ndrive speed:\t\t48\t48\ndrive # of slots:\t1\t1\nCan close tray:\t\t1\t1\nCan read DVD:\t\t1\t1\nCan write CD-R:\t\t1\t0\nCan write CD-RW:\t1\t0\nCan write DVD-R:\t1\t0\nCan write DVD-RAM:\t1\t0\nCan read MRW:\t\t1\t1\nCan write MRW:\t\t1\t0\nCan write RAM:\t\t1\t0\n";
    /// The file with no drive (measured in WSL 2, kali-linux, 2026-12-13).
    const NO_DRIVE: &str = "CD-ROM information, Id: cdrom.c 3.20 2003/12/17\n\ndrive name:\t\ndrive speed:\t\nCan write CD-R:\t\nCan write CD-RW:\nCan write DVD-R:\nCan write DVD-RAM:\nCan write MRW:\t\nCan write RAM:\t\n";

    #[test]
    fn the_writing_drives_are_the_ones_with_a_write_row_set() {
        assert_eq!(cdrom_writers(TWO_DRIVES), ["sr1"]);
        assert!(cdrom_writers(NO_DRIVE).is_empty());
        assert!(cdrom_writers("").is_empty());
    }

    #[test]
    fn hostile_text_gives_no_burner_and_no_panic() {
        // More columns than names, rows before the names, a name row twice, binary junk.
        let text = "Can write CD-R:\t1\t1\ndrive name:\ta\nCan write CD-R:\t1\t1\t1\ndrive name:\tb\nCan write DVD-R:\t\u{0}\u{1}1\n";
        assert!(cdrom_writers(text).is_empty());
        let long = format!(
            "drive name:{}\nCan write CD-R:{}",
            " x".repeat(100_000),
            " 1".repeat(100_000)
        );
        assert!(cdrom_writers(&long).len() <= 256);
    }
}
