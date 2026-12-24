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

//! Windows: `\\.\PhysicalDriveN`.
//!
//! Listing opens each drive with access 0 (query only, no administrator
//! rights needed) and asks for its geometry and its storage descriptor.
//! Reading opens the drive with read access only and uses positional reads.
//! The only FFI is `DeviceIoControl`, in [`ioctl`]. Its output lands in a
//! byte buffer and is parsed field by field at offsets taken from the
//! `windows-sys` structs, so no driver output is ever reinterpreted as a
//! Rust value (the descriptor holds a `bool`, which a byte copy could make
//! invalid).

use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::time::Duration;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_PropertyW, CM_Get_Parent,
    CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CM_Request_Device_EjectW, CR_REMOVE_VETOED,
    CR_SUCCESS,
};
use windows_sys::Win32::Devices::Properties::DEVPKEY_Device_InstanceId;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BUSY, ERROR_LOCK_VIOLATION, ERROR_MORE_DATA, ERROR_SHARING_VIOLATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    BusTypeAta, BusTypeAtapi, BusTypeFileBackedVirtual, BusTypeMmc, BusTypeNvme, BusTypeSas,
    BusTypeSata, BusTypeScsi, BusTypeSd, BusTypeUsb, FILE_DEVICE_CD_ROM, FILE_DEVICE_DISK,
    FILE_DEVICE_DVD, FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ, FILE_SHARE_WRITE, STORAGE_BUS_TYPE,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    DISK_GEOMETRY, DISK_GEOMETRY_EX, FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME,
    GUID_DEVINTERFACE_DISK, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_CHECK_VERIFY2,
    IOCTL_STORAGE_EJECT_MEDIA, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_GET_HOTPLUG_INFO,
    IOCTL_STORAGE_LOAD_MEDIA, IOCTL_STORAGE_MEDIA_REMOVAL, IOCTL_STORAGE_QUERY_PROPERTY,
    PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};

use super::{Bus, DeviceInfo, HostVolume, is_legal_sector_size, read_aligned};
use crate::error::{Error, IoContext, Result};
use crate::io::block::check_range;

/// `\\.\PhysicalDrive0` to `\\.\PhysicalDrive63`.
const MAX_DRIVES: u32 = 64;

/// `\\.\CdRom0` to `\\.\CdRom31`.
const MAX_OPTICAL: u32 = 32;

/// `STORAGE_DEVICE_DESCRIPTOR.DeviceType` of a CD or DVD drive
/// (`READ_ONLY_DIRECT_ACCESS`).
const SCSI_TYPE_CDROM: u8 = 0x05;

/// Sector size of an optical drive with no disc.
const OPTICAL_SECTOR: u32 = 2048;

/// Most process names `Error::InUse` carries, and the longest one, in chars.
const MAX_HOLDERS: usize = 8;
const MAX_HOLDER_CHARS: usize = 64;

/// Output buffer for the geometry query. The full answer (geometry, size,
/// partition and detection information) is about 100 bytes.
const GEOMETRY_BUF: usize = 256;

/// Output buffer for the storage descriptor: the fixed header plus the
/// vendor, product, revision and serial strings it points at.
const DESCRIPTOR_BUF: usize = 1024;

/// Largest single `seek_read`: a multiple of every legal sector size, so a
/// long read stays aligned when split.
const MAX_READ: usize = 16 << 20;

/// Every physical disk, in device-number order.
pub(super) fn list() -> Result<Vec<DeviceInfo>> {
    let mut disks = Vec::new();
    for n in 0..MAX_DRIVES {
        let path = PathBuf::from(format!(r"\\.\PhysicalDrive{n}"));
        // "Not found" means there is no such drive; any other failure means
        // this drive cannot be described. Either way it is left out.
        if let Ok(Some(info)) = query(path, false) {
            disks.push(info);
        }
    }
    // Optical drives sort after the physical disks and are listed even
    // when empty.
    for n in 0..MAX_OPTICAL {
        let path = PathBuf::from(format!(r"\\.\CdRom{n}"));
        if let Ok(Some(info)) = query(path, true) {
            disks.push(info);
        }
    }
    Ok(disks)
}

/// Every drive letter whose volume sits on one physical disk, in letter
/// order.
///
/// Each letter's volume is opened with access 0 (query only, no data
/// access, no administrator rights) and asked for its device number. A
/// letter is left out when the volume cannot be opened (no such letter),
/// the query fails (a network drive, a volume spanning several disks), the
/// answer is not a disk (a CD or DVD drive), or its root cannot be read (an
/// empty card reader).
pub(super) fn host_volumes() -> Result<Vec<HostVolume>> {
    let mut volumes = Vec::new();
    for letter in 'A'..='Z' {
        let Ok(Some(number)) = volume_disk_number(letter) else {
            continue;
        };
        let root = PathBuf::from(format!("{letter}:\\"));
        if std::fs::metadata(&root).is_err() {
            continue;
        }
        volumes.push(HostVolume {
            root,
            disk: physical_drive_path(number),
        });
    }
    Ok(volumes)
}

/// See [`super::on_removable_disk`].
pub(super) fn on_removable_disk(root: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = root.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let Ok(Some(number)) = volume_disk_number(char::from(letter)) else {
        return false;
    };
    query(physical_drive_path(number), false)
        .ok()
        .flatten()
        .is_some_and(|disk| disk.removable)
}

/// See [`super::on_detachable_disk`].
pub(super) fn on_detachable_disk(root: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = root.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let Ok(Some(number)) = volume_disk_number(char::from(letter)) else {
        return false;
    };
    let Ok(disk) = OpenOptions::new()
        .access_mode(0)
        .open(physical_drive_path(number))
    else {
        return false;
    };
    if let Ok(d) = descriptor(&disk)
        && (d.virtual_disk || super::is_ejectable(d.removable, d.optical, d.bus))
    {
        return true;
    }
    // STORAGE_HOTPLUG_INFO: a 4-byte size, then MediaRemovable, MediaHotplug,
    // DeviceHotplug and a cache flag, one byte each.
    let mut info = [0u8; 8];
    ioctl(&disk, IOCTL_STORAGE_GET_HOTPLUG_INFO, &[], &mut info)
        .is_ok_and(|n| n >= 7 && info.get(4..7).is_some_and(|flags| flags != [0, 0, 0]))
}

/// The number of the physical disk under drive `letter`, or `None` when the
/// volume is not on a disk.
fn volume_disk_number(letter: char) -> io::Result<Option<u32>> {
    volume_device_number(letter, &[FILE_DEVICE_DISK])
}

/// The device number under drive `letter` when its device type is one of
/// `wanted`, else `None`.
fn volume_device_number(letter: char, wanted: &[u32]) -> io::Result<Option<u32>> {
    let file = OpenOptions::new()
        .access_mode(0)
        .open(format!(r"\\.\{letter}:"))?;
    let mut out = [0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
    let n = ioctl(&file, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut out)?;
    parse_device_number_of(out.get(..n).unwrap_or(&[]), wanted)
}

/// Parses the bytes of a `STORAGE_DEVICE_NUMBER` the driver returned.
///
/// Fails when the answer is too short to hold the type and number; returns
/// `None` when the device is not a disk. The partition number is not read.
fn parse_device_number(bytes: &[u8]) -> io::Result<Option<u32>> {
    parse_device_number_of(bytes, &[FILE_DEVICE_DISK])
}

/// Like [`parse_device_number`], for any device type in `wanted`.
fn parse_device_number_of(bytes: &[u8], wanted: &[u32]) -> io::Result<Option<u32>> {
    const TYPE: usize = offset_of!(STORAGE_DEVICE_NUMBER, DeviceType);
    const NUMBER: usize = offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber);
    let short = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "storage device number: answer too short",
        )
    };
    let device_type = u32_at(bytes, TYPE).ok_or_else(short)?;
    let number = u32_at(bytes, NUMBER).ok_or_else(short)?;
    Ok(wanted.contains(&device_type).then_some(number))
}

/// The path [`list`] gives disk `number`, such as `\\.\PhysicalDrive0`.
pub(super) fn physical_drive_path(number: u32) -> PathBuf {
    PathBuf::from(format!(r"\\.\PhysicalDrive{number}"))
}

/// Describes one drive, or `None` when it has no media or an unusable
/// sector size.
fn query(path: PathBuf, optical_slot: bool) -> io::Result<Option<DeviceInfo>> {
    let file = OpenOptions::new().access_mode(0).open(&path)?;
    if optical_slot {
        return Ok(Some(query_optical(path, &file)));
    }
    let Some(geometry) = geometry(&file)? else {
        return Ok(None);
    };
    if geometry.size == 0 {
        return Ok(None);
    }
    // A drive that cannot name itself is still a readable disk: list it
    // without a model rather than hide it.
    let descriptor = descriptor(&file).unwrap_or(Descriptor::UNKNOWN);
    let burner = descriptor.optical && is_burner(&path, descriptor.model.as_deref());
    Ok(Some(DeviceInfo {
        path,
        model: descriptor.model,
        size: geometry.size,
        sector_size: geometry.sector_size,
        removable: descriptor.removable,
        bus: descriptor.bus,
        optical: descriptor.optical,
        burner,
        media_present: true,
        stable_path: None,
    }))
}

/// Describes an optical drive, with or without a disc. An empty drive has
/// size 0 and a 2048-byte sector.
fn query_optical(path: PathBuf, file: &File) -> DeviceInfo {
    let descriptor = descriptor(file).unwrap_or(Descriptor::UNKNOWN);
    // CHECK_VERIFY2 fails (ERROR_NOT_READY, ERROR_NO_MEDIA_IN_DRIVE) with no disc.
    let media_present = ioctl(file, IOCTL_STORAGE_CHECK_VERIFY2, &[], &mut []).is_ok();
    let (size, sector_size) = match media_present.then(|| geometry(file)) {
        Some(Ok(Some(g))) => (g.size, g.sector_size),
        _ => (0, OPTICAL_SECTOR),
    };
    let burner = is_burner(&path, descriptor.model.as_deref());
    DeviceInfo {
        path,
        model: descriptor.model,
        size,
        sector_size,
        removable: true,
        bus: descriptor.bus,
        optical: true,
        burner,
        media_present,
        stable_path: None,
    }
}

/// `IOCTL_CDROM_GET_CONFIGURATION` (`CTL_CODE(IOCTL_CDROM_BASE, 0x16, METHOD_BUFFERED,
/// FILE_READ_ACCESS)`): the drive's MMC GET CONFIGURATION answer, on a **read-only** handle.
const IOCTL_CDROM_GET_CONFIGURATION: u32 = 0x0002_4058;

/// Whether the optical drive at `path` writes discs (Y4 F7), from its write features through
/// GET CONFIGURATION on a read-only handle: nothing is opened for writing to list a drive. The
/// answer belongs to the drive, not to the disc in it, so it is kept per path and model; a failed
/// query (a drive that is busy) is not kept and counts as no burner this time.
fn is_burner(path: &Path, model: Option<&str>) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    type Known = Mutex<HashMap<(PathBuf, Option<String>), bool>>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    let key = (path.to_path_buf(), model.map(str::to_owned));
    let known = KNOWN.get_or_init(Mutex::default);
    if let Some(&answer) = known
        .lock()
        .ok()
        .and_then(|k| k.get(&key).copied())
        .as_ref()
    {
        return answer;
    }
    let Some(answer) = query_burner(path) else {
        return false;
    };
    if let Ok(mut k) = known.lock()
        && k.len() < 64
    {
        k.insert(key, answer);
    }
    answer
}

/// The read-only GET CONFIGURATION query, `None` when the drive does not answer.
fn query_burner(path: &Path) -> Option<bool> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)
        .ok()?;
    // GET_CONFIGURATION_IOCTL_INPUT: feature 0 (the profile list), request type 0 (all features),
    // then two reserved pointers.
    let input = [0u8; 8 + 2 * size_of::<usize>()];
    let mut out = vec![0u8; 16 * 1024];
    let n = ioctl(&file, IOCTL_CDROM_GET_CONFIGURATION, &input, &mut out).ok()?;
    let config = atlas_optical::mmc::Configuration::parse(out.get(..n)?).ok()?;
    Some(config.is_writer())
}

/// Opens a drive with read access only.
pub(super) fn open(path: &Path) -> Result<Device> {
    let context = || IoContext::Path {
        op: "opening",
        path: path.to_path_buf(),
    };
    let file = File::open(path).map_err(|e| Error::io(context(), e))?;
    let geometry = geometry(&file)
        .map_err(|e| Error::io(context(), e))?
        .ok_or_else(|| {
            Error::io(
                context(),
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the drive reports a sector size that is not a power of two from 512 to 65536",
                ),
            )
        })?;
    Ok(Device {
        file,
        len: geometry.size,
        sector_size: geometry.sector_size,
    })
}

/// An open physical drive. The handle has read access only.
#[derive(Debug)]
pub(super) struct Device {
    file: File,
    len: u64,
    sector_size: u32,
}

impl Device {
    pub(super) fn len(&self) -> u64 {
        self.len
    }

    pub(super) fn sector_size(&self) -> u32 {
        self.sector_size
    }

    pub(super) fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        check_range(offset, buf.len(), self.len)?;
        if buf.is_empty() {
            return Ok(());
        }
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        read_aligned(offset, buf, self.sector_size, |at, chunk| {
            read_exact_at(&self.file, chunk, at)
        })
        .map_err(|e| Error::io(IoContext::Read { offset, len }, e))
    }
}

/// Opens `len` bytes at `start` of a drive for reading and writing. The caller
/// has already passed the range through the write guard; this only checks
/// that it is sector-aligned and inside the drive. Write-through, so a write
/// that returns is on the medium (or in the drive cache).
pub(super) fn open_writable(
    path: &Path,
    start: u64,
    len: u64,
    sector_size: u32,
) -> Result<WritableDevice> {
    let context = || IoContext::Path {
        op: "opening for writing",
        path: path.to_path_buf(),
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_WRITE_THROUGH)
        .open(path)
        .map_err(|e| Error::io(context(), e))?;
    let geometry = geometry(&file)
        .map_err(|e| Error::io(context(), e))?
        .ok_or_else(|| {
            Error::io(
                context(),
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the sector size of the drive is unusable",
                ),
            )
        })?;
    let sector = u64::from(geometry.sector_size);
    let inside = start
        .checked_add(len)
        .is_some_and(|end| end <= geometry.size);
    if geometry.sector_size != sector_size
        || !start.is_multiple_of(sector)
        || !len.is_multiple_of(sector)
        || !inside
    {
        return Err(Error::io(
            context(),
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the range does not fit the drive",
            ),
        ));
    }
    Ok(WritableDevice {
        file,
        start,
        len,
        sector_size: geometry.sector_size,
    })
}

/// A range of a physical drive opened for reading and writing.
#[derive(Debug)]
pub(super) struct WritableDevice {
    file: File,
    start: u64,
    len: u64,
    sector_size: u32,
}

impl WritableDevice {
    pub(super) fn len(&self) -> u64 {
        self.len
    }

    pub(super) fn sector_size(&self) -> u32 {
        self.sector_size
    }

    /// `offset` relative to the range, as an offset on the drive.
    fn absolute(&self, offset: u64) -> Result<u64> {
        self.start.checked_add(offset).ok_or(Error::OutOfBounds {
            offset,
            len: 0,
            size: self.len,
        })
    }

    pub(super) fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        check_range(offset, buf.len(), self.len)?;
        if buf.is_empty() {
            return Ok(());
        }
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        let base = self.absolute(offset)?;
        read_aligned(base, buf, self.sector_size, |at, chunk| {
            read_exact_at(&self.file, chunk, at)
        })
        .map_err(|e| Error::io(IoContext::Read { offset, len }, e))
    }

    /// Writes `buf` at `offset` (relative to the range). Both the offset and
    /// the length must be multiples of the sector size.
    pub(super) fn write_at(&self, offset: u64, buf: &[u8]) -> Result<()> {
        check_range(offset, buf.len(), self.len)?;
        if buf.is_empty() {
            return Ok(());
        }
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        let sector = u64::from(self.sector_size);
        let write_error = |e| Error::io(IoContext::Write { offset, len }, e);
        if !offset.is_multiple_of(sector) || !len.is_multiple_of(sector) {
            return Err(write_error(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a write to a drive must be sector-aligned",
            )));
        }
        let base = self.absolute(offset)?;
        write_exact_at(&self.file, buf, base).map_err(write_error)
    }

    /// `FlushFileBuffers` on the handle.
    pub(super) fn flush(&self) -> Result<()> {
        self.file.sync_all().map_err(|e| {
            Error::io(
                IoContext::Path {
                    op: "flushing",
                    path: PathBuf::from("the drive"),
                },
                e,
            )
        })
    }
}

/// Writes all of `buf` at `offset`. Each pass writes at most [`MAX_READ`]
/// bytes (a multiple of every sector size, so each stays aligned); a pass that
/// writes nothing is an error, so the loop ends.
fn write_exact_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        let want = buf.len().min(MAX_READ);
        let attempt = match buf.get(..want) {
            Some(part) => file.seek_write(part, offset),
            None => return Err(io::Error::other("write length out of range")),
        };
        match attempt {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "the drive accepted no bytes",
                ));
            }
            Ok(n) => {
                let advanced = u64::try_from(n).ok();
                match (buf.get(n..), advanced.and_then(|a| offset.checked_add(a))) {
                    (Some(rest), Some(next)) => {
                        buf = rest;
                        offset = next;
                    }
                    _ => return Err(io::Error::other("write accepted more bytes than given")),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Fills `buf` from `offset`, or fails. A device that ends early fails with
/// `UnexpectedEof`. `offset` and `buf.len()` are sector-aligned; each pass
/// asks for at most [`MAX_READ`] bytes so the request stays aligned.
///
/// `seek_read` also moves the handle's cursor; nothing here uses the cursor.
fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    // Every successful pass shortens `buf` by at least one byte; a 0-byte
    // read ends the loop with an error.
    while !buf.is_empty() {
        let want = buf.len().min(MAX_READ);
        let attempt = match buf.get_mut(..want) {
            Some(part) => file.seek_read(part, offset),
            None => return Err(io::Error::other("read length out of range")),
        };
        match attempt {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "device ended before the read was filled",
                ));
            }
            Ok(n) => {
                let advanced = u64::try_from(n).ok();
                let rest = std::mem::take(&mut buf).get_mut(n..);
                match (rest, advanced.and_then(|a| offset.checked_add(a))) {
                    (Some(rest), Some(next)) => {
                        buf = rest;
                        offset = next;
                    }
                    _ => return Err(io::Error::other("read returned more bytes than asked")),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Size and logical sector size of a drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Geometry {
    /// Bytes, rounded down to a whole number of sectors.
    size: u64,
    sector_size: u32,
}

/// The drive's geometry, or `None` when its sector size is unusable.
fn geometry(file: &File) -> io::Result<Option<Geometry>> {
    let mut out = [0u8; GEOMETRY_BUF];
    let n = ioctl(file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut out)?;
    parse_geometry(out.get(..n).unwrap_or(&[]))
}

/// Parses the start of a `DISK_GEOMETRY_EX` the driver returned.
///
/// Fails when the answer is too short to hold the size or the size is
/// negative; returns `None` for a sector size the block layer cannot use.
/// The size is rounded down to whole sectors: a partial last sector cannot
/// be read from a raw device, and a sector-multiple size keeps every
/// widened read inside the device.
fn parse_geometry(bytes: &[u8]) -> io::Result<Option<Geometry>> {
    const SECTOR: usize =
        offset_of!(DISK_GEOMETRY_EX, Geometry) + offset_of!(DISK_GEOMETRY, BytesPerSector);
    const SIZE: usize = offset_of!(DISK_GEOMETRY_EX, DiskSize);
    let bad = |what: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("drive geometry: {what}"),
        )
    };
    let sector_size = u32_at(bytes, SECTOR).ok_or_else(|| bad("answer too short"))?;
    let size = i64_at(bytes, SIZE).ok_or_else(|| bad("answer too short"))?;
    let size = u64::try_from(size).map_err(|_| bad("negative disk size"))?;
    if !is_legal_sector_size(sector_size) {
        return Ok(None);
    }
    let size = size
        .checked_rem(u64::from(sector_size))
        .and_then(|partial| size.checked_sub(partial))
        .ok_or_else(|| bad("sector size is zero"))?;
    Ok(Some(Geometry { size, sector_size }))
}

/// What the storage descriptor says about a drive.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Descriptor {
    model: Option<String>,
    /// Removable media flag or USB bus.
    removable: bool,
    /// The `RemovableMedia` byte alone: the media can be ejected.
    removable_media: bool,
    bus: Bus,
    optical: bool,
    /// A virtual disk backed by a file (an attached VHD or VHDX).
    virtual_disk: bool,
}

impl Descriptor {
    /// A drive that could not name itself.
    const UNKNOWN: Self = Self {
        model: None,
        removable: false,
        removable_media: false,
        bus: Bus::Other,
        optical: false,
        virtual_disk: false,
    };
}

/// Maps a `STORAGE_BUS_TYPE` value; anything unknown is [`Bus::Other`].
fn bus_from_raw(raw: i32) -> Bus {
    const TABLE: [(STORAGE_BUS_TYPE, Bus); 8] = [
        (BusTypeUsb, Bus::Usb),
        (BusTypeSd, Bus::Sd),
        (BusTypeMmc, Bus::Mmc),
        (BusTypeSata, Bus::Sata),
        (BusTypeAta, Bus::Sata),
        (BusTypeAtapi, Bus::Sata),
        (BusTypeNvme, Bus::Nvme),
        (BusTypeScsi, Bus::Scsi),
    ];
    if raw == BusTypeSas {
        return Bus::Scsi;
    }
    TABLE
        .iter()
        .find(|(value, _)| *value == raw)
        .map_or(Bus::Other, |(_, bus)| *bus)
}

/// The drive's `STORAGE_DEVICE_DESCRIPTOR`, parsed.
fn descriptor(file: &File) -> io::Result<Descriptor> {
    let mut query = [0u8; size_of::<STORAGE_PROPERTY_QUERY>()];
    put_i32(
        &mut query,
        offset_of!(STORAGE_PROPERTY_QUERY, PropertyId),
        StorageDeviceProperty,
    )?;
    put_i32(
        &mut query,
        offset_of!(STORAGE_PROPERTY_QUERY, QueryType),
        PropertyStandardQuery,
    )?;
    let mut out = [0u8; DESCRIPTOR_BUF];
    let n = ioctl(file, IOCTL_STORAGE_QUERY_PROPERTY, &query, &mut out)?;
    parse_descriptor(out.get(..n).unwrap_or(&[]))
}

/// Parses the bytes of a `STORAGE_DEVICE_DESCRIPTOR` the driver returned.
///
/// Every string offset is untrusted: 0 means absent, and any other value
/// must point past the fixed header and inside `bytes`. A string ends at its
/// first NUL or at the end of `bytes`. Fails when `bytes` is too short to
/// hold the fields read here.
fn parse_descriptor(bytes: &[u8]) -> io::Result<Descriptor> {
    const REMOVABLE: usize = offset_of!(STORAGE_DEVICE_DESCRIPTOR, RemovableMedia);
    const VENDOR: usize = offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset);
    const PRODUCT: usize = offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset);
    const BUS: usize = offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType);
    const KIND: usize = offset_of!(STORAGE_DEVICE_DESCRIPTOR, DeviceType);
    const _: () = assert!(size_of::<STORAGE_BUS_TYPE>() == 4);
    let short = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "storage descriptor: answer too short",
        )
    };
    let removable_media = bytes.get(REMOVABLE).ok_or_else(short)? != &0;
    let vendor = u32_at(bytes, VENDOR).ok_or_else(short)?;
    let product = u32_at(bytes, PRODUCT).ok_or_else(short)?;
    let bus = i32_at(bytes, BUS).ok_or_else(short)?;
    let device_type = *bytes.get(KIND).ok_or_else(short)?;

    let parts: Vec<String> = [vendor, product]
        .into_iter()
        .filter_map(|offset| string_at(bytes, offset))
        .collect();
    let model = (!parts.is_empty()).then(|| parts.join(" "));
    Ok(Descriptor {
        model,
        removable: removable_media || bus == BusTypeUsb,
        removable_media,
        bus: bus_from_raw(bus),
        optical: device_type == SCSI_TYPE_CDROM,
        virtual_disk: bus == BusTypeFileBackedVirtual,
    })
}

/// The trimmed, non-empty string at `offset` in a storage descriptor.
fn string_at(bytes: &[u8], offset: u32) -> Option<String> {
    // Strings follow the fixed fields; an offset into them is garbage.
    const FIRST: usize = offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties);
    let offset = usize::try_from(offset).ok()?;
    if offset < FIRST {
        return None;
    }
    let rest = bytes.get(offset..)?;
    let text = rest.split(|&b| b == 0).next().unwrap_or(&[]);
    let text = String::from_utf8_lossy(text);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_ne_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    let end = at.checked_add(4)?;
    Some(i32::from_ne_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn i64_at(bytes: &[u8], at: usize) -> Option<i64> {
    let end = at.checked_add(8)?;
    Some(i64::from_ne_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn put_i32(buf: &mut [u8], at: usize, value: i32) -> io::Result<()> {
    at.checked_add(4)
        .and_then(|end| buf.get_mut(at..end))
        .ok_or_else(|| io::Error::other("query field out of range"))?
        .copy_from_slice(&value.to_ne_bytes());
    Ok(())
}

/// Sends `code` to the device behind `file` with `input`, collecting the
/// answer in `output`. Returns how many bytes of `output` the driver filled.
#[allow(unsafe_code)]
pub(super) fn ioctl(file: &File, code: u32, input: &[u8], output: &mut [u8]) -> io::Result<usize> {
    let too_long = || io::Error::new(io::ErrorKind::InvalidInput, "ioctl buffer too long");
    let in_len = u32::try_from(input.len()).map_err(|_| too_long())?;
    let out_len = u32::try_from(output.len()).map_err(|_| too_long())?;
    let in_ptr = if input.is_empty() {
        std::ptr::null()
    } else {
        input.as_ptr().cast()
    };
    let mut returned: u32 = 0;
    // SAFETY: `file` is an open handle and is borrowed for the whole call, so
    // the handle stays valid. `in_ptr`/`in_len` describe the live, readable
    // `input` slice (or null with length 0), and `output.as_mut_ptr()`/
    // `out_len` describe the live, writable `output` slice, exclusively
    // borrowed for the call; the driver writes at most `out_len` bytes. The
    // output is a byte buffer, so any bytes written are valid `u8`s.
    // `returned` is a live, writable `u32`. The handle was opened without
    // FILE_FLAG_OVERLAPPED, so a null OVERLAPPED makes the call synchronous
    // and nothing is written after it returns.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            in_ptr,
            in_len,
            output.as_mut_ptr().cast(),
            out_len,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // Never trust the count beyond the buffer actually supplied.
    Ok(usize::try_from(returned)
        .unwrap_or(usize::MAX)
        .min(output.len()))
}

// ---------------------------------------------------------------------------
// Eject and load
// ---------------------------------------------------------------------------

/// What a device path names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// `\\.\PhysicalDriveN`.
    Disk(u32),
    /// `\\.\CdRomN`.
    Optical(u32),
}

/// Parses a [`DeviceInfo::path`], case-insensitively. Anything else, or a
/// number that is not plain decimal digits, is `None`.
fn parse_target(path: &Path) -> Option<Target> {
    const DISK: &str = r"\\.\PhysicalDrive";
    const CD: &str = r"\\.\CdRom";
    let text = path.to_str()?;
    let number = |prefix: &str| -> Option<u32> {
        let head = text.get(..prefix.len())?;
        if !head.eq_ignore_ascii_case(prefix) {
            return None;
        }
        let digits = text.get(prefix.len()..)?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok()
    };
    number(DISK)
        .map(Target::Disk)
        .or_else(|| number(CD).map(Target::Optical))
}

/// The drive letters whose volume is on `target`, in letter order.
fn letters_on(target: Target) -> Vec<char> {
    let (wanted, number): (&[u32], u32) = match target {
        Target::Disk(n) => (&[FILE_DEVICE_DISK], n),
        Target::Optical(n) => (&[FILE_DEVICE_CD_ROM, FILE_DEVICE_DVD], n),
    };
    ('A'..='Z')
        .filter(|&l| matches!(volume_device_number(l, wanted), Ok(Some(n)) if n == number))
        .collect()
}

/// `X:\` for each drive letter whose volume is on the drive at `path`.
pub(super) fn letter_roots_on(path: &Path) -> Vec<PathBuf> {
    parse_target(path)
        .map(letters_on)
        .unwrap_or_default()
        .into_iter()
        .map(|letter| PathBuf::from(format!("{letter}:\\")))
        .collect()
}

/// The Win32 error code of `e`, if it has one.
fn os_code(e: &io::Error) -> Option<u32> {
    e.raw_os_error().and_then(|c| u32::try_from(c).ok())
}

/// True for the errors a lock or an open returns when another program holds
/// the volume (or, for access denied, when a privilege is missing).
fn is_refusal(e: &io::Error) -> bool {
    matches!(
        os_code(e),
        Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED | ERROR_LOCK_VIOLATION | ERROR_BUSY)
    )
}

fn eject_context(path: &Path) -> IoContext {
    IoContext::Path {
        op: "ejecting",
        path: path.to_path_buf(),
    }
}

/// Turns the failure of a step on a volume into `InUse` (with Restart
/// Manager's holders) when it looks like a refusal, else an I/O error.
fn eject_failure(e: io::Error, roots: &[String], path: &Path) -> Error {
    if is_refusal(&e) {
        Error::InUse {
            holders: rm_holders(roots),
        }
    } else {
        Error::io(eject_context(path), e)
    }
}

/// The volumes of a drive, locked and dismounted. Dropping it closes the
/// handles, and Windows mounts the volumes again when they are next used.
#[derive(Debug)]
pub(super) struct EjectLock {
    path: PathBuf,
    target: Target,
    roots: Vec<String>,
    volumes: Vec<File>,
}

/// The first half of an eject: every host volume on the drive at `path` is
/// opened read/write (shared), locked (up to 5 tries, 200 ms apart) and
/// dismounted. A volume another program holds fails with `InUse` and nothing
/// stays locked.
pub(super) fn lock_for_eject(path: &Path) -> Result<EjectLock> {
    let target = parse_target(path)
        .ok_or_else(|| Error::unsupported("eject: not a physical drive or optical drive path"))?;
    let letters = letters_on(target);
    let roots: Vec<String> = letters.iter().map(|l| format!("{l}:\\")).collect();
    // A fixed disk goes through Plug and Play, which refuses while a file on it
    // is open. Removable and optical media rely on the lock taken here, and the
    // disk Windows runs from is never asked about without it.
    let pnp = matches!(target, Target::Disk(_))
        && !removable_media(path)
        && !system_letter().is_some_and(|system| letters.contains(&system));

    let mut volumes: Vec<File> = Vec::new();
    for &letter in &letters {
        let file = match open_volume(letter) {
            Ok(file) => file,
            // Access denied at open is also what a missing privilege looks
            // like: it counts as a refusal only when someone is named.
            Err(e) if os_code(&e) == Some(ERROR_ACCESS_DENIED) => {
                let holders = rm_holders(&roots);
                if !holders.is_empty() {
                    return Err(Error::InUse { holders });
                }
                if !pnp {
                    return Err(Error::io(eject_context(path), e));
                }
                // Without administrator rights a fixed disk's volume cannot be
                // locked; Windows' own "Eject" does not lock it either.
                volumes.clear();
                break;
            }
            Err(e) => return Err(eject_failure(e, &roots, path)),
        };
        lock_volume(&file).map_err(|e| eject_failure(e, &roots, path))?;
        volumes.push(file);
    }
    for file in &volumes {
        ioctl(file, FSCTL_DISMOUNT_VOLUME, &[], &mut [])
            .map_err(|e| eject_failure(e, &roots, path))?;
    }
    Ok(EjectLock {
        path: path.to_path_buf(),
        target,
        roots,
        volumes,
    })
}

impl EjectLock {
    /// The second half of an eject. Optical drives and removable media get
    /// `IOCTL_STORAGE_EJECT_MEDIA` with the volume handles still open; a fixed
    /// USB disk gets `CM_Request_Device_Eject` on its device node's parent (the
    /// USB storage device), then on the disk node itself. Again on the same
    /// lock after `InUse` tries the same step.
    pub(super) fn eject(&mut self) -> Result<()> {
        let path = self.path.as_path();
        let roots = &self.roots;
        let optical = matches!(self.target, Target::Optical(_));
        if optical || removable_media(path) {
            let device;
            let handle = match self.volumes.first() {
                Some(f) => f,
                None => {
                    device = open_device(path).map_err(|e| eject_failure(e, roots, path))?;
                    &device
                }
            };
            // Allow removal first; a drive that does not support it still ejects.
            let _ = ioctl(handle, IOCTL_STORAGE_MEDIA_REMOVAL, &[0u8], &mut []);
            ioctl(handle, IOCTL_STORAGE_EJECT_MEDIA, &[], &mut [])
                .map_err(|e| eject_failure(e, roots, path))?;
        } else if let Target::Disk(number) = self.target {
            // PnP removal is vetoed by any open handle, ours included: the
            // volumes are dismounted, so close them before asking.
            self.volumes.clear();
            cm_eject(number, roots, path)?;
        }
        Ok(())
    }
}

/// Locks and dismounts every host volume on the optical drive at `path` (a burn's exclusive
/// access, `y4-writers.md` section 10). The returned handles keep the locks: closing them gives
/// the disc back to Windows. A disc with no volume (a blank one) holds nothing; another program
/// holding the volume is [`Error::InUse`]. Nothing is written through these handles.
pub(super) fn hold_optical(path: &Path) -> Result<Vec<File>> {
    let Some(target @ Target::Optical(_)) = parse_target(path) else {
        return Ok(Vec::new());
    };
    let letters = letters_on(target);
    let roots: Vec<String> = letters.iter().map(|l| format!("{l}:\\")).collect();
    let ctx = || IoContext::Path {
        op: "locking the disc in",
        path: path.to_path_buf(),
    };
    let mut volumes: Vec<File> = Vec::new();
    for &letter in &letters {
        let file = open_volume(letter).map_err(|e| {
            let holders = rm_holders(&roots);
            if holders.is_empty() {
                Error::io(ctx(), e)
            } else {
                Error::InUse { holders }
            }
        })?;
        lock_volume(&file).map_err(|e| {
            let holders = rm_holders(&roots);
            if holders.is_empty() {
                Error::io(ctx(), e)
            } else {
                Error::InUse { holders }
            }
        })?;
        volumes.push(file);
    }
    for file in &volumes {
        ioctl(file, FSCTL_DISMOUNT_VOLUME, &[], &mut []).map_err(|e| Error::io(ctx(), e))?;
    }
    Ok(volumes)
}

/// Closes the tray of the optical drive at `path` (loads its media).
pub(super) fn load_media(path: &Path) -> Result<()> {
    let ctx = || IoContext::Path {
        op: "loading media in",
        path: path.to_path_buf(),
    };
    if !matches!(parse_target(path), Some(Target::Optical(_))) {
        return Err(Error::unsupported("load media: not an optical drive path"));
    }
    let file = open_device(path).map_err(|e| Error::io(ctx(), e))?;
    ioctl(&file, IOCTL_STORAGE_LOAD_MEDIA, &[], &mut []).map_err(|e| Error::io(ctx(), e))?;
    Ok(())
}

/// The drive letter Windows runs from, upper case.
fn system_letter() -> Option<char> {
    std::env::var("SystemDrive")
        .ok()?
        .chars()
        .next()
        .map(|letter| letter.to_ascii_uppercase())
}

/// Whether the drive at `path` takes its media out (a card, a stick); false when
/// it cannot be asked.
fn removable_media(path: &Path) -> bool {
    OpenOptions::new()
        .access_mode(0)
        .open(path)
        .and_then(|f| descriptor(&f))
        .is_ok_and(|d| d.removable_media)
}

/// Opens a device for the media ioctls: read access, shared.
fn open_device(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)
}

/// Opens `\\.\X:` read/write, shared, as `FSCTL_LOCK_VOLUME` needs. Nothing
/// is ever written through this handle.
fn open_volume(letter: char) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(format!(r"\\.\{letter}:"))
}

/// `FSCTL_LOCK_VOLUME`, retried: up to 5 tries 200 ms apart.
fn lock_volume(file: &File) -> io::Result<()> {
    const TRIES: u32 = 5;
    for attempt in 1..=TRIES {
        match ioctl(file, FSCTL_LOCK_VOLUME, &[], &mut []) {
            Ok(_) => return Ok(()),
            Err(e) if attempt == TRIES => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    Err(io::Error::other("lock retry bound"))
}

/// Asks Plug and Play to eject the USB disk `number`. A veto becomes
/// `InUse`.
fn cm_eject(number: u32, roots: &[String], path: &Path) -> Result<()> {
    let fail = |what: String| Error::io(eject_context(path), io::Error::other(what));
    let disk =
        disk_devnode(number).ok_or_else(|| fail("no device node found for the disk".to_owned()))?;
    // The USB storage device above the disk first, then the disk itself.
    let candidates = [parent_devnode(disk), Some(disk)];
    let mut last = 0;
    for node in candidates.into_iter().flatten() {
        match request_eject(node) {
            EjectResult::Done => return Ok(()),
            EjectResult::Vetoed => {
                return Err(Error::InUse {
                    holders: rm_holders(roots),
                });
            }
            EjectResult::Failed(cr) => last = cr,
        }
    }
    Err(fail(format!(
        "CM_Request_Device_Eject failed (CONFIGRET {last})"
    )))
}

enum EjectResult {
    Done,
    Vetoed,
    Failed(u32),
}

/// `CM_Get_Parent`, or `None` on failure.
#[allow(unsafe_code)]
fn parent_devnode(node: u32) -> Option<u32> {
    let mut parent = 0u32;
    // SAFETY: `parent` is a live, writable u32 and the flags are 0 as
    // documented; `node` is a plain value the API validates.
    let cr = unsafe { CM_Get_Parent(&mut parent, node, 0) };
    (cr == CR_SUCCESS).then_some(parent)
}

/// `CM_Request_Device_EjectW` with no UI.
#[allow(unsafe_code)]
fn request_eject(node: u32) -> EjectResult {
    let mut veto_type: i32 = 0;
    let mut veto_name = [0u16; 260];
    let len = u32::try_from(veto_name.len()).unwrap_or(0);
    // SAFETY: `veto_type` is a live, writable PNP_VETO_TYPE; `veto_name` is a
    // live, writable buffer of exactly `len` UTF-16 units; flags 0 as
    // documented. The call is synchronous.
    let cr =
        unsafe { CM_Request_Device_EjectW(node, &mut veto_type, veto_name.as_mut_ptr(), len, 0) };
    match cr {
        CR_SUCCESS => EjectResult::Done,
        CR_REMOVE_VETOED => EjectResult::Vetoed,
        other => EjectResult::Failed(other),
    }
}

/// Longest interface list read, in UTF-16 units, and the most entries tried.
const MAX_INTERFACE_LIST: u32 = 1 << 18;
const MAX_INTERFACES: usize = 256;

/// The device node of the disk interface whose device number is `number`.
#[allow(unsafe_code)]
fn disk_devnode(number: u32) -> Option<u32> {
    let guid = GUID_DEVINTERFACE_DISK;
    let mut chars: u32 = 0;
    // SAFETY: `chars` is a live, writable u32; `guid` is a live GUID; a null
    // device id means "all devices", as documented.
    let cr = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut chars,
            &guid,
            std::ptr::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if cr != CR_SUCCESS || chars == 0 || chars > MAX_INTERFACE_LIST {
        return None;
    }
    let mut list = vec![0u16; usize::try_from(chars).ok()?];
    // SAFETY: `list` is a live, writable buffer of exactly `chars` UTF-16
    // units, which the API fills with a double-NUL-terminated list.
    let cr = unsafe {
        CM_Get_Device_Interface_ListW(
            &guid,
            std::ptr::null(),
            list.as_mut_ptr(),
            chars,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if cr != CR_SUCCESS {
        return None;
    }
    for entry in list
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .take(MAX_INTERFACES)
    {
        let name = OsString::from_wide(entry);
        let Ok(file) = OpenOptions::new().access_mode(0).open(&name) else {
            continue;
        };
        let mut out = [0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
        let Ok(n) = ioctl(&file, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut out) else {
            continue;
        };
        let found = parse_device_number(out.get(..n).unwrap_or(&[]));
        if !matches!(found, Ok(Some(d)) if d == number) {
            continue;
        }
        let mut terminated = entry.to_vec();
        terminated.push(0);
        let id = interface_instance_id(&terminated)?;
        return locate_devnode(&id);
    }
    None
}

/// The NUL-terminated instance id of the device behind interface `name`
/// (itself NUL-terminated).
#[allow(unsafe_code)]
fn interface_instance_id(name: &[u16]) -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 512];
    let mut size = u32::try_from(buf.len().checked_mul(2)?).ok()?;
    let mut kind: u32 = 0;
    // SAFETY: `name` is a live NUL-terminated UTF-16 string; the key is a
    // static; `kind` is a live, writable u32; `buf` is a live, writable
    // buffer of `size` bytes, and `size` is a live, writable u32.
    let cr = unsafe {
        CM_Get_Device_Interface_PropertyW(
            name.as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut size,
            0,
        )
    };
    if cr != CR_SUCCESS {
        return None;
    }
    let units = usize::try_from(size).ok()? / 2;
    buf.truncate(units.min(buf.len()));
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    buf.truncate(end);
    buf.push(0);
    Some(buf)
}

/// `CM_Locate_DevNodeW` for a NUL-terminated instance id.
#[allow(unsafe_code)]
fn locate_devnode(id: &[u16]) -> Option<u32> {
    let mut node = 0u32;
    // SAFETY: `node` is a live, writable u32 and `id` is a live
    // NUL-terminated UTF-16 string.
    let cr = unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    (cr == CR_SUCCESS).then_some(node)
}

/// A Restart Manager session, ended on drop.
struct RmSession(u32);

impl Drop for RmSession {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful RmStartSession and is
        // ended exactly once, here.
        unsafe {
            RmEndSession(self.0);
        }
    }
}

/// Names of the processes holding any of the volume `roots` (such as
/// `E:\`), from Restart Manager. Empty when it says nothing or fails.
#[allow(unsafe_code)]
fn rm_holders(roots: &[String]) -> Vec<String> {
    if roots.is_empty() {
        return Vec::new();
    }
    let mut handle = 0u32;
    let key_len = usize::try_from(CCH_RM_SESSION_KEY).map_or(33, |n| n.saturating_add(1));
    let mut key = vec![0u16; key_len];
    // SAFETY: `handle` is a live, writable u32 and `key` is a live, writable
    // buffer of CCH_RM_SESSION_KEY + 1 UTF-16 units, as documented.
    let started = unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) };
    if started != 0 {
        return Vec::new();
    }
    let session = RmSession(handle);

    let wide: Vec<Vec<u16>> = roots
        .iter()
        .map(|r| r.encode_utf16().chain(std::iter::once(0)).collect())
        .collect();
    let pointers: Vec<*const u16> = wide.iter().map(|w| w.as_ptr()).collect();
    let Ok(count) = u32::try_from(pointers.len()) else {
        return Vec::new();
    };
    // SAFETY: `pointers` holds `count` pointers to live NUL-terminated
    // UTF-16 strings (`wide`), all outliving the call; no applications or
    // services are passed (zero counts, null arrays).
    let registered = unsafe {
        RmRegisterResources(
            session.0,
            count,
            pointers.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    };
    if registered != 0 {
        return Vec::new();
    }

    // The list can grow between the size query and the fetch: retry a few
    // times with the size RM asked for, within a hard cap.
    let mut capacity: u32 = 8;
    for _ in 0..4 {
        let Ok(slots) = usize::try_from(capacity) else {
            break;
        };
        let mut infos = vec![RM_PROCESS_INFO::default(); slots];
        let mut needed = 0u32;
        let mut have = capacity;
        let mut reasons = 0u32;
        // SAFETY: `infos` is a live, writable array of exactly `have`
        // entries; `needed`, `have` and `reasons` are live, writable u32s;
        // the session handle is valid until `session` drops.
        let r = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut have,
                infos.as_mut_ptr(),
                &mut reasons,
            )
        };
        if r == 0 {
            let n = usize::try_from(have).unwrap_or(0).min(infos.len());
            return collect_holders(infos.iter().take(n).map(|i| i.strAppName.as_slice()));
        }
        if r == ERROR_MORE_DATA {
            capacity = needed.clamp(capacity.saturating_add(1), 256);
        } else {
            break;
        }
    }
    Vec::new()
}

/// Turns NUL-terminated UTF-16 app names into at most [`MAX_HOLDERS`]
/// distinct, trimmed, non-empty names of at most [`MAX_HOLDER_CHARS`] chars.
fn collect_holders<'a>(names: impl IntoIterator<Item = &'a [u16]>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in names {
        let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        let text = String::from_utf16_lossy(raw.get(..end).unwrap_or(&[]));
        let name: String = text.trim().chars().take(MAX_HOLDER_CHARS).collect();
        if name.is_empty() || out.contains(&name) {
            continue;
        }
        out.push(name);
        if out.len() >= MAX_HOLDERS {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// Measured on a mounted ISO's virtual DVD-ROM (a drive that reads only): the listing opens it
    /// read-only, asks GET CONFIGURATION and says it is not a burner. Run by hand with a disc
    /// image mounted: `cargo test -p disk-atlas-lib --lib optical_drives_report -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a mounted disc image or an optical drive"]
    #[allow(clippy::print_stderr)]
    fn optical_drives_report_whether_they_burn() {
        let started = std::time::Instant::now();
        let drives: Vec<_> = list().unwrap().into_iter().filter(|d| d.optical).collect();
        eprintln!("first listing {:?}", started.elapsed());
        let again = std::time::Instant::now();
        let _ = list().unwrap();
        eprintln!("second listing {:?}", again.elapsed());
        for d in &drives {
            eprintln!(
                "{} {:?} media {} burner {} raw query {:?}",
                d.path.display(),
                d.model,
                d.media_present,
                d.burner,
                super::query_burner(&d.path)
            );
        }
        assert!(!drives.is_empty(), "no optical drive listed");
    }

    use super::*;

    /// A zeroed buffer the size of the descriptor header plus `extra` bytes,
    /// with the fields this module reads filled in.
    fn descriptor_bytes(
        removable: u8,
        bus: i32,
        vendor: u32,
        product: u32,
        extra: &[u8],
    ) -> Vec<u8> {
        let mut b = vec![0u8; size_of::<STORAGE_DEVICE_DESCRIPTOR>()];
        b[offset_of!(STORAGE_DEVICE_DESCRIPTOR, RemovableMedia)] = removable;
        let at = offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset);
        b[at..at + 4].copy_from_slice(&vendor.to_ne_bytes());
        let at = offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset);
        b[at..at + 4].copy_from_slice(&product.to_ne_bytes());
        let at = offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType);
        b[at..at + 4].copy_from_slice(&bus.to_ne_bytes());
        b.extend_from_slice(extra);
        b
    }

    const HEADER: u32 = size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32;
    const BUS_SATA: i32 = 11;

    #[test]
    fn struct_layouts_match_the_documented_offsets() {
        assert_eq!(offset_of!(STORAGE_DEVICE_DESCRIPTOR, RemovableMedia), 10);
        assert_eq!(offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset), 12);
        assert_eq!(offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset), 16);
        assert_eq!(offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType), 28);
        assert_eq!(
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties),
            36
        );
        assert_eq!(offset_of!(DISK_GEOMETRY_EX, DiskSize), 24);
        assert_eq!(offset_of!(DISK_GEOMETRY, BytesPerSector), 20);
        assert_eq!(size_of::<STORAGE_PROPERTY_QUERY>(), 12);
        assert_eq!(BusTypeUsb, 7);
    }

    #[test]
    fn descriptor_vendor_and_product() {
        let extra = b"WDC     \0My Passport 25E2  \0";
        let b = descriptor_bytes(0, BusTypeUsb, HEADER, HEADER + 9, extra);
        let d = parse_descriptor(&b).unwrap();
        assert_eq!(d.model.as_deref(), Some("WDC My Passport 25E2"));
        assert!(d.removable, "USB counts as removable");
    }

    #[test]
    fn descriptor_product_only_and_fixed_disk() {
        let b = descriptor_bytes(0, BUS_SATA, 0, HEADER, b"Samsung SSD 870\0");
        let d = parse_descriptor(&b).unwrap();
        assert_eq!(d.model.as_deref(), Some("Samsung SSD 870"));
        assert!(!d.removable);
        let b = descriptor_bytes(1, BUS_SATA, 0, 0, &[]);
        let d = parse_descriptor(&b).unwrap();
        assert_eq!(d.model, None);
        assert!(d.removable, "removable media flag");
        let b = descriptor_bytes(2, BUS_SATA, 0, 0, &[]);
        assert!(parse_descriptor(&b).unwrap().removable, "any non-zero byte");
    }

    #[test]
    fn descriptor_hostile_offsets() {
        // Past the end, at the end, inside the header, u32::MAX: all absent.
        let len = HEADER + 4;
        for bad in [len, len + 1, 4, HEADER - 1, u32::MAX] {
            let b = descriptor_bytes(0, BUS_SATA, bad, bad, b"abc\0");
            assert_eq!(parse_descriptor(&b).unwrap().model, None, "{bad}");
        }
        // No NUL: the string runs to the end of the answer.
        let b = descriptor_bytes(0, BUS_SATA, 0, HEADER, b"  Disk");
        assert_eq!(parse_descriptor(&b).unwrap().model.as_deref(), Some("Disk"));
        // Blank and invalid UTF-8 strings.
        let b = descriptor_bytes(0, BUS_SATA, HEADER, HEADER, b"   \0");
        assert_eq!(parse_descriptor(&b).unwrap().model, None);
        let b = descriptor_bytes(0, BUS_SATA, 0, HEADER, b"A\xFFB\0");
        assert_eq!(
            parse_descriptor(&b).unwrap().model.as_deref(),
            Some("A\u{FFFD}B")
        );
    }

    #[test]
    fn descriptor_bus_and_optical() {
        let cases = [
            (BusTypeUsb, Bus::Usb),
            (BusTypeSd, Bus::Sd),
            (BusTypeMmc, Bus::Mmc),
            (BusTypeSata, Bus::Sata),
            (BusTypeAta, Bus::Sata),
            (BusTypeNvme, Bus::Nvme),
            (BusTypeScsi, Bus::Scsi),
            (BusTypeSas, Bus::Scsi),
            (0, Bus::Other),
            (9999, Bus::Other),
            (-1, Bus::Other),
            (i32::MIN, Bus::Other),
        ];
        for (raw, bus) in cases {
            let b = descriptor_bytes(0, raw, 0, 0, &[]);
            let d = parse_descriptor(&b).unwrap();
            assert_eq!(d.bus, bus, "{raw}");
            assert!(!d.optical);
        }
        let mut b = descriptor_bytes(1, BUS_SATA, 0, 0, &[]);
        b[offset_of!(STORAGE_DEVICE_DESCRIPTOR, DeviceType)] = 0x05;
        let d = parse_descriptor(&b).unwrap();
        assert!(d.optical && d.removable_media);
        assert_eq!(offset_of!(STORAGE_DEVICE_DESCRIPTOR, DeviceType), 8);
    }

    #[test]
    fn device_number_of_optical_and_targets() {
        let wanted = [FILE_DEVICE_CD_ROM, FILE_DEVICE_DVD];
        let b = device_number_bytes(CD_ROM, 2, 0);
        assert_eq!(parse_device_number_of(&b, &wanted).unwrap(), Some(2));
        assert_eq!(parse_device_number(&b).unwrap(), None);
        let b = device_number_bytes(FILE_DEVICE_DISK, 2, 0);
        assert_eq!(parse_device_number_of(&b, &wanted).unwrap(), None);
        assert!(parse_device_number_of(&b[..3], &wanted).is_err());

        let t = |s: &str| parse_target(Path::new(s));
        assert_eq!(t(r"\\.\PhysicalDrive3"), Some(Target::Disk(3)));
        assert_eq!(t(r"\\.\CdRom0"), Some(Target::Optical(0)));
        assert_eq!(t(r"\\.\CDROM12"), Some(Target::Optical(12)));
        for bad in [
            "",
            r"\\.\CdRom",
            r"\\.\CdRom+1",
            r"\\.\CdRom99999999999",
            r"\\.\PhysicalDrive-1",
            r"C:\",
            r"\\.\C:",
        ] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }

    #[test]
    fn holder_names_are_capped_and_cleaned() {
        fn w(s: &str) -> Vec<u16> {
            let mut v: Vec<u16> = s.encode_utf16().collect();
            v.push(0);
            v.extend_from_slice(&[0x41; 4]); // junk after the NUL is ignored
            v
        }
        let long = "x".repeat(500);
        let mut names: Vec<Vec<u16>> = vec![w("  Notepad  "), w("Notepad"), w(""), w(&long)];
        names.extend((0..20).map(|i| w(&format!("app{i}"))));
        let got = collect_holders(names.iter().map(Vec::as_slice));
        assert_eq!(got.len(), MAX_HOLDERS);
        assert_eq!(got[0], "Notepad");
        assert_eq!(got[1].chars().count(), MAX_HOLDER_CHARS);
        assert_eq!(got[2], "app0");
        // A lone surrogate with no NUL is decoded lossily.
        let lossy = collect_holders([&[0xD800u16, 0x41][..]]);
        assert_eq!(lossy, vec!["\u{FFFD}A".to_owned()]);
        assert!(collect_holders(std::iter::empty()).is_empty());
    }

    #[test]
    fn descriptor_too_short_fails() {
        let b = descriptor_bytes(0, BusTypeUsb, 0, 0, &[]);
        let need = offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType) + 4;
        assert!(parse_descriptor(&b[..need]).is_ok());
        for cut in [0, 8, 11, 15, need - 1] {
            let err = parse_descriptor(&b[..cut]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{cut}");
        }
    }

    fn geometry_bytes(sector: u32, size: i64) -> Vec<u8> {
        let mut b = vec![0u8; size_of::<DISK_GEOMETRY_EX>()];
        let at = offset_of!(DISK_GEOMETRY_EX, Geometry) + offset_of!(DISK_GEOMETRY, BytesPerSector);
        b[at..at + 4].copy_from_slice(&sector.to_ne_bytes());
        let at = offset_of!(DISK_GEOMETRY_EX, DiskSize);
        b[at..at + 8].copy_from_slice(&size.to_ne_bytes());
        b
    }

    #[test]
    fn geometry_parses_and_rounds_down() {
        let g = parse_geometry(&geometry_bytes(512, 1 << 30)).unwrap();
        assert_eq!(
            g,
            Some(Geometry {
                size: 1 << 30,
                sector_size: 512
            })
        );
        let g = parse_geometry(&geometry_bytes(4096, 10_000))
            .unwrap()
            .unwrap();
        assert_eq!(g.size, 8192);
        let g = parse_geometry(&geometry_bytes(512, 0)).unwrap().unwrap();
        assert_eq!(g.size, 0);
    }

    #[test]
    fn geometry_rejects_bad_answers() {
        for sector in [0u32, 1, 520, 131_072] {
            assert_eq!(
                parse_geometry(&geometry_bytes(sector, 1 << 20)).unwrap(),
                None
            );
        }
        let err = parse_geometry(&geometry_bytes(512, -1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let b = geometry_bytes(512, 1 << 20);
        let need = offset_of!(DISK_GEOMETRY_EX, DiskSize) + 8;
        assert!(parse_geometry(&b[..need]).is_ok());
        for cut in [0, 20, 24, need - 1] {
            let err = parse_geometry(&b[..cut]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{cut}");
        }
    }

    fn device_number_bytes(device_type: u32, number: u32, partition: u32) -> Vec<u8> {
        let mut b = vec![0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
        let at = offset_of!(STORAGE_DEVICE_NUMBER, DeviceType);
        b[at..at + 4].copy_from_slice(&device_type.to_ne_bytes());
        let at = offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber);
        b[at..at + 4].copy_from_slice(&number.to_ne_bytes());
        let at = offset_of!(STORAGE_DEVICE_NUMBER, PartitionNumber);
        b[at..at + 4].copy_from_slice(&partition.to_ne_bytes());
        b
    }

    /// `FILE_DEVICE_CD_ROM` and `FILE_DEVICE_NETWORK_FILE_SYSTEM`.
    const CD_ROM: u32 = 2;
    const NETWORK_FS: u32 = 0x14;

    #[test]
    fn device_number_layout_matches_the_documented_offsets() {
        assert_eq!(offset_of!(STORAGE_DEVICE_NUMBER, DeviceType), 0);
        assert_eq!(offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber), 4);
        assert_eq!(offset_of!(STORAGE_DEVICE_NUMBER, PartitionNumber), 8);
        assert_eq!(size_of::<STORAGE_DEVICE_NUMBER>(), 12);
        assert_eq!(FILE_DEVICE_DISK, 7);
        assert_eq!(IOCTL_STORAGE_GET_DEVICE_NUMBER, 0x002D_1080);
    }

    #[test]
    fn device_number_of_a_disk() {
        let b = device_number_bytes(FILE_DEVICE_DISK, 3, 2);
        assert_eq!(parse_device_number(&b).unwrap(), Some(3));
        let b = device_number_bytes(FILE_DEVICE_DISK, 0, 0);
        assert_eq!(parse_device_number(&b).unwrap(), Some(0));
        // The partition number is not needed: an answer cut before it parses.
        assert_eq!(parse_device_number(&b[..8]).unwrap(), Some(0));
        // Trailing bytes are ignored.
        let mut b = device_number_bytes(FILE_DEVICE_DISK, u32::MAX, u32::MAX);
        b.extend_from_slice(&[0xFF; 8]);
        assert_eq!(parse_device_number(&b).unwrap(), Some(u32::MAX));
    }

    #[test]
    fn device_number_of_other_devices_is_none() {
        for t in [0, 1, CD_ROM, 6, 8, NETWORK_FS, u32::MAX] {
            let b = device_number_bytes(t, 1, 1);
            assert_eq!(parse_device_number(&b).unwrap(), None, "{t}");
        }
    }

    #[test]
    fn device_number_too_short_fails() {
        let b = device_number_bytes(FILE_DEVICE_DISK, 1, 1);
        for cut in [0, 1, 4, 7] {
            let err = parse_device_number(&b[..cut]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{cut}");
        }
    }

    #[test]
    fn physical_drive_paths() {
        assert_eq!(physical_drive_path(0), Path::new(r"\\.\PhysicalDrive0"));
        assert_eq!(physical_drive_path(17), Path::new(r"\\.\PhysicalDrive17"));
        assert_eq!(
            physical_drive_path(u32::MAX),
            Path::new(r"\\.\PhysicalDrive4294967295")
        );
    }

    #[test]
    fn open_missing_drive_is_an_opening_error() {
        let path = Path::new(r"\\.\PhysicalDrive999");
        match open(path).unwrap_err() {
            Error::Io {
                context: IoContext::Path { op, path: p },
                ..
            }
            | Error::AccessDenied {
                context: IoContext::Path { op, path: p },
            } => {
                assert_eq!(op, "opening");
                assert_eq!(p, path);
            }
            other => panic!("expected an opening error, got {other:?}"),
        }
    }
}
