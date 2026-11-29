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

//! macOS: `/dev/rdiskN`, for reading and (Y3 F3) for writing a partition.
//!
//! **Built from Apple's documentation and not driven**: no Mac was
//! available, so nothing here has run on macOS (a hand-check line). What it
//! does, from the `authopen(1)` and `diskutil(8)` manual pages:
//!
//! - geometry from `diskutil info -plist` (`lseek` to the end of a raw disk
//!   is not reliable on macOS);
//! - the refusal while any volume of the disk is mounted, from `mount`;
//! - the descriptor from `/usr/libexec/authopen -stdoutpipe -o <O_RDWR>`,
//!   macOS's own authorised open: it shows the system password dialog and
//!   sends the open descriptor back over a socket (`SCM_RIGHTS`). **Never
//!   `-w`**: the manual page says `-w` opens the file and truncates it;
//! - unmounting and mounting through `diskutil unmount` and `diskutil
//!   mount`, the calls DiskArbitration's `DADiskUnmount` and `DADiskMount`
//!   make, without FFI.

use std::fs::{File, OpenOptions};
use std::io::{self, IoSliceMut};
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::OFlags;
use rustix::net::{
    AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SocketFlags, SocketType,
    recvmsg, socketpair,
};

use super::MountedVolume;
use super::mounts::{self, MAX_LISTING};
use super::posix::{Geometry, mounted_refusal};
use crate::error::{Error, IoContext, Result};

const AUTHOPEN: &str = "/usr/libexec/authopen";
const DISKUTIL: &str = "/usr/sbin/diskutil";

fn context(op: &'static str, path: &Path) -> IoContext {
    IoContext::Path {
        op,
        path: path.to_path_buf(),
    }
}

/// `diskN` for a path that names a whole disk (`/dev/diskN`, `/dev/rdiskN`).
fn whole_disk_id(path: &Path) -> Result<String> {
    let text = path.to_str().unwrap_or_default();
    match mounts::macos_disk_id(text) {
        Some(id) if text.ends_with(id) => Ok(id.to_string()),
        _ => Err(Error::ReadOnly {
            reason: "this is not a whole disk (/dev/diskN)".into(),
        }),
    }
}

/// Runs a tool of the system and returns its output, bounded.
fn run(program: &str, args: &[&str], path: &Path, op: &'static str) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::io(context(op, path), e))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(output.stderr.get(..512).unwrap_or(&output.stderr));
        return Err(Error::io(
            context(op, path),
            io::Error::other(format!("{program} failed: {}", text.trim())),
        ));
    }
    let stdout = output.stdout.get(..MAX_LISTING).unwrap_or(&output.stdout);
    Ok(String::from_utf8_lossy(stdout).into_owned())
}

pub(super) fn geometry(path: &Path) -> Result<Geometry> {
    let id = whole_disk_id(path)?;
    let node = format!("/dev/{id}");
    let xml = run(DISKUTIL, &["info", "-plist", &node], path, "opening")?;
    let bad = |what| {
        Error::io(
            context("opening", path),
            io::Error::new(io::ErrorKind::InvalidData, what),
        )
    };
    let len = mounts::plist_integer(&xml, "TotalSize")
        .or_else(|| mounts::plist_integer(&xml, "Size"))
        .ok_or_else(|| bad("diskutil gave no size"))?;
    let sector = mounts::plist_integer(&xml, "DeviceBlockSize")
        .and_then(|s| u32::try_from(s).ok())
        .ok_or_else(|| bad("diskutil gave no sector size"))?;
    Geometry::checked(len, sector).map_err(|e| Error::io(context("opening", path), e))
}

/// The mounted volumes of the disk at `path`, from `mount`.
pub(super) fn mounted_volumes(path: &Path) -> Result<Vec<MountedVolume>> {
    let id = whole_disk_id(path)?;
    let text = run("/sbin/mount", &[], path, "checking the mounts of")?;
    Ok(mounts::parse_macos_mount(&text)
        .into_iter()
        .filter(|(device, _)| mounts::macos_disk_id(device) == Some(id.as_str()))
        .map(|(device, point)| MountedVolume {
            device: PathBuf::from(device),
            mount_point: Some(point),
        })
        .collect())
}

pub(super) fn ensure_unmounted(path: &Path) -> Result<()> {
    let volumes = mounted_volumes(path)?;
    if volumes.is_empty() {
        Ok(())
    } else {
        Err(mounted_refusal(&volumes, "is mounted"))
    }
}

/// The raw node for a disk (`/dev/rdiskN`): the character device that takes
/// sector-aligned I/O without the buffer cache.
fn raw_node(path: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(format!("/dev/r{}", whole_disk_id(path)?)))
}

/// Opens the raw node: directly for reading when the user may, else (and
/// always for writing) through `authopen`.
pub(super) fn open_file(path: &Path, write: bool) -> Result<File> {
    let node = raw_node(path)?;
    if !write {
        match OpenOptions::new().read(true).open(&node) {
            Ok(file) => return Ok(file),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
            Err(e) => return Err(Error::io(context("opening", &node), e)),
        }
    }
    let flags = if write { OFlags::RDWR } else { OFlags::RDONLY };
    authopen(&node, flags)
}

/// Asks `authopen` for a descriptor. It shows the system's authorisation
/// dialog, opens the node itself and sends the descriptor back over the
/// socket that is its standard output.
fn authopen(node: &Path, flags: OFlags) -> Result<File> {
    let op = "opening through authopen";
    let fail = |e: io::Error| Error::io(context(op, node), e);
    let (parent, child) = socketpair(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::empty(),
        None,
    )
    .map_err(|e| fail(e.into()))?;
    // macOS has no SOCK_CLOEXEC: keep the parent's end out of any other child.
    rustix::io::fcntl_setfd(&parent, rustix::io::FdFlags::CLOEXEC).map_err(|e| fail(e.into()))?;
    let mut process = {
        let mut command = Command::new(AUTHOPEN);
        command
            .args(mounts::authopen_args(&node.to_string_lossy(), flags.bits()))
            .stdin(Stdio::null())
            .stdout(Stdio::from(child))
            .stderr(Stdio::null());
        command.spawn().map_err(fail)?
        // `command` is dropped here, and with it the parent's copy of the
        // child's end: without that the read below would never see the end
        // of the stream when authopen exits without sending anything.
    };
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let mut data = [0u8; 16];
    let received = recvmsg(
        &parent,
        &mut [IoSliceMut::new(&mut data)],
        &mut control,
        RecvFlags::empty(),
    );
    let mut file = None;
    if received.is_ok() {
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(mut fds) = message {
                file = file.or_else(|| fds.next().map(File::from));
            }
        }
    }
    let status = process.wait().map_err(fail)?;
    match (file, received) {
        (Some(file), _) => Ok(file),
        // authopen exits without a descriptor when the person cancels the
        // dialog or the right is refused.
        (None, Ok(_)) if !status.success() => Err(Error::AccessDenied {
            context: context(op, node),
        }),
        (None, Ok(_)) => Err(fail(io::Error::other("authopen sent no descriptor"))),
        (None, Err(e)) => Err(fail(e.into())),
    }
}

/// `diskutil unmount` of one volume (no force).
pub(super) fn unmount(device: &Path) -> Result<()> {
    let node = device.to_string_lossy();
    run(DISKUTIL, &["unmount", &node], device, "unmounting").map(|_| ())
}

/// `diskutil mount` of one volume; the mount point `mount` then lists for it.
pub(super) fn mount(device: &Path) -> Result<PathBuf> {
    let node = device.to_string_lossy();
    run(DISKUTIL, &["mount", &node], device, "mounting")?;
    let text = run("/sbin/mount", &[], device, "mounting")?;
    Ok(mounts::parse_macos_mount(&text)
        .into_iter()
        .find(|(d, _)| Path::new(d) == device)
        .map_or_else(PathBuf::new, |(_, point)| point))
}
