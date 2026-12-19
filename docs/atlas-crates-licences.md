# Licences of the atlas-* crates

Decided 2026-12-14. Every crate is by Julian A. Loy, so the licence of a crate is his to set. Versions up to and
including 26.1.0-a were published under other licences (MIT OR Apache-2.0, or GPL-3.0-or-later for 26.1.0-a) and keep
them; the licences below start with 26.1.1-a.

Two tiers:

- **MIT OR Apache-2.0**: the foundation and the small crates. Anyone can depend on them, which is what makes them
  spread. A crate that every other crate builds on has to be permissive, or nobody else can implement its traits.
- **MPL-2.0**: the large filesystem engines and the Apple image formats. Free to use in any project, closed source
  included, but a change to one of these files has to be published under the MPL. That keeps a closed fork of the engine
  from existing without making the crates unusable for companies the way the GPL does. Each source file carries the MPL
  notice under its SPDX line.

The app (`disk-atlas`, `disk-atlas-lib` and the other crates in this repository) stays `GPL-3.0-or-later`.

Rule for a new crate: **plumbing, disk images, encryption and the small or embedded filesystems (even when they write):
`MIT OR Apache-2.0`. A large general-purpose filesystem engine, the optical stack, or a crate built on one of those:
`MPL-2.0`.** A permissive crate may depend on an MPL crate; nothing in the tree may depend on a GPL crate.

| Licence | Crates |
|---|---|
| `MIT OR Apache-2.0` | atlas-fs-core, atlas-partition, atlas-casefold, atlas-dsstore, atlas-picker, atlas-archive, atlas-dc42, atlas-vdi, atlas-vhd, atlas-vmdk, atlas-qcow2, atlas-luks, atlas-bitlocker, atlas-veracrypt, atlas-corestorage, atlas-ldm, atlas-spaces, atlas-squashfs, atlas-cramfs, atlas-littlefs, atlas-affs |
| `MPL-2.0` | atlas-apfs, atlas-ntfs, atlas-hfs, atlas-hfsplus, atlas-btrfs, atlas-xfs, atlas-ext, atlas-f2fs, atlas-fat, atlas-exfat, atlas-iso9660, atlas-udf, atlas-optical, atlas-dmg, atlas-sparsebundle |

Files: an MIT/Apache crate has `LICENSE-MIT` and `LICENSE-APACHE`; an MPL crate has `LICENSE` (the MPL 2.0 text). The
first lines of every source file are `// SPDX-License-Identifier: <licence>`, then the copyright line, then (MPL crates)
the two-line MPL notice.
