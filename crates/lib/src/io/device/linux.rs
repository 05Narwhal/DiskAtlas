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

//! Linux: `/dev/sdX`, `/dev/nvme*`, `/dev/mmcblk*` and loop devices, for
//! reading and (Y3 F3) for writing a partition.
//!
//! Geometry comes from sysfs (no ioctl, no `unsafe`). A volume of the disk
//! that is mounted, used as swap or held by another device (LVM, RAID,
//! encryption) refuses writing; the refusal is checked from sysfs,
//! `/proc/self/mountinfo` and `/proc/swaps`, **fails closed** when any of
//! them cannot be read, and is backed by the kernel itself: the write handle
//! is opened with `O_EXCL`, which fails with `EBUSY` when anything holds the
//! disk or one of its partitions. When the user may not open the device, the
//! descriptor comes from udisks2 (`udisks.rs`), which asks polkit.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;

use super::mounts::{self, BlockDev, MAX_LISTING};
use super::posix::{Access, Geometry, mounted_refusal};
use super::udisks;
use super::{DeviceInfo, MountedVolume, sysfs};
use crate::error::{Error, IoContext, Result};

const SYSFS: &str = "/sys/class/block";

fn context(op: &'static str, path: &Path) -> IoContext {
    IoContext::Path {
        op,
        path: path.to_path_buf(),
    }
}

fn refuse(reason: impl Into<std::borrow::Cow<'static, str>>) -> Error {
    Error::ReadOnly {
        reason: reason.into(),
    }
}

/// The kernel name of the whole-disk block device at `path` (`sdb`,
/// `nvme0n1`, `loop0`), after following links such as `/dev/disk/by-id/...`.
/// Refuses a node that is not a block device or is a partition.
pub(super) fn disk_name(path: &Path) -> Result<String> {
    let canonical = fs::canonicalize(path).map_err(|e| Error::io(context("opening", path), e))?;
    let meta = fs::metadata(&canonical).map_err(|e| Error::io(context("opening", path), e))?;
    if !meta.file_type().is_block_device() {
        return Err(refuse("this is not a block device"));
    }
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.contains('/'))
        .ok_or_else(|| refuse("the device name is not usable"))?
        .to_string();
    let dir = Path::new(SYSFS).join(&name);
    if !dir.is_dir() {
        return Err(Error::io(
            context("opening", path),
            io::Error::new(
                io::ErrorKind::NotFound,
                "the kernel does not list this device",
            ),
        ));
    }
    if dir.join("partition").exists() {
        return Err(refuse(
            "this is a partition: open the whole disk and give the partition's range",
        ));
    }
    Ok(name)
}

fn read_sysfs(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let head = bytes.get(..4096).unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(head).trim().to_string())
}

/// Size and logical sector size of the disk `name`, from sysfs. `size` is
/// counted in 512-byte units whatever the sector size is.
fn disk_geometry(name: &str) -> io::Result<Geometry> {
    let dir = Path::new(SYSFS).join(name);
    let bad = |what| io::Error::new(io::ErrorKind::InvalidData, what);
    let units: u64 = read_sysfs(&dir.join("size"))?
        .parse()
        .map_err(|_| bad("the size of the device is unreadable"))?;
    let sector: u32 = read_sysfs(&dir.join("queue/logical_block_size"))?
        .parse()
        .map_err(|_| bad("the sector size of the device is unreadable"))?;
    let len = units
        .checked_mul(512)
        .ok_or_else(|| bad("the size of the device overflows"))?;
    Geometry::checked(len, sector)
}

pub(super) fn geometry(path: &Path) -> Result<Geometry> {
    let name = disk_name(path)?;
    disk_geometry(&name).map_err(|e| Error::io(context("opening", path), e))
}

fn parse_dev(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.trim().split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The disk and each of its partitions, with whether something sits on them.
fn block_devs(disk: &str) -> io::Result<Vec<BlockDev>> {
    let dir = Path::new(SYSFS).join(disk);
    let one = |name: &str, dir: &Path| -> io::Result<BlockDev> {
        let (major, minor) = parse_dev(&read_sysfs(&dir.join("dev"))?).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "a device number is unreadable")
        })?;
        let held = match fs::read_dir(dir.join("holders")) {
            Ok(mut it) => it.next().is_some(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        Ok(BlockDev {
            name: name.to_string(),
            major,
            minor,
            held,
        })
    };
    let mut devs = vec![one(disk, &dir)?];
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(disk) && entry.path().join("partition").exists() {
            devs.push(one(name, &entry.path())?);
        }
    }
    Ok(devs)
}

fn read_listing(path: &str) -> io::Result<String> {
    use std::io::Read;
    let mut text = String::new();
    let limit = u64::try_from(MAX_LISTING).unwrap_or(u64::MAX);
    File::open(path)?.take(limit).read_to_string(&mut text)?;
    Ok(text)
}

/// Every volume of the disk at `path` that is mounted, used as swap or held
/// by another device. An error means the answer is unknown.
pub(super) fn busy_volumes(path: &Path) -> Result<Vec<(MountedVolume, &'static str)>> {
    let disk = disk_name(path)?;
    let unknown = |e: io::Error| Error::io(context("checking the mounts of", path), e);
    let devs = block_devs(&disk).map_err(unknown)?;
    let mounts = mounts::parse_mountinfo(&read_listing("/proc/self/mountinfo").map_err(unknown)?);
    let swaps = mounts::parse_swaps(&read_listing("/proc/swaps").map_err(unknown)?);
    Ok(mounts::busy_devices(&devs, &mounts, &swaps)
        .into_iter()
        .map(|b| {
            (
                MountedVolume {
                    device: Path::new("/dev").join(&b.name),
                    mount_point: b.mount_point,
                },
                b.why,
            )
        })
        .collect())
}

/// The volumes of the disk at `path` that are mounted (for an "Unmount it
/// first" button).
pub(super) fn mounted_volumes(path: &Path) -> Result<Vec<MountedVolume>> {
    Ok(busy_volumes(path)?
        .into_iter()
        .filter(|(v, _)| v.mount_point.is_some())
        .map(|(v, _)| v)
        .collect())
}

/// Refuses while any volume of the disk is busy.
pub(super) fn ensure_unmounted(path: &Path) -> Result<()> {
    let busy = busy_volumes(path)?;
    if busy.is_empty() {
        return Ok(());
    }
    let volumes: Vec<MountedVolume> = busy.iter().map(|(v, _)| v.clone()).collect();
    let why = busy.first().map_or("is in use", |(_, why)| *why);
    Err(mounted_refusal(&volumes, why))
}

/// Opens the device: read-only, or read-write with `O_EXCL | O_SYNC` (the
/// kernel refuses with `EBUSY` when anything holds the disk or a partition;
/// a write that returns is on the medium or in the drive's cache). Without
/// the right to open it, the descriptor comes from udisks2: for
/// [`Access::Read`] without a dialog (`AccessDenied` when polkit would need
/// one), otherwise polkit may ask.
pub(super) fn open_file(path: &Path, access: Access) -> Result<File> {
    let write = access == Access::Write;
    let mut options = OpenOptions::new();
    options.read(true);
    if write {
        options
            .write(true)
            .custom_flags((OFlags::EXCL | OFlags::SYNC).bits().cast_signed());
    }
    match options.open(path) {
        Ok(file) => Ok(file),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && access == Access::Read => {
            udisks::open_device(path, false, false).map_err(|_| Error::AccessDenied {
                context: context("opening", path),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            udisks::open_device(path, write, true)
        }
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::BUSY.raw_os_error()) => Err(refuse(
            "the disk or one of its volumes is in use by the system: unmount it first",
        )),
        Err(e) => Err(Error::io(
            context(
                if write {
                    "opening for writing"
                } else {
                    "opening"
                },
                path,
            ),
            e,
        )),
    }
}

/// Most `/sys/block` entries and `/dev/disk/by-id` links the listing looks
/// at: far above any real machine, a bound against a hostile or broken sysfs.
const MAX_ENTRIES: usize = 4096;

/// A sysfs attribute as trimmed text, `None` when it is missing or unreadable.
fn attr(dir: &Path, name: &str) -> Option<String> {
    read_sysfs(&dir.join(name)).ok().filter(|s| !s.is_empty())
}

/// For each disk name, the `/dev/disk/by-id` link to show (see
/// [`sysfs::preferred_by_id`]). Empty when udev keeps no such folder (WSL,
/// containers).
fn by_id_names() -> std::collections::HashMap<String, PathBuf> {
    let mut found: std::collections::HashMap<String, Vec<String>> = Default::default();
    let Ok(dir) = fs::read_dir("/dev/disk/by-id") else {
        return Default::default();
    };
    for entry in dir.flatten().take(MAX_ENTRIES) {
        let link = entry.file_name();
        let Some(link) = link.to_str() else { continue };
        let Ok(target) = fs::canonicalize(entry.path()) else {
            continue;
        };
        if let Some(disk) = target.file_name().and_then(|n| n.to_str()) {
            found
                .entry(disk.to_string())
                .or_default()
                .push(link.to_string());
        }
    }
    found
        .into_iter()
        .filter_map(|(disk, links)| {
            let best = sysfs::preferred_by_id(links.iter().map(String::as_str))?;
            Some((disk, Path::new("/dev/disk/by-id").join(best)))
        })
        .collect()
}

/// Every whole disk the kernel lists under `/sys/block`, in device-number
/// order (Y4 F5). Partitions are not listed (the app reads the map itself);
/// what is left out and why is [`sysfs::device_info`]'s. An entry that cannot
/// be read is left out; only a missing `/sys/block` is an error.
pub(super) fn list() -> Result<Vec<DeviceInfo>> {
    let root = Path::new("/sys/block");
    let entries = fs::read_dir(root).map_err(|e| Error::io(context("listing", root), e))?;
    let by_id = by_id_names();
    // Which drives write discs: the kernel's own table, no device is opened.
    let writers = fs::read_to_string("/proc/sys/dev/cdrom/info")
        .map(|t| sysfs::cdrom_writers(&t))
        .unwrap_or_default();
    let mut listed: Vec<((u32, u32), DeviceInfo)> = Vec::new();
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if sysfs::is_skipped_name(name) {
            continue;
        }
        let dir = Path::new(SYSFS).join(name);
        let Some(dev) = attr(&dir, "dev").as_deref().and_then(parse_dev) else {
            continue;
        };
        let devpath = fs::canonicalize(entry.path())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let model = attr(&dir, "device/model").or_else(|| attr(&dir, "device/name"));
        let block = sysfs::BlockEntry {
            name: name.to_string(),
            devpath,
            removable: attr(&dir, "removable").as_deref() == Some("1"),
            size_units: attr(&dir, "size").and_then(|s| s.parse().ok()).unwrap_or(0),
            logical_block: attr(&dir, "queue/logical_block_size")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            vendor: attr(&dir, "device/vendor"),
            model,
            device_type: attr(&dir, "device/type"),
            loop_backing: attr(&dir, "loop/backing_file"),
            by_id: by_id.get(name).cloned(),
            burner: writers.iter().any(|w| w == name),
        };
        if let Some(info) = sysfs::device_info(&block) {
            listed.push((dev, info));
        }
    }
    listed.sort_by_key(|a| a.0);
    Ok(listed.into_iter().map(|(_, info)| info).collect())
}

/// Unmounts one volume through udisks2 (polkit asks for the password).
pub(super) fn unmount(device: &Path) -> Result<()> {
    udisks::unmount(device)
}

/// Mounts one volume through udisks2.
pub(super) fn mount(device: &Path) -> Result<PathBuf> {
    udisks::mount(device)
}

/// The loop-device run of Y3 F3 (ignored: `tools/y3/f3-loop-test.sh` makes the
/// image and the device and runs it as root in WSL). Writes only to a loop
/// device whose backing file lies under `Y3_F3_ALLOWED`, never to a real disk.
#[cfg(test)]
mod loop_tests {
    use super::*;
    use crate::io::block::{BlockSource, BlockTarget};

    fn env(name: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
    }

    /// Refuses anything that is not `/dev/loopN` backed by a file under the
    /// allowed folder.
    fn checked_loop() -> PathBuf {
        let dev = PathBuf::from(env("Y3_F3_LOOP"));
        let name = dev
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        assert!(
            dev.parent() == Some(Path::new("/dev"))
                && name
                    .strip_prefix("loop")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "not a loop device: {dev:?}"
        );
        let backing = fs::read_to_string(format!("/sys/block/{name}/loop/backing_file")).unwrap();
        assert!(
            backing.trim().starts_with(&env("Y3_F3_ALLOWED")),
            "backing file {backing}"
        );
        dev
    }

    fn range() -> (u64, u64) {
        (
            env("Y3_F3_START").parse().unwrap(),
            env("Y3_F3_LEN").parse().unwrap(),
        )
    }

    /// Run with the partition unmounted.
    #[test]
    #[ignore = "needs a loop device: tools/y3/f3-loop-test.sh"]
    fn unmounted_partition_opens_and_stays_in_its_range() {
        let dev = checked_loop();
        let (start, len) = range();
        let before = fs::read(&dev).unwrap();
        let target = crate::io::device::open_writable(&dev, start, len).unwrap();
        assert_eq!((target.len(), target.sector_size()), (len, 512));
        let mut ntfs = [0u8; 8];
        target.read_at(3, &mut ntfs).unwrap();
        assert_eq!(&ntfs, b"NTFS    ");
        let sector = [0xA5u8; 512];
        target.write_at(4096, &sector).unwrap();
        target.flush().unwrap();
        let mut back = [0u8; 512];
        target.read_at(4096, &mut back).unwrap();
        assert_eq!(back, sector);
        // Unaligned and out-of-range writes are refused and change nothing.
        assert!(target.write_at(1, &sector).is_err());
        assert!(target.write_at(4096, &sector[..100]).is_err());
        assert!(target.write_at(len, &sector).is_err());
        drop(target);
        let after = fs::read(&dev).unwrap();
        let (s, e) = (start as usize + 4096, start as usize + 4096 + 512);
        assert_eq!(after[s..e], sector);
        assert!(
            before[..s] == after[..s] && before[e..] == after[e..],
            "bytes outside the sector changed"
        );
        // Not exactly one partition: refused.
        for (a, l) in [(start, len - 512), (start + 512, len), (0, len + start)] {
            assert!(matches!(
                crate::io::device::open_writable(&dev, a, l),
                Err(Error::ReadOnly { .. })
            ));
        }
        // A partition node is not a disk.
        let part = format!("{}p1", dev.display());
        assert!(matches!(
            crate::io::device::open_writable(Path::new(&part), start, len),
            Err(Error::ReadOnly { .. })
        ));
    }

    /// Run with the partition mounted (the script does that first).
    #[test]
    #[ignore = "needs a loop device: tools/y3/f3-loop-test.sh"]
    fn mounted_partition_is_refused() {
        let dev = checked_loop();
        let (start, len) = range();
        let err = crate::io::device::open_writable(&dev, start, len).unwrap_err();
        assert!(
            matches!(&err, Error::ReadOnly { reason } if reason.contains("unmount")),
            "{err:?}"
        );
        let mounted = crate::io::device::mounted_volumes(&dev).unwrap();
        assert!(
            mounted.iter().any(|m| m.mount_point.is_some()),
            "{mounted:?}"
        );
    }
}
