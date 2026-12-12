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

//! Encrypted volumes: opening them with a password, read-only.

//! VeraCrypt and TrueCrypt volumes (Y4 C5): a container file, a partition or a disk.
//!
//! A VeraCrypt volume has no signature (it looks like noise), so it is never found by
//! [`crate::fs::probe`]: the person says "this is a VeraCrypt volume" and gives the password, PIM and
//! keyfiles, and these functions unlock it and mount the file system inside. Writing goes through
//! `atlas-veracrypt`'s encrypting device, so every format with a writer row writes through the
//! encryption unchanged; the headers are never written.

use std::sync::Arc;

/// The crate itself, for the fuzz target.
pub use atlas_veracrypt as raw;
#[cfg(feature = "fuzz-util")]
pub use atlas_veracrypt::test_util;
pub use atlas_veracrypt::{Credentials, Decrypted, Family, Info, Options, Prf};

use crate::error::Result;
use crate::fs::FileSystem;
use crate::fs::probe::{Mount, mount, probe};
use crate::fs::writable::mount_writable;
use crate::io::block::{BlockSource, BlockTarget};

/// Unlocks the VeraCrypt or TrueCrypt volume in `source` and mounts the file system inside it for reading.
/// [`crate::error::Error::WrongPassword`] when nothing opens.
pub fn mount_veracrypt(
    source: Arc<dyn BlockSource>,
    credentials: &Credentials<'_>,
    options: &Options,
) -> Result<Arc<dyn FileSystem>> {
    let plain = atlas_veracrypt::open(source)?.unlock_source(credentials, options)?;
    mount_inside(plain)
}

/// Unlocks the volume in `target` and gives its data area as a target that encrypts what is written to it. The
/// header and everything outside the data area are out of reach; nothing is written by the unlock.
pub fn unlock_veracrypt_writable(
    target: Arc<dyn BlockTarget>,
    credentials: &Credentials<'_>,
    options: &Options,
) -> Result<Arc<Decrypted>> {
    atlas_veracrypt::open_writable(target)?.unlock_target(credentials, options)
}

/// As [`unlock_veracrypt_writable`] with the hidden volume protected: `hidden` opens the hidden volume's header,
/// and a write that would touch its bytes is refused.
pub fn unlock_veracrypt_protected(
    target: Arc<dyn BlockTarget>,
    outer: &Credentials<'_>,
    hidden: &Credentials<'_>,
    options: &Options,
) -> Result<Arc<Decrypted>> {
    atlas_veracrypt::open_writable(target)?.unlock_target_protecting(outer, hidden, options)
}

/// Mounts the file system inside the VeraCrypt volume in `target` for writing: [`unlock_veracrypt_writable`],
/// then [`probe`] and [`mount_writable`] on the decrypted target. Nothing is written by the mount.
pub fn mount_veracrypt_writable(
    target: Arc<dyn BlockTarget>,
    credentials: &Credentials<'_>,
    options: &Options,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let inner = unlock_veracrypt_writable(target, credentials, options)?;
    mount_inner_writable(inner, utc_offset_secs)
}

/// [`mount_veracrypt_writable`] with the hidden volume protected ([`unlock_veracrypt_protected`]).
pub fn mount_veracrypt_protected_writable(
    target: Arc<dyn BlockTarget>,
    outer: &Credentials<'_>,
    hidden: &Credentials<'_>,
    options: &Options,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let inner = unlock_veracrypt_protected(target, outer, hidden, options)?;
    mount_inner_writable(inner, utc_offset_secs)
}

fn mount_inner_writable(
    inner: Arc<Decrypted>,
    utc_offset_secs: i32,
) -> Result<Arc<dyn FileSystem>> {
    let content = probe(&*inner)?;
    mount_writable(inner, content, utc_offset_secs)
}

/// Probes and mounts what an unlocked volume holds: one file system, not another container.
fn mount_inside(payload: Arc<Decrypted>) -> Result<Arc<dyn FileSystem>> {
    let content = probe(&*payload)?;
    match mount(payload, content)? {
        Some(Mount::Volume(fs)) => Ok(fs),
        Some(_) => Err(crate::error::Error::unsupported(format!(
            "the unlocked volume holds a container ({}) that cannot be opened inside a VeraCrypt volume yet",
            content.format_name()
        ))),
        None => Err(crate::error::Error::unsupported(format!(
            "the unlocked volume holds {}, which has no reader",
            content.format_name()
        ))),
    }
}
