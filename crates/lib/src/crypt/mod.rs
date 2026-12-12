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
//! The readers live in the `atlas-luks` and `atlas-bitlocker` libraries
//! ([`luks`], [`kdf`], [`source`] and [`xts`] from the first, [`bitlocker`]
//! from the second); this module re-exports them under their old paths. What
//! an unlocked volume holds is mounted through [`crate::fs::probe`], which
//! passes the libraries its own mounter.

pub use atlas_bitlocker::bitlocker;
pub use atlas_luks::{kdf, luks, source, xts};
pub mod veracrypt;

#[cfg(test)]
mod bitlocker_tests;
#[cfg(test)]
mod corestorage_tests;
#[cfg(test)]
mod corestorage_write_tests;
#[cfg(test)]
mod fuzz_seeds;
#[cfg(test)]
mod luks_tests;
#[cfg(test)]
mod luks_write_tests;
#[cfg(test)]
mod veracrypt_write_tests;
