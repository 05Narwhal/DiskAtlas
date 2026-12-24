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

//! What every format Disk Atlas knows can do, in one place (Y5 A1).
//!
//! Each `atlas-*` crate exports a `CAPABILITIES` const; this module gathers
//! them with the formats nobody reads yet, answers "what does this format do"
//! by name or by probe content, and renders `docs/capabilities.md`. The tests
//! keep the description, the writer table ([`super::writable::WRITERS`]) and
//! the probe ([`super::probe::Content`]) from drifting apart, and check every
//! `release:` and `doc:` proof against its file.

use super::probe::Content;
pub use atlas_fs_core::capability::Capabilities;
use atlas_fs_core::capability::Kind;

/// Formats the project knows of and no crate reads yet: they claim nothing,
/// and the gap list names the lane that owns each (`y5-lanes.md`).
pub const PLANNED: &[Capabilities] = &[
    Capabilities::planned("zfs", "ZFS", Kind::Filesystem).limits(&[
        "Datasets are not read: atlas-zfs finds pools and their devices only (Y5 V4); the filesystem is a P3 study (A5).",
    ]),
    Capabilities::planned("fusion", "Fusion Drive", Kind::Layer).limits(&[
        "Read in atlas-apfs (two-device containers) and atlas-corestorage (volume groups), \
         generated images, no oracle; the app groups the two disks and lists the volumes read only (Y5 W4); an encrypted boot volume is refused.",
    ]),
    Capabilities::planned("mfs", "Macintosh File System (MFS)", Kind::Filesystem)
        .limits(&["The probe names it; there is no reader."]),
    Capabilities::planned("refs", "ReFS", Kind::Filesystem).limits(&["P3 scope study only (A5)."]),
    Capabilities::planned("ufs", "UFS and UFS2", Kind::Filesystem)
        .limits(&["P3 scope study only (A5)."]),
    Capabilities::planned("bcachefs", "bcachefs", Kind::Filesystem)
        .limits(&["P3 scope study only (A5)."]),
    Capabilities::planned("nilfs2", "NILFS2", Kind::Filesystem)
        .limits(&["P3 scope study only (A5)."]),
    Capabilities::planned("jfs", "JFS", Kind::Filesystem).limits(&["P3 scope study only (A5)."]),
    Capabilities::planned("befs", "BeFS", Kind::Filesystem).limits(&["P3 scope study only (A5)."]),
    Capabilities::planned("hammer2", "HAMMER2", Kind::Filesystem)
        .limits(&["P3 scope study only (A5)."]),
];

/// Every description, crates first (in the order of the sidebar's formats),
/// then [`PLANNED`].
#[must_use]
pub fn all() -> Vec<&'static Capabilities> {
    let crates: [&'static [Capabilities]; 38] = [
        atlas_hfs::CAPABILITIES,
        atlas_hfsplus::CAPABILITIES,
        atlas_apfs::CAPABILITIES,
        atlas_ntfs::CAPABILITIES,
        atlas_fat::CAPABILITIES,
        atlas_exfat::CAPABILITIES,
        atlas_ext::CAPABILITIES,
        atlas_xfs::CAPABILITIES,
        atlas_btrfs::CAPABILITIES,
        atlas_f2fs::CAPABILITIES,
        atlas_udf::CAPABILITIES,
        atlas_iso9660::CAPABILITIES,
        atlas_squashfs::CAPABILITIES,
        atlas_cramfs::CAPABILITIES,
        atlas_erofs::CAPABILITIES,
        atlas_littlefs::CAPABILITIES,
        atlas_affs::CAPABILITIES,
        atlas_luks::CAPABILITIES,
        atlas_bitlocker::CAPABILITIES,
        atlas_veracrypt::CAPABILITIES,
        atlas_corestorage::CAPABILITIES,
        atlas_dmg::CAPABILITIES,
        atlas_sparsebundle::CAPABILITIES,
        atlas_dc42::CAPABILITIES,
        atlas_vhd::CAPABILITIES,
        atlas_vmdk::CAPABILITIES,
        atlas_vdi::CAPABILITIES,
        atlas_qcow2::CAPABILITIES,
        atlas_simg::CAPABILITIES,
        atlas_wim::CAPABILITIES,
        atlas_archive::CAPABILITIES,
        atlas_partition::CAPABILITIES,
        atlas_raid::CAPABILITIES,
        atlas_lvm::CAPABILITIES,
        atlas_ldm::CAPABILITIES,
        atlas_spaces::CAPABILITIES,
        atlas_zfs::CAPABILITIES,
        atlas_optical::CAPABILITIES,
    ];
    crates
        .iter()
        .flat_map(|caps| caps.iter())
        .chain(PLANNED.iter())
        .collect()
}

/// The description with this id (`"hfsplus"`).
#[must_use]
pub fn by_id(id: &str) -> Option<&'static Capabilities> {
    all().into_iter().find(|caps| caps.id == id)
}

/// The description of what the probe found: the one the sidebar and the
/// write guard ask. `None` for [`Content::Empty`] and [`Content::Unknown`].
#[must_use]
pub fn for_content(content: Content) -> Option<&'static Capabilities> {
    let id = match content {
        Content::Apfs => "apfs",
        Content::HfsPlus | Content::Hfsx | Content::HfsWrapped => "hfsplus",
        Content::Hfs => "hfs",
        Content::Mfs => "mfs",
        Content::CoreStorage => "corestorage",
        Content::Ntfs => "ntfs",
        Content::ExFat => "exfat",
        Content::Fat => "fat",
        Content::Ext => "ext",
        Content::Xfs => "xfs",
        Content::F2fs => "f2fs",
        Content::Btrfs => "btrfs",
        Content::Cramfs => "cramfs",
        Content::Erofs => "erofs",
        Content::Squashfs => "squashfs",
        Content::Littlefs => "littlefs",
        Content::Amiga => "affs",
        Content::Luks => "luks",
        Content::BitLocker => "bitlocker",
        Content::Udf => "udf",
        Content::Iso9660 => "iso9660",
        _ => return None,
    };
    by_id(id)
}

/// True when the format is finished: browsing and reading data are proven at least on generated
/// images and, when the crate has a writer, so is every create, rename, remove and overwrite
/// cell. Anything less is read by the host's own driver where the host mounted the volume
/// (Y5 S5); the engine serves the formats that pass.
#[must_use]
pub fn is_finished(caps: &Capabilities) -> bool {
    use atlas_fs_core::capability::{Feature, Level};
    let proven = |feature: Feature, write: bool| {
        caps.level(feature, write)
            .is_some_and(|level| level >= Level::GeneratedImages)
    };
    if !proven(Feature::Browse, false) || !proven(Feature::ReadData, false) {
        return false;
    }
    !caps.can_write()
        || [
            Feature::Create,
            Feature::Rename,
            Feature::Remove,
            Feature::Overwrite,
        ]
        .into_iter()
        .all(|feature| match caps.level(feature, true) {
            // A write the format does not have (a read-only operation) is not a gap.
            Some(Level::NotApplicable) => true,
            level => level.is_some_and(|level| level >= Level::GeneratedImages),
        })
}

/// [`is_finished`] for what the probe found. A content nobody describes (ReFS, an unknown
/// format) is not finished.
#[must_use]
pub fn content_is_finished(content: Content) -> bool {
    for_content(content).is_some_and(is_finished)
}

/// The text of `docs/capabilities.md`.
#[must_use]
pub fn render_page() -> String {
    let mut out = String::from(
        "# What Disk Atlas can do with each format\n\n\
         Generated from the `CAPABILITIES` of every `atlas-*` crate (`atlas_fs_core::capability`); \
         do not edit by hand. To rewrite it after a change, run \
         `DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib capabilities`.\n\n\
         Each cell says how it is known, weakest first: **n/a** (the format has no such thing), \
         **not supported** (it has, and the crate does not do it), **partial**, **implemented** \
         (the code is there, no test or checker proves it), **generated images** (proven on images \
         this project generated, with the outside checker named), **real images** (proven on images \
         another system made or accepted by that system's own checker), **real devices**. A `-` is a \
         feature the description does not list for that side. Proofs are rows of \
         `.claude/docs/y4-progress/release.md` (`release:`) or test names (`test:`).\n\n",
    );
    out.push_str(&atlas_fs_core::capability::render_matrix(&all()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::writable::WRITERS;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    fn workspace() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn an_undescribed_content_is_not_finished() {
        assert!(!content_is_finished(Content::Unknown));
        assert!(!content_is_finished(Content::Empty));
        // Described but without a reader: not finished either.
        assert!(!content_is_finished(Content::Mfs));
    }

    #[test]
    fn finished_follows_the_cells_and_agrees_with_the_matrix() {
        for caps in all() {
            if is_finished(caps) {
                assert!(caps.can_read(), "{} is finished but cannot read", caps.id);
            }
        }
        // A planned format claims nothing.
        assert!(!is_finished(by_id("refs").expect("ReFS is listed")));
    }

    #[test]
    fn every_description_is_sound_and_ids_are_unique() {
        let mut seen = HashSet::new();
        for caps in all() {
            assert_eq!(
                atlas_fs_core::capability::validate(caps),
                Vec::<String>::new()
            );
            assert!(seen.insert(caps.id), "{} is described twice", caps.id);
        }
    }

    #[test]
    fn every_content_with_a_reader_has_a_description_that_reads() {
        // Content is non-exhaustive: a new variant is added here with its crate.
        let contents = [
            Content::Apfs,
            Content::HfsPlus,
            Content::Hfsx,
            Content::HfsWrapped,
            Content::Hfs,
            Content::Mfs,
            Content::CoreStorage,
            Content::Ntfs,
            Content::ExFat,
            Content::Fat,
            Content::Ext,
            Content::Xfs,
            Content::F2fs,
            Content::Btrfs,
            Content::Cramfs,
            Content::Erofs,
            Content::Squashfs,
            Content::Littlefs,
            Content::Amiga,
            Content::Luks,
            Content::BitLocker,
            Content::Udf,
            Content::Iso9660,
        ];
        for content in contents {
            let caps = for_content(content).unwrap_or_else(|| panic!("{content:?} has none"));
            if content != Content::Mfs {
                assert!(
                    caps.can_read(),
                    "{} is probed and described as unreadable",
                    caps.id
                );
            }
        }
    }

    #[test]
    fn the_writer_table_and_the_descriptions_agree() {
        for row in WRITERS {
            let caps = for_content(row.content).expect("a writer row without a description");
            assert!(
                caps.can_write(),
                "{} has a writer row (`{}`) and no write cells",
                caps.id,
                row.format
            );
        }
        for caps in all() {
            let writes_in_place = caps.kind == Kind::Filesystem
                && caps.can_write()
                && !matches!(caps.id, "squashfs" | "cramfs" | "erofs");
            if writes_in_place {
                assert!(
                    WRITERS
                        .iter()
                        .any(|row| for_content(row.content).map(|c| c.id) == Some(caps.id)),
                    "{} says it writes and has no WRITERS row",
                    caps.id
                );
            }
        }
    }

    fn rust_sources(dir: &Path, out: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path
                    .file_name()
                    .is_some_and(|n| n == "target" || n == ".git")
                {
                    continue;
                }
                rust_sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                out.push_str(&text);
            }
        }
    }

    #[test]
    fn every_proof_points_at_something_that_exists() {
        let release =
            std::fs::read_to_string(workspace().join(".claude/docs/y4-progress/release.md"))
                .expect("release.md");
        let rows: HashSet<&str> = release
            .lines()
            .filter(|l| l.starts_with("| "))
            .filter_map(|l| l.split('|').nth(1))
            .map(str::trim)
            .collect();
        let mut sources = String::new();
        rust_sources(&workspace().join("crates"), &mut sources);
        // The `atlas-*` crates the workspace depends on by path keep their own tests.
        let manifest = std::fs::read_to_string(workspace().join("Cargo.toml")).expect("Cargo.toml");
        // A release takes the crates from crates.io, with no paths: their tests cannot be looked
        // up there, so `test:` proofs are checked only where the crates are local.
        let mut local = false;
        for line in manifest.lines().filter(|l| l.starts_with("atlas-")) {
            if let Some(path) = line
                .split("path = \"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
            {
                local = true;
                rust_sources(Path::new(path), &mut sources);
            }
        }
        for caps in all() {
            for cell in caps.read.iter().chain(caps.write.iter()) {
                for proof in cell.proof.split("; ").filter(|p| !p.is_empty()) {
                    if let Some(row) = proof.strip_prefix("release:") {
                        assert!(rows.contains(row), "{}: no release.md row `{row}`", caps.id);
                    } else if let Some(path) = proof.strip_prefix("doc:") {
                        assert!(
                            workspace().join(path).exists(),
                            "{}: no file {path}",
                            caps.id
                        );
                    } else if let Some(name) = proof.strip_prefix("test:") {
                        assert!(
                            !local || sources.contains(&format!("fn {name}(")),
                            "{}: no test {name}",
                            caps.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_capability_page_is_current() {
        let path = workspace().join("docs/capabilities.md");
        atlas_fs_core::capability::sync_file(&path, &render_page()).unwrap();
    }
}
