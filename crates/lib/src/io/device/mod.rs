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

//! Physical disk enumeration and raw read access.
//!
//! [`list`] names the disks the system reports and needs no administrator
//! rights. [`open`] opens one for reading, read-only; without the rights to
//! do so it fails with
//! [`Error::AccessDenied`](crate::error::Error::AccessDenied), which the app
//! shows as "needs elevation". Only Windows is implemented so far; elsewhere
//! `list` is empty and `open` is unsupported.

use std::io;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::io::block::{BlockSource, BlockTarget};

#[cfg(all(test, target_os = "linux"))]
mod drive_tests;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(unix, test))]
mod mounts;
#[cfg(unix)]
mod posix;
#[cfg(any(target_os = "linux", test))]
mod sysfs;
#[cfg(target_os = "linux")]
mod udisks;
#[cfg(target_os = "windows")]
mod windows;

mod volumes;
pub mod write_guard;
pub use volumes::{BitLockerState, VolumeEntry, unlock_bitlocker, volume_for_extent, volumes};

/// A physical disk the system reports.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeviceInfo {
    /// The path [`open`] takes, such as `\\.\PhysicalDrive3`.
    pub path: PathBuf,
    /// Vendor and product, trimmed; `None` if the device gives neither.
    pub model: Option<String>,
    /// Size in bytes.
    pub size: u64,
    /// Logical sector size in bytes: a power of two from 512 to 65536.
    pub sector_size: u32,
    /// Removable media, or attached over USB.
    pub removable: bool,
    /// The bus the device sits on.
    pub bus: Bus,
    /// A CD, DVD or Blu-ray drive.
    pub optical: bool,
    /// The drive can write discs (Y4 F7): CD, DVD or Blu-ray, from the drive's own write features
    /// (Windows: GET CONFIGURATION on a read-only handle; Linux: the kernel's
    /// `/proc/sys/dev/cdrom/info`). Always false for a fixed disk, and on macOS (not read there
    /// yet). Burning needs it and a confirmed Burn; listing never opens a drive for writing.
    pub burner: bool,
    /// Media is in the drive. Always true for a fixed disk; false for an
    /// empty optical drive, which is listed with size 0 and sector size 2048.
    pub media_present: bool,
    /// A name for the disk that stays the same across plugs and boots, when
    /// the system keeps one: Linux's `/dev/disk/by-id/…` link (Y4 F5).
    /// `None` on Windows and macOS, whose [`path`](Self::path) is what they
    /// offer.
    pub stable_path: Option<PathBuf>,
}

/// The bus a storage device is attached to, for the sidebar icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Bus {
    /// USB.
    Usb,
    /// SD card.
    Sd,
    /// MMC or eMMC.
    Mmc,
    /// SATA or ATA.
    Sata,
    /// NVMe.
    Nvme,
    /// SCSI or SAS.
    Scsi,
    /// Anything else, or a value the driver made up.
    Other,
}

/// Every physical disk, in device-number order. Needs no administrator rights.
///
/// A disk that cannot be queried, has no media, or reports an unusable
/// sector size is left out rather than failing the whole list.
///
/// **Linux** (Y4 F5) reads `/sys/block` (RAM disks, device-mapper and MD
/// volumes and snap loop devices are left out; a loop device with a backing
/// file is listed, which is how a disk image attached with `losetup` shows),
/// and the stable name from `/dev/disk/by-id`. **macOS** asks `diskutil` for
/// the whole physical disks. Plugs and unplugs are seen by listing again: the
/// app does that every few seconds, and a listing reads only small text files.
pub fn list() -> Result<Vec<DeviceInfo>> {
    #[allow(unused_mut)]
    let mut listed = list_host()?;
    #[cfg(feature = "emulated-burner")]
    listed.extend(crate::fs::emulated_burner::list());
    Ok(listed)
}

fn list_host() -> Result<Vec<DeviceInfo>> {
    #[cfg(target_os = "windows")]
    {
        windows::list()
    }
    #[cfg(target_os = "linux")]
    {
        linux::list()
    }
    #[cfg(target_os = "macos")]
    {
        macos::list()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Ok(Vec::new())
    }
}

/// Ejects the media or the device at `path` (a [`DeviceInfo::path`]): [`lock_for_eject`], then
/// [`EjectLock::eject`].
///
/// Windows locks and dismounts every host volume on it, then ejects the
/// media (removable and optical) or asks Plug and Play to eject the USB disk.
/// When another program holds a volume this fails with
/// [`Error::InUse`](crate::error::Error::InUse). Elsewhere it is unsupported.
pub fn eject(path: &Path) -> Result<()> {
    let mut lock = lock_for_eject(path)?;
    lock.eject()
}

/// The host volumes of a drive, locked and dismounted for an eject. Dropping it gives them back.
#[derive(Debug)]
pub struct EjectLock {
    #[cfg(target_os = "windows")]
    inner: windows::EjectLock,
}

/// The first half of [`eject`]: takes the host volumes of the drive at `path` away from the host,
/// which fails with [`Error::InUse`](crate::error::Error::InUse) while another program (or this
/// one) holds a file or folder on one. A caller can so learn that the disk can go before it
/// closes what it has open on the disk itself. Unsupported away from Windows.
pub fn lock_for_eject(path: &Path) -> Result<EjectLock> {
    #[cfg(target_os = "windows")]
    {
        windows::lock_for_eject(path).map(|inner| EjectLock { inner })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err(crate::error::Error::unsupported("eject on this platform"))
    }
}

impl EjectLock {
    /// The second half of [`eject`]: ejects the media or the disk. After
    /// [`Error::InUse`](crate::error::Error::InUse) (something still holds the disk itself) it
    /// may be called again.
    pub fn eject(&mut self) -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            self.inner.eject()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err(crate::error::Error::unsupported("eject on this platform"))
        }
    }
}

/// The roots under which the host has the volumes of the disk or optical drive at `path` (a
/// [`DeviceInfo::path`]): its drive letters, such as `E:\`, and the `\\?\Volume{…}\` path of each
/// volume on the disk, so that one without a letter is named too. What a program holds below one
/// of these keeps [`eject`] from succeeding. Empty for other paths and on other platforms.
/// Blocking: it asks the drives.
pub fn drive_roots_on(path: &Path) -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut roots = windows::letter_roots_on(path);
        let disk = path.as_os_str();
        roots.extend(
            volumes()
                .unwrap_or_default()
                .into_iter()
                .filter(|v| {
                    v.disk
                        .as_deref()
                        .is_some_and(|d| d.as_os_str().eq_ignore_ascii_case(disk))
                })
                .map(|v| v.guid_path),
        );
        roots
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Vec::new()
    }
}

/// The host kept away from a disc while it is burned: Windows volumes locked and dismounted,
/// held until this is dropped. Linux volumes are unmounted when it is made (the host mounts the
/// disc again when it sees it change); nothing is held.
#[derive(Debug, Default)]
pub struct DiscHold {
    #[cfg(target_os = "windows")]
    _volumes: Vec<std::fs::File>,
}

/// Gets the host's own mount of the disc in the optical drive at `path` out of the way before
/// the first write (`y4-writers.md` section 10, "exclusive access"): Windows locks and
/// dismounts the disc's volume, Linux unmounts what is mounted from the drive through udisks2,
/// macOS does nothing here (burning is refused there). A blank disc has nothing to hold. A
/// volume another program is using is an error naming it ([`Error::InUse`](crate::error::Error::InUse)).
pub fn hold_disc(path: &Path) -> Result<DiscHold> {
    #[cfg(target_os = "windows")]
    {
        windows::hold_optical(path).map(|_volumes| DiscHold { _volumes })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for volume in posix::mounted_volumes(path)? {
            posix::unmount(&volume.device)?;
        }
        Ok(DiscHold::default())
    }
    #[cfg(not(any(target_os = "windows", all(unix, not(target_os = "macos")))))]
    {
        let _ = path;
        Ok(DiscHold::default())
    }
}

/// Closes the tray of an optical drive at `path` (or loads its media).
pub fn load_media(path: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        windows::load_media(path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Err(crate::error::Error::unsupported(
            "loading media on this platform",
        ))
    }
}

/// True when the drive or mount holding `root` is a removable one (removable media, or attached
/// over USB). False when that cannot be told, as for a network path. Blocking: it asks the
/// drives.
pub fn on_removable_disk(root: &Path) -> bool {
    // Windows asks only the disk under that letter: another drive that is slow to answer does
    // not matter. A volume without a letter counts as not removable.
    #[cfg(windows)]
    {
        windows::on_removable_disk(root)
    }
    #[cfg(not(windows))]
    {
        let mut mounts = Vec::new();
        for disk in list().unwrap_or_default() {
            let points = mounted_volumes(&disk.path).unwrap_or_default();
            let points = points.into_iter().filter_map(|volume| volume.mount_point);
            mounts.extend(points.map(|point| (point, disk.removable)));
        }
        removable_at(root, &mounts)
    }
}

/// Whether the mount holding `root` (the deepest that does) is on a removable disk.
#[cfg(any(test, not(windows)))]
fn removable_at(root: &Path, mounts: &[(PathBuf, bool)]) -> bool {
    mounts
        .iter()
        .filter(|(at, _)| root.starts_with(at))
        .max_by_key(|(at, _)| at.as_os_str().len())
        .is_some_and(|&(_, removable)| removable)
}

/// Whether a disk with these properties can be ejected by the user: removable media, an optical
/// drive, or one on a USB, SD or MMC bus. The app offers Eject by this rule.
#[must_use]
pub fn is_ejectable(removable: bool, optical: bool, bus: Bus) -> bool {
    removable || optical || matches!(bus, Bus::Usb | Bus::Sd | Bus::Mmc)
}

/// Whether the disk under the drive-letter root `root` can leave while the computer runs: one
/// [`is_ejectable`] accepts, one Windows calls hot-pluggable (an external eSATA or Thunderbolt
/// enclosure) or a file-backed virtual disk (an attached VHD). A program that holds its volume
/// open keeps it from going, so the index service leaves such a disk alone. False when it cannot
/// be told, and away from Windows. Blocking.
#[must_use]
pub fn on_detachable_disk(root: &Path) -> bool {
    #[cfg(windows)]
    {
        windows::on_detachable_disk(root)
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        false
    }
}

/// A host volume (a drive letter on Windows) and the physical disk it lives on.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostVolume {
    /// The volume root, such as `C:\`.
    pub root: PathBuf,
    /// The [`DeviceInfo::path`] of the disk holding it, such as
    /// `\\.\PhysicalDrive0`.
    pub disk: PathBuf,
}

/// Every host drive letter whose volume sits on one physical disk, in letter
/// order. Needs no administrator rights.
///
/// A letter that cannot be queried (network drive, empty card reader, a
/// volume spanning several disks) is left out. Empty on other platforms.
pub fn host_volumes() -> Result<Vec<HostVolume>> {
    #[cfg(target_os = "windows")]
    {
        windows::host_volumes()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(Vec::new())
    }
}

/// Opens a disk for reading. Without rights this fails with
/// [`Error::AccessDenied`](crate::error::Error::AccessDenied).
pub fn open(path: &Path) -> Result<DeviceSource> {
    #[cfg(target_os = "windows")]
    {
        windows::open(path).map(|inner| DeviceSource { inner })
    }
    #[cfg(unix)]
    {
        posix::open(path).map(|inner| DeviceSource { inner })
    }
    #[cfg(not(any(target_os = "windows", unix)))]
    {
        let _ = path;
        Err(crate::error::Error::unsupported(
            "physical disks on this platform",
        ))
    }
}

/// A physical disk opened read-only, as a [`BlockSource`].
///
/// Reads of any byte range are allowed; ranges that do not start and end on
/// a sector boundary go through a bounce buffer. Wrap it in a
/// [`CachedSource`](super::cache::CachedSource) for repeated reads.
#[derive(Debug)]
pub struct DeviceSource {
    inner: Inner,
}

#[cfg(target_os = "windows")]
type Inner = windows::Device;

#[cfg(unix)]
type Inner = posix::Source;

/// No device can be opened on this platform yet, so no value exists.
#[cfg(not(any(target_os = "windows", unix)))]
#[derive(Debug)]
enum Inner {}

impl BlockSource for DeviceSource {
    fn len(&self) -> u64 {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.len()
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            match self.inner {}
        }
    }

    fn sector_size(&self) -> u32 {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.sector_size()
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            match self.inner {}
        }
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.read_at(offset, buf)
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            let _ = (offset, buf);
            match self.inner {}
        }
    }
}

/// Opens `len` bytes at `start` of the disk at `path` for reading and
/// writing, after the guard in [`write_guard`] has accepted the range: it
/// must be exactly one partition of the disk's own partition map that is
/// Apple HFS, NTFS or BitLocker (basic data type, with the volume's
/// signature) or APFS (with the container signature), or the whole disk when
/// it has no map and an HFS signature, and no Windows volume may have an
/// extent on the disk. The refusal is
/// [`Error::ReadOnly`](crate::error::Error::ReadOnly) with the reason.
///
/// The handle is opened with write-through caching. Offsets of the returned
/// target start at 0 at `start`.
///
/// **Windows** goes through the helper (the guard also refuses a disk with a
/// Windows volume on it). **Linux and macOS** (Y3 F3) refuse while any volume
/// of the disk is mounted ([`mounted_volumes`], [`unmount`]), read the disk
/// read-only for the guard first, and then open it for writing: on Linux with
/// `O_EXCL | O_SYNC` (or through udisks2 when the user may not open it), on
/// macOS through `authopen`, which asks for the password. macOS refuses an
/// APFS partition (macOS writes those itself).
pub fn open_writable(path: &Path, start: u64, len: u64) -> Result<WritableDevice> {
    open_writable_with(path, start, len, false)
}

/// [`open_writable`] for a range whose encrypted volume the caller already opened with its secret (a
/// read-only unlock proved it; Y4 C6): the guard does not look for a volume signature, which VeraCrypt
/// does not have, and decides everything else as before (see [`write_guard::check_write_range_with`]).
pub fn open_writable_container(path: &Path, start: u64, len: u64) -> Result<WritableDevice> {
    open_writable_with(path, start, len, true)
}

fn open_writable_with(
    path: &Path,
    start: u64,
    len: u64,
    container: bool,
) -> Result<WritableDevice> {
    #[cfg(target_os = "windows")]
    {
        let source = open(path)?;
        let volumes = volumes()?;
        write_guard::check_writable_full(&source, path, &volumes, start, len, true, container)?;
        windows::open_writable(path, start, len, source.sector_size())
            .map(|inner| WritableDevice { inner })
    }
    #[cfg(unix)]
    {
        posix::open_writable(path, start, len, container).map(|inner| WritableDevice { inner })
    }
    #[cfg(not(any(target_os = "windows", unix)))]
    {
        let _ = (path, start, len, container);
        Err(crate::error::Error::unsupported(
            "writing to physical disks on this platform",
        ))
    }
}

/// A volume of a disk that the host has mounted (Linux and macOS).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MountedVolume {
    /// The device node of the partition (or the disk), such as `/dev/sdb1`.
    pub device: PathBuf,
    /// Where the host mounted it, when it says.
    pub mount_point: Option<PathBuf>,
}

/// The volumes of the disk at `path` (`/dev/sdb`, `/dev/disk4`) that the host
/// has mounted, for an "Unmount it first" button. Linux also counts swap and
/// devices held by LVM, RAID or encryption in the refusal of [`open_writable`],
/// but lists here only what is mounted. An error means the answer is unknown.
/// Empty on Windows, whose volumes keep going through Windows.
pub fn mounted_volumes(path: &Path) -> Result<Vec<MountedVolume>> {
    #[cfg(unix)]
    {
        posix::mounted_volumes(path)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(Vec::new())
    }
}

/// Unmounts one volume (`/dev/sdb1`, `/dev/disk4s2`) without forcing:
/// Linux through udisks2 (polkit asks for the password), macOS through
/// `diskutil unmount`. A volume that is busy is an error.
pub fn unmount(volume: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        posix::unmount(volume)
    }
    #[cfg(not(unix))]
    {
        let _ = volume;
        Err(crate::error::Error::unsupported(
            "unmounting on this platform",
        ))
    }
}

/// Mounts a volume again, after "Turn writing off"; the mount point the host
/// chose (empty when it does not say).
pub fn mount(volume: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        posix::mount(volume)
    }
    #[cfg(not(unix))]
    {
        let _ = volume;
        Err(crate::error::Error::unsupported(
            "mounting on this platform",
        ))
    }
}

/// A byte range of a physical disk opened for reading and writing, as a
/// [`BlockTarget`]. On Windows writes must be sector-aligned in offset and length (the helper widens
/// them); on Linux and macOS any write is taken and the partial sectors at its ends are patched.
#[derive(Debug)]
pub struct WritableDevice {
    inner: WritableInner,
}

#[cfg(target_os = "windows")]
type WritableInner = windows::WritableDevice;

#[cfg(unix)]
type WritableInner = posix::Writable;

/// No device can be opened for writing on this platform, so no value exists.
#[cfg(not(any(target_os = "windows", unix)))]
#[derive(Debug)]
enum WritableInner {}

impl BlockSource for WritableDevice {
    fn len(&self) -> u64 {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.len()
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            match self.inner {}
        }
    }

    fn sector_size(&self) -> u32 {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.sector_size()
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            match self.inner {}
        }
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.read_at(offset, buf)
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            let _ = (offset, buf);
            match self.inner {}
        }
    }
}

impl BlockTarget for WritableDevice {
    fn write_at(&self, offset: u64, buf: &[u8]) -> Result<()> {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.write_at(offset, buf)
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            let _ = (offset, buf);
            match self.inner {}
        }
    }

    fn flush(&self) -> Result<()> {
        #[cfg(any(target_os = "windows", unix))]
        {
            self.inner.flush()
        }
        #[cfg(not(any(target_os = "windows", unix)))]
        {
            match self.inner {}
        }
    }
}

/// True for a sector size the block layer accepts: a power of two from 512
/// to 65536.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_legal_sector_size(size: u32) -> bool {
    size.is_power_of_two() && (512..=65536).contains(&size)
}

/// Fills `buf` with the bytes at `offset` from a device that only accepts
/// reads whose offset and length are multiples of `sector_size`.
///
/// `read(aligned_offset, chunk)` must fill `chunk` or fail; every call it
/// receives is sector-aligned in offset and length. An aligned request goes
/// straight into `buf`; any other is widened to the covering sectors, read
/// into a bounce buffer, and the requested bytes copied out. The caller
/// keeps the range inside a device whose size is a multiple of the sector
/// size, so the widened range never reaches past the end. Errors from
/// `read` pass through unchanged.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn read_aligned<F>(offset: u64, buf: &mut [u8], sector_size: u32, mut read: F) -> io::Result<()>
where
    F: FnMut(u64, &mut [u8]) -> io::Result<()>,
{
    if buf.is_empty() {
        return Ok(());
    }
    let sector = u64::from(sector_size);
    let zero = || io::Error::new(io::ErrorKind::InvalidInput, "sector size is zero");
    let too_large = || io::Error::new(io::ErrorKind::InvalidInput, "read range overflows");
    let len = u64::try_from(buf.len()).map_err(|_| too_large())?;
    let end = offset.checked_add(len).ok_or_else(too_large)?;
    let head = offset.checked_rem(sector).ok_or_else(zero)?;
    let tail = end.checked_rem(sector).ok_or_else(zero)?;
    if head == 0 && tail == 0 {
        return read(offset, buf);
    }

    // Widen to whole sectors: [start, end_aligned).
    let start = offset.checked_sub(head).ok_or_else(too_large)?;
    let end_aligned = if tail == 0 {
        end
    } else {
        sector
            .checked_sub(tail)
            .and_then(|pad| end.checked_add(pad))
            .ok_or_else(too_large)?
    };
    let cover = end_aligned
        .checked_sub(start)
        .and_then(|c| usize::try_from(c).ok())
        .ok_or_else(too_large)?;
    let mut bounce = vec![0u8; cover];
    read(start, &mut bounce)?;

    let from = usize::try_from(head).map_err(|_| too_large())?;
    let src = from
        .checked_add(buf.len())
        .and_then(|to| bounce.get(from..to))
        .ok_or_else(too_large)?;
    buf.copy_from_slice(src);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use std::cell::Cell;

    #[test]
    fn the_deepest_mount_decides_whether_a_path_is_on_a_removable_disk() {
        let mounts = [
            (PathBuf::from("/"), false),
            (PathBuf::from("/media/stick"), true),
        ];
        assert!(removable_at(Path::new("/media/stick/photos"), &mounts));
        assert!(!removable_at(Path::new("/home/a"), &mounts));
        assert!(!removable_at(Path::new("elsewhere"), &mounts));
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    /// Reads `len` bytes at `offset` through `read_aligned` from a Vec-backed
    /// disk whose reader asserts every call is aligned and in range. Returns
    /// the bytes and the calls made, as (offset, length).
    fn read_through(
        disk: &[u8],
        sector: u32,
        offset: u64,
        len: usize,
    ) -> (Vec<u8>, Vec<(u64, usize)>) {
        let calls = Cell::new(Vec::new());
        let mut buf = vec![0xAAu8; len];
        read_aligned(offset, &mut buf, sector, |at, chunk| {
            let s = u64::from(sector);
            assert_eq!(at % s, 0, "unaligned offset {at}");
            assert_eq!(
                chunk.len() as u64 % s,
                0,
                "unaligned length {}",
                chunk.len()
            );
            assert!(!chunk.is_empty());
            let start = usize::try_from(at).unwrap();
            let end = start + chunk.len();
            assert!(
                end <= disk.len(),
                "read past the device end: {start}..{end}"
            );
            chunk.copy_from_slice(&disk[start..end]);
            let mut c = calls.take();
            c.push((at, chunk.len()));
            calls.set(c);
            Ok(())
        })
        .unwrap();
        (buf, calls.take())
    }

    fn check(disk: &[u8], sector: u32, offset: u64, len: usize) -> Vec<(u64, usize)> {
        let (got, calls) = read_through(disk, sector, offset, len);
        let o = usize::try_from(offset).unwrap();
        assert!(got == disk[o..o + len], "{offset} {len}");
        calls
    }

    #[test]
    fn aligned_read_goes_straight_through() {
        let disk = pattern(16 * 512);
        assert_eq!(check(&disk, 512, 1024, 2048), vec![(1024, 2048)]);
        let disk = pattern(8 * 4096);
        assert_eq!(check(&disk, 4096, 0, 8 * 4096), vec![(0, 8 * 4096)]);
    }

    #[test]
    fn unaligned_start() {
        let disk = pattern(16 * 512);
        assert_eq!(check(&disk, 512, 100, 924), vec![(0, 1024)]);
    }

    #[test]
    fn unaligned_end() {
        let disk = pattern(16 * 512);
        assert_eq!(check(&disk, 512, 512, 100), vec![(512, 512)]);
    }

    #[test]
    fn unaligned_both() {
        let disk = pattern(16 * 512);
        assert_eq!(check(&disk, 512, 100, 1000), vec![(0, 1536)]);
        let disk = pattern(4 * 4096);
        assert_eq!(check(&disk, 4096, 4000, 200), vec![(0, 8192)]);
    }

    #[test]
    fn inside_one_sector() {
        let disk = pattern(16 * 512);
        assert_eq!(check(&disk, 512, 600, 10), vec![(512, 512)]);
        assert_eq!(check(&disk, 512, 513, 510), vec![(512, 512)]);
    }

    #[test]
    fn spans_many_sectors() {
        let disk = pattern(64 * 512);
        assert_eq!(check(&disk, 512, 300, 512 * 20), vec![(0, 512 * 21)]);
    }

    #[test]
    fn ends_exactly_at_device_end() {
        let disk = pattern(8 * 512);
        let size = disk.len();
        assert_eq!(check(&disk, 512, size as u64 - 100, 100), vec![(3584, 512)]);
        assert_eq!(check(&disk, 512, 1, size - 1), vec![(0, size)]);
        assert_eq!(check(&disk, 512, 0, size), vec![(0, size)]);
    }

    #[test]
    fn empty_read_makes_no_call() {
        let mut buf = [0u8; 0];
        read_aligned(100, &mut buf, 512, |_, _| panic!("no call expected")).unwrap();
    }

    #[test]
    fn reader_error_passes_through() {
        for (offset, len) in [(0u64, 512usize), (100, 10)] {
            let mut buf = vec![0xAAu8; len];
            let err = read_aligned(offset, &mut buf, 512, |_, _| {
                Err(io::Error::new(io::ErrorKind::TimedOut, "boom"))
            })
            .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::TimedOut);
            assert_eq!(err.to_string(), "boom");
        }
        // A failed bounce read leaves the caller's buffer untouched.
        let mut buf = [0xAAu8; 10];
        let _ = read_aligned(100, &mut buf, 512, |_, chunk| {
            chunk.fill(1);
            Err(io::Error::other("boom"))
        });
        assert_eq!(buf, [0xAA; 10]);
    }

    #[test]
    fn overflowing_range_fails() {
        let mut buf = [0u8; 10];
        let err = read_aligned(u64::MAX - 5, &mut buf, 512, |_, _| Ok(())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let err = read_aligned(0, &mut buf, 0, |_, _| Ok(())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn legal_sector_sizes() {
        for s in [512u32, 1024, 2048, 4096, 8192, 65536] {
            assert!(is_legal_sector_size(s), "{s}");
        }
        for s in [0u32, 1, 256, 511, 513, 520, 3000, 131_072, u32::MAX] {
            assert!(!is_legal_sector_size(s), "{s}");
        }
    }

    #[test]
    fn device_source_is_send_sync() {
        fn assert_bounds<T: Send + Sync + 'static>() {}
        assert_bounds::<DeviceSource>();
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn nothing_listed_and_missing_devices_fail() {
        assert!(list().unwrap().is_empty());
        assert!(host_volumes().unwrap().is_empty());
        let err = open(Path::new("/dev/definitely-not-a-disk")).unwrap_err();
        assert!(!matches!(err, Error::AccessDenied { .. }), "{err:?}");
    }

    /// Maps this machine's drive letters to disks. Run with `--nocapture` to
    /// see the map. Each disk is either one `list` reports or one it leaves
    /// out (no media, unusable sector size); the test prints which, and
    /// asserts nothing about this machine beyond the shape of the answer.
    #[cfg(target_os = "windows")]
    #[test]
    #[allow(clippy::print_stderr)]
    fn maps_real_drive_letters_to_disks() {
        let volumes = host_volumes().unwrap();
        let disks = list().unwrap();
        for v in &volumes {
            let listed = disks.iter().find(|d| d.path == v.disk);
            match listed {
                Some(d) => eprintln!(
                    "{} -> {} (listed: {})",
                    v.root.display(),
                    v.disk.display(),
                    d.model.as_deref().unwrap_or("no model")
                ),
                None => eprintln!(
                    "{} -> {} (not in list())",
                    v.root.display(),
                    v.disk.display()
                ),
            }
            let root = v.root.to_str().unwrap();
            assert!(
                root.len() == 3 && root.ends_with(":\\") && root.as_bytes()[0].is_ascii_uppercase(),
                "{v:?}"
            );
            let number = v
                .disk
                .to_str()
                .and_then(|p| p.strip_prefix(r"\\.\PhysicalDrive"))
                .unwrap_or_else(|| panic!("{v:?}"));
            assert!(number.parse::<u32>().is_ok(), "{v:?}");
        }
        assert!(
            volumes.windows(2).all(|w| w[0].root < w[1].root),
            "letter order, no repeats"
        );
    }

    /// Lists this machine's disks and opens the first. Run with
    /// `--nocapture` to see the list.
    #[cfg(target_os = "windows")]
    #[test]
    #[allow(clippy::print_stderr)]
    fn lists_and_opens_real_disks() {
        let disks = list().unwrap();
        for d in &disks {
            eprintln!("{d:?}");
        }
        assert!(!disks.is_empty(), "no physical disks listed");
        for d in disks.iter().filter(|d| d.optical && !d.media_present) {
            assert_eq!((d.size, d.sector_size), (0, 2048), "{d:?}");
        }
        for d in disks.iter().filter(|d| d.media_present) {
            assert!(d.size > 0, "{d:?}");
            assert!(is_legal_sector_size(d.sector_size), "{d:?}");
            assert_eq!(d.size % u64::from(d.sector_size), 0, "{d:?}");
        }
        let first = disks.iter().find(|d| !d.optical).expect("a physical disk");
        match open(&first.path) {
            Err(Error::AccessDenied { .. }) => {
                eprintln!(
                    "open {}: access denied (not elevated)",
                    first.path.display()
                );
            }
            Err(other) => panic!("open {}: {other:?}", first.path.display()),
            Ok(src) => {
                eprintln!("open {}: ok (elevated)", first.path.display());
                assert_eq!(src.len(), first.size);
                assert_eq!(src.sector_size(), first.sector_size);
                let sector = first.sector_size as usize;
                let mut s0 = vec![0u8; sector];
                src.read_at(0, &mut s0).unwrap();
                let mut whole = vec![0u8; 3 * 4096];
                src.read_at(0, &mut whole).unwrap();
                assert_eq!(s0[..], whole[..sector]);
                let mut part = vec![0u8; 4096];
                src.read_at(1000, &mut part).unwrap();
                assert_eq!(part[..], whole[1000..5096]);
                let mut tail = vec![0u8; 100];
                src.read_at(src.len() - 100, &mut tail).unwrap();
                assert!(src.read_at(src.len() - 99, &mut tail).is_err());
            }
        }
    }
}
