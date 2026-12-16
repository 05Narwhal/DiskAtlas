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

//! The `FileSystem` trait, its data types and the probe registry.
//!
//! A filesystem is a tree of nodes named by [`NodeId`]. Folders are listed
//! through a [`DirStream`], which fills [`DirBatch`]es: one allocation for
//! all the names of a page instead of one per entry.
//!
//! The trait holds what has an implementation and a caller. Methods a
//! format may lack have defaults (`Unsupported` or empty), so a new format
//! starts with the five required methods and grows from there.

pub use atlas_fs_core::fs::*;

pub use atlas_apfs as apfs;
pub mod bin;
#[cfg(test)]
mod bin_exfat_tests;
#[cfg(test)]
mod bin_f2fs_tests;
#[cfg(test)]
mod bin_fat_tests;
pub mod bin_items;
mod bin_linux;
#[cfg(test)]
mod bin_linux_writers_tests;
#[cfg(test)]
mod bin_udf_tests;
mod bin_windows;
#[cfg(test)]
mod bin_windows_tests;
#[cfg(test)]
mod bin_xfs_tests;
#[cfg(test)]
mod bin_y4_tests;
pub mod capabilities;
pub mod name_rules;
pub use atlas_affs as affs;
pub use atlas_btrfs as btrfs;
pub use atlas_cramfs as cramfs;
pub use atlas_erofs as erofs;
pub use atlas_exfat as exfat;
pub use atlas_ext as ext;
pub use atlas_fat as fat;
pub use atlas_hfs as hfs;
pub use atlas_hfsplus as hfsplus;
pub use atlas_iso9660 as iso9660;
pub use atlas_littlefs as littlefs;
pub mod disc;
#[cfg(test)]
mod disc_tests;
pub mod efs;
#[cfg(windows)]
mod efs_windows;
#[cfg(all(windows, test))]
mod efs_windows_tests;
#[cfg(feature = "emulated-burner")]
pub mod emulated_burner;
pub mod native;
pub mod pending;
#[cfg(test)]
mod pending_tests;
pub use atlas_ntfs as ntfs;
pub mod probe;
pub mod rebuild;
#[cfg(test)]
mod rebuild_tests;
pub mod repair;
pub use atlas_f2fs as f2fs;
pub use atlas_squashfs as squashfs;
pub use atlas_udf as udf;
pub use atlas_xfs as xfs;
pub mod verify;
pub mod writable;

#[cfg(test)]
mod affs_tests;
#[cfg(test)]
mod apfs_tests;
#[cfg(test)]
mod btrfs_fuzz_seeds;
#[cfg(test)]
mod btrfs_tests;
#[cfg(test)]
mod cramfs_tests;
#[cfg(test)]
mod erofs_tests;
#[cfg(test)]
mod exfat_fuzz_seeds;
#[cfg(test)]
mod exfat_tests;
#[cfg(test)]
mod ext_fuzz_seeds;
#[cfg(test)]
mod ext_tests;
#[cfg(test)]
mod f2fs_tests;
#[cfg(test)]
mod fat_fuzz_seeds;
#[cfg(test)]
mod fat_tests;
#[cfg(test)]
mod hfs_fuzz_seeds;
#[cfg(test)]
mod hfs_tests;
#[cfg(test)]
mod hfsplus_fuzz_seeds;
#[cfg(test)]
mod hfsplus_tests;
#[cfg(test)]
mod iso9660_fuzz_seeds;
#[cfg(test)]
mod iso9660_tests;
#[cfg(test)]
mod littlefs_tests;
#[cfg(test)]
mod squashfs_tests;
#[cfg(test)]
mod testkit_tests;
#[cfg(test)]
mod udf_fuzz_seeds;
#[cfg(test)]
mod udf_tests;
#[cfg(test)]
mod xfs_fuzz_seeds;
#[cfg(test)]
mod xfs_tests;
