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

//! Verify after write (Y5 A2): when a finished write is read back.
//!
//! The mechanism is `atlas_fs_core::verify` (a tee that fingerprints the source as it streams
//! out, a read-back after the commit, a failure that names the file). This module holds the
//! app's side of the contract: the policy, and which volumes are trusted without it.
//!
//! Julian's rule (Y5 plan): verify is **on by default for every writer that is not proven on
//! real devices** (today every writer except NTFS on Windows), and a setting forces it
//! everywhere ([`set_always`]). There is no setting that turns it off for the others.

use std::sync::atomic::{AtomicBool, Ordering};

pub use atlas_fs_core::verify::{Fingerprint, Fingerprinter, Tee, VerifyPolicy, read_back};

static ALWAYS: AtomicBool = AtomicBool::new(false);

/// Forces the read-back on every writer (the "Verify every write" setting).
pub fn set_always(always: bool) {
    ALWAYS.store(always, Ordering::Relaxed);
}

/// The policy in force.
#[must_use]
pub fn policy() -> VerifyPolicy {
    if ALWAYS.load(Ordering::Relaxed) {
        VerifyPolicy::Always
    } else {
        VerifyPolicy::Auto
    }
}

/// True when the writer of the volume named `format` (`FileSystem::info().format`) was proven on
/// a real device: NTFS, and only on Windows, where Julian ran it against a real disk. The
/// capability matrix agrees (`docs/capabilities.md`, a test checks it).
#[must_use]
pub fn proven_on_real_devices(format: Option<&str>) -> bool {
    cfg!(windows) && format == Some("NTFS")
}

/// True when a write to the volume named `format` is read back now.
#[must_use]
pub fn required(format: Option<&str>) -> bool {
    policy().required(proven_on_real_devices(format))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::capabilities;
    use crate::fs::writable::WRITERS;
    use atlas_fs_core::capability::{Feature, Level};

    #[test]
    fn only_ntfs_is_proven_and_the_matrix_agrees() {
        for row in WRITERS {
            let caps = capabilities::for_content(row.content).expect("every writer is described");
            let proven = caps.level(Feature::Create, true) == Some(Level::RealDevices);
            assert_eq!(
                proven,
                row.format == "NTFS",
                "{}: the matrix says proven={proven}, the policy trusts only NTFS",
                row.format
            );
        }
        assert_eq!(proven_on_real_devices(Some("NTFS")), cfg!(windows));
        assert!(!proven_on_real_devices(Some("ext")));
    }

    #[test]
    fn always_forces_it_even_on_ntfs() {
        set_always(false);
        assert!(required(Some("ext")));
        assert_eq!(required(Some("NTFS")), !cfg!(windows));
        set_always(true);
        assert!(required(Some("NTFS")));
        set_always(false);
    }
}
