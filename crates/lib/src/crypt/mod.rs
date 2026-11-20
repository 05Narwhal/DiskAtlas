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
//!
//! [`luks`] reads the LUKS1 and LUKS2 headers and finds the volume key from a
//! password; [`source::Decrypted`] is the [`BlockSource`](crate::io::block::BlockSource)
//! that decrypts the payload sector by sector as it is read; [`xts`] is the
//! AES-XTS mode, written here over the `aes` block cipher; [`kdf`] holds the
//! key derivation (PBKDF2, Argon2) and the anti-forensic merge.
//!
//! [`bitlocker`] does the same for BitLocker (FVE metadata, password and
//! recovery-password protectors, AES-XTS and AES-CBC volumes), with the AES-CCM
//! that wraps its keys in the private `ccm` module.
//!
//! Secrets (the password, derived keys, the keyslot material, the volume key)
//! live in [`zeroize::Zeroizing`] buffers and are wiped when dropped. Nothing
//! here formats or logs one, and no key-holding type derives `Debug`.

pub mod bitlocker;
mod ccm;
pub mod kdf;
pub mod luks;
pub mod source;
pub mod xts;

#[cfg(test)]
mod bitlocker_image;
#[cfg(test)]
mod bitlocker_tests;
#[cfg(test)]
mod fuzz_seeds;
#[cfg(test)]
mod test_image;
#[cfg(test)]
mod tests;

use crate::error::{CorruptKind, Corruption, Error, Location};

/// A damaged-header error for `structure`, with no location.
pub(crate) fn corrupt(structure: &'static str, kind: CorruptKind) -> Error {
    Error::Corrupt(Corruption::new(structure, Location::Unspecified, kind))
}

/// A field that is missing or holds a value the format does not allow.
pub(crate) fn bad_field(structure: &'static str, field: &'static str, value: u64) -> Error {
    corrupt(structure, CorruptKind::InvalidValue { field, value })
}

/// A field that points or counts past `limit`.
pub(crate) fn out_of_range(
    structure: &'static str,
    field: &'static str,
    value: u64,
    limit_name: &'static str,
    limit: u64,
) -> Error {
    corrupt(
        structure,
        CorruptKind::OutOfRange {
            field,
            value,
            limit_name,
            limit,
        },
    )
}

/// `text` shortened and stripped of control characters, for an error message
/// that names a cipher or a hash found on disk.
pub(crate) fn clip(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect::<String>()
}
