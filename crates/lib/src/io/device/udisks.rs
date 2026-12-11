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

//! udisks2 over the system D-Bus (Y3 F3, Linux): the way to a device the
//! user may not open, to unmount a volume and to mount it again.
//!
//! `Block.OpenDevice` returns a file descriptor and polkit asks the person for
//! their password; `Filesystem.Unmount` and `Filesystem.Mount` are the
//! calls of `udisksctl unmount` and `mount`. Blocking zbus only: no async
//! type leaves this file. Needs a running udisks2 and system bus; without
//! them every call is an error and the caller reports it.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedFd, Value};

use crate::error::{Error, IoContext, Result};

const DEST: &str = "org.freedesktop.UDisks2";
const BLOCKS: &str = "/org/freedesktop/UDisks2/block_devices/";

fn context(op: &'static str, path: &Path) -> IoContext {
    IoContext::Path {
        op,
        path: path.to_path_buf(),
    }
}

/// The D-Bus object path of the block device `device`. Only names made of
/// letters, digits and `_` map to themselves (`sdb1`, `nvme0n1p2`,
/// `loop0p1`); a name udisks escapes (`dm-0`) is not supported.
fn object_path(device: &Path) -> Result<String> {
    let canonical =
        std::fs::canonicalize(device).map_err(|e| Error::io(context("finding", device), e))?;
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .ok_or_else(|| Error::unsupported("this device name through udisks2"))?;
    Ok(format!("{BLOCKS}{name}"))
}

/// Maps a D-Bus failure: polkit's refusal is `AccessDenied` ("needs
/// elevation"), a device the system holds is a refusal to write, the rest an
/// I/O error with udisks's own text.
fn map_error(op: &'static str, device: &Path, error: &zbus::Error) -> Error {
    let name = match error {
        zbus::Error::MethodError(name, ..) => name.as_str(),
        _ => "",
    };
    if name.contains("NotAuthorized") {
        return Error::AccessDenied {
            context: context(op, device),
        };
    }
    if name.ends_with("DeviceBusy") || name.ends_with("AlreadyMounted") {
        return Error::ReadOnly {
            reason: "the disk or one of its volumes is in use by the system: unmount it first"
                .into(),
        };
    }
    Error::io(
        context(op, device),
        std::io::Error::other(error.to_string()),
    )
}

fn block_proxy<'a>(
    connection: &'a Connection,
    object: &'a str,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    Proxy::new(connection, DEST, object, interface)
}

/// `Block.OpenDevice`: a descriptor for the device, read-only or
/// read-write. A write handle is asked for with `O_SYNC` and `O_EXCL`, the
/// same as the direct open (udisks2's own text for `flags` was not checked
/// against a running daemon: an error here refuses writing, it never opens
/// a device without the claim).
///
/// `interactive` false adds `auth.no_user_interaction`: polkit then never
/// shows a dialog and refuses when it would need one (the listing and the
/// background scan read with it; only a user's own action may ask).
pub(super) fn open_device(device: &Path, write: bool, interactive: bool) -> Result<File> {
    let op = if write {
        "opening for writing"
    } else {
        "opening"
    };
    let object = object_path(device)?;
    let connection = Connection::system().map_err(|e| map_error(op, device, &e))?;
    let proxy = block_proxy(&connection, &object, "org.freedesktop.UDisks2.Block")
        .map_err(|e| map_error(op, device, &e))?;
    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    if !interactive {
        options.insert("auth.no_user_interaction", Value::from(true));
    }
    let mode = if write {
        let flags = (OFlags::EXCL | OFlags::SYNC).bits().cast_signed();
        options.insert("flags", Value::from(flags));
        "rw"
    } else {
        "r"
    };
    let fd: OwnedFd = proxy
        .call("OpenDevice", &(mode, options))
        .map_err(|e| map_error(op, device, &e))?;
    Ok(File::from(std::os::fd::OwnedFd::from(fd)))
}

/// The refusal when there is no system bus to reach udisks2 over.
fn no_bus(device: &Path) -> Error {
    Error::ReadOnly {
        reason: format!(
            "{} is mounted and this system has no udisks2 to unmount it: unmount it first",
            device.display()
        )
        .into(),
    }
}

/// `Filesystem.Unmount` on one volume (no force).
pub(super) fn unmount(device: &Path) -> Result<()> {
    let object = object_path(device)?;
    let map = |e: zbus::Error| map_error("unmounting", device, &e);
    // No system bus (a container, WSL without systemd): nothing can unmount
    // for us, so the person does it (writers §9).
    let connection = Connection::system().map_err(|_| no_bus(device))?;
    let proxy =
        block_proxy(&connection, &object, "org.freedesktop.UDisks2.Filesystem").map_err(map)?;
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    proxy.call::<_, _, ()>("Unmount", &(options,)).map_err(map)
}

/// `Filesystem.Mount` on one volume; the mount point udisks chose.
pub(super) fn mount(device: &Path) -> Result<PathBuf> {
    let object = object_path(device)?;
    let map = |e: zbus::Error| map_error("mounting", device, &e);
    let connection = Connection::system().map_err(map)?;
    let proxy =
        block_proxy(&connection, &object, "org.freedesktop.UDisks2.Filesystem").map_err(map)?;
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    let point: String = proxy.call("Mount", &(options,)).map_err(map)?;
    Ok(PathBuf::from(point))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_device_is_an_error_not_a_panic() {
        assert!(object_path(Path::new("/dev/definitely-not-a-device")).is_err());
    }
}
