# Y6 scope study: the P3 filesystems (A5, 2026-12-15)

> **Order changed (Julian, 2026-12-23):** no new filesystem is in Y6. ZFS reading comes after T2. This study stays as the source for that phase.

Study only; nothing is built. Julian's P3 ("new filesystems: evaluate before building") asked for ZFS, ReFS, UFS/UFS2, bcachefs, NILFS2, JFS, BeFS and HAMMER2 to be sized and ordered before any is started. The order is Julian's to pick (one question at the end).

## How this was made, and how far to trust it

- Written from the lead's knowledge of the public documents named per format, **not** from fetching them today. Document names and licences are the ones to check first when a format is picked; sizes are estimates in "engineer-weeks" of one careful engineer (read-only step; the writer is a second figure) and carry a wide margin.
- **Test oracles were checked in WSL on 2026-12-15** (`wsl -e sh -c 'command -v ...'`, kernel `6.18.58.1-microsoft-standard-WSL2`): none of `zpool`, `zdb`, `mkfs.ufs`, `newfs`, `fsck_ffs`, `mkfs.bcachefs`, `mkfs.nilfs2`, `nilfs-tune`, `mkfs.jfs`, `jfs_fsck`, `mkfs.hammer2` is installed, and `/proc/filesystems` lists none of ZFS, NILFS2, JFS, UFS, bcachefs, BeFS, HAMMER2 or ReFS. "Oracle" below means what could be installed (apt package in the WSL distribution, a user-space build, a FreeBSD or DragonFly VM) and was **not** tried. Installing a package is a system change on Julian's PC; the unit that builds a format asks first.
- Clean room as in Y4: specifications, documentation and tool output only; never the kernel, the native tools, OpenZFS, libyal and the like. For each format "sources" lists what is allowed under that rule. A BSD-licensed C header is documentation of a layout, but the rule says read specifications, so a header is used only where no prose document exists and the lead approves it in the brief.
- Licence of each new crate follows `docs/atlas-crates-licences.md`: the large general-purpose engines (ZFS, ReFS, bcachefs, UFS) `MPL-2.0`; the small ones (NILFS2, JFS, BeFS) `MIT OR Apache-2.0` only if the crate stays small, otherwise `MPL-2.0` (Julian's wording: "small or embedded"). Each is an `atlas-*` crate (rule 10) on `atlas-fs-core`, with `capabilities()`, `health()`, `volume_uuid()` and `link_count()` from A4 from the first commit.

## Summary table

| Format | Public specification | Read-only step | Writer | Oracle in WSL | Practical value | Fit with what exists |
|---|---|---|---|---|---|---|
| ZFS | Old Sun on-disk spec (2006, v1 pools) plus OpenZFS documentation and feature-flag list; the rest is in code | 8 to 12 weeks for one single-disk or mirror pool, no RAID-Z first | very large; not recommended | `zfs-utils` (apt), `zdb`, `zpool import -d` on a file; not installed | very high (TrueNAS, Proxmox, FreeBSD, Linux root pools, external backup disks) | V3 does pool discovery; a dataset browser sits on it |
| ReFS | **None public** | not startable clean-room | none | none outside Windows (`chkdsk`, admin runner) | high on Windows 11 Dev Drive and Server | Windows reads it natively; the gap is non-Windows hosts and images |
| UFS/UFS2 | Good: the FreeBSD handbook and architecture book, McKusick's papers and book, on-disk headers documented in the man pages | 3 to 4 weeks | 3 to 4 weeks more (Y4-style) | `fsck_ffs`, `newfs` via `freebsd`-userland packages or a VM; Linux kernel can mount UFS read-only (`ufs` module, not present in this WSL kernel) | medium (FreeBSD, NetBSD, OpenBSD disks, old Solaris and macOS) | fits the FFS family; BSD disklabel partition map needed |
| bcachefs | Principles-of-operation document and the on-disk format description in the project's docs, incomplete | 8 to 10 weeks | very large | `bcachefs-tools` (not in distro repos on every release); kernel removal from mainline makes a stable target uncertain | low to medium, and shrinking | high risk: moving format and an unsettled upstream |
| NILFS2 | Kernel documentation and the original paper describe the layout well | 2 to 3 weeks | 4 to 5 (log-structured, checkpoints, GC) | `nilfs-utils` (apt: `nilfs-tools`) and a kernel module in the WSL kernel (not enabled) | low (a niche flash filesystem) | none |
| JFS | IBM's "JFS Overview" and the JFS layout paper are public | 3 weeks | 4 to 5 | `jfsutils` (apt) | low (old Linux and OS/2 disks, some NAS firmware) | none |
| BeFS | Excellent: Dominic Giampaolo's *Practical File System Design* is a complete, freely available layout book | 2 to 3 weeks | 3 to 4 | none (Haiku images with Haiku's tools; no Linux oracle) | low in volume, high in affection (Haiku, BeOS) | none |
| HAMMER2 | DragonFly BSD documentation and design notes; layout in a BSD-licensed header | 6 to 8 weeks | very large | `hammer2` tools (DragonFly only, VM) | low | none |

## Per format

### ZFS (OpenZFS)
- **What it is.** Copy-on-write pool of vdevs (disks, mirrors, RAID-Z), a Merkle tree of block pointers (checksummed, compressed, optionally encrypted), datasets and snapshots as object sets in the DSL, with feature flags that gate what a reader may open.
- **Sources (clean room).** The Sun ZFS On-Disk Specification (2006) for the label, uberblock, block pointer, DMU object, ZAP and DSL layout; OpenZFS's published feature-flag documentation and manual pages (`zpool-features`) for what each feature changes; `zdb` *output* as a test oracle only.
- **Size.** First read-only step: vdev labels and the uberblock choice, block pointers with the checksum and compression family (lz4, zstd, gzip; fletcher4 and sha256), the MOS and the dataset tree, ZAP (micro and fat), dnodes and block trees, a single-vdev or mirror pool, one dataset read-only, named snapshots read-only. Excluded from step one: RAID-Z, native encryption, dedup, special and log devices, L2ARC. A format that gates on feature flags needs an honest refusal list: a pool with an unknown "read-incompatible" feature is refused with its name.
- **Risks.** Feature churn (the 2006 spec is old: new block pointer fields, embedded data, large blocks, large dnodes); RAID-Z geometry is the hard part of step two; the writer (a transaction-group commit with an intent log) is a project of its own and the data-safety bar of Y4 is hard to meet; recommend **never writing ZFS** in Y6.
- **Oracle.** `zpool create` on a file vdev, `zfs snapshot`, then `zdb -dddd` and `zpool import -d` for the tree; needs the `zfs-utils` packages in WSL (not installed; the WSL kernel has no ZFS module, so only `zdb` and `zpool import -d` against files work, which is enough for read-only).
- **Value.** The highest of the eight. Julian already plans ZFS pool discovery in V3: the dataset reader is the natural consumer, so ZFS gets its value only if the V lane's discovery lands first.
- **First step.** Open a file-backed single-vdev pool, list datasets and snapshots, walk one dataset, read a file, show the `health()` verdict (a pool with an unclean uberblock chain or unknown features: refused). Hash every file against `zdb`'s listing.

### ReFS
- **Public specification: none.** Microsoft publishes no on-disk format. Everything known comes from reverse-engineering projects (libyal's `libfsrefs` and notes, forensic papers) which the clean-room rule forbids reading. The three paths are: (a) give up on a native ReFS reader and say so in the capability matrix as *not supported, no public specification*; (b) wait for Microsoft to publish; (c) Julian waives the rule for this one format (his decision, not the lead's).
- **Practical value.** High on the Windows side, but Windows reads ReFS itself (the OS-driver fallback of lane S already covers an attached ReFS volume as a host path). What native support would add is images and non-Windows hosts: smaller.
- **Recommendation.** Not in the order. Record as blocked; ask only if Julian wants the clean-room rule waived.

### UFS and UFS2 (FreeBSD, NetBSD, OpenBSD, old Solaris and macOS)
- **What it is.** The Berkeley fast filesystem: cylinder groups with inode tables and bitmaps, 32-bit (UFS1) or 64-bit (UFS2) block pointers, direct and indirect blocks, soft updates or a journal (SU+J) on FreeBSD, extended attributes in UFS2. Endianness and several variants (UFS1 old and new, Solaris UFS, Sun "ufs" with logging, NeXT) make the probe the hardest part.
- **Sources.** FreeBSD *Architecture Handbook* (filesystem chapters), McKusick and Neville-Neil, *The Design and Implementation of the FreeBSD Operating System*, McKusick's soft-updates papers, `fs(5)` and `dir(5)` man pages. The BSD licence of the C headers makes a header a legitimate layout document if the lead approves.
- **Size.** Read-only for FreeBSD UFS2 and UFS1: probe (superblock at 65536, 8192, 0 and 262144 with magic `0x19540119` / `0x011954`), cylinder-group walk, inodes, directories, symlinks, xattrs. Another week for big-endian variants. The writer is a Y4-style job (bitmaps, inodes, block allocation) and soft-updates ordering must be respected by a driver that does not use it: a volume with an unfinished soft-updates journal is refused (`health()` `UnreplayedJournal`), which matches the Y5 replay-and-detect rule.
- **Oracle.** `fsck_ffs`/`newfs` from a FreeBSD VM or `freebsd-tools`-style userland ports; Linux's `ufs` driver (read-only, off by default) is not in the WSL kernel. A FreeBSD image produced in a VM and checked with `fsck_ffs -n` is the realistic route.
- **Value.** Medium. People with FreeBSD, NetBSD and OpenBSD disks and old Mac OS X/Solaris media.
- **First step.** Read-only UFS2, little-endian, FreeBSD image, after the partition map (BSD disklabel; check the existing `partition` module before writing it) is confirmed.

### bcachefs
- **What it is.** A copy-on-write B-tree filesystem with multi-device tiering, checksums, compression, encryption and snapshots.
- **Sources.** The project's *Principles of Operation* and format notes; the code is the real specification. The on-disk format has changed through several incompatible versions and the upstream's relationship with the kernel project changed (it was removed from the mainline tree in 2025 and is distributed out of tree), so a stable target is hard to name.
- **Size.** 8 to 10 weeks for read-only (superblock with its member and field list, the B-tree node format with its bkey packing, extents, inodes, dirents, xattrs, snapshots, multi-device) with a high chance of rework when the format moves.
- **Oracle.** `bcachefs-tools` (`bcachefs format`, `bcachefs fsck`) built or packaged; not installed, kernel module absent.
- **Value.** Low to medium and uncertain. Recommend: **last, and only after a format-stability statement**.

### NILFS2
- **What it is.** A log-structured filesystem with continuous checkpoints; superblock pair, segments with summary blocks, a DAT (disk address translation) file, inode file, checkpoint file and segment usage file.
- **Sources.** The kernel documentation page, the NILFS paper (Konishi et al.) and the `nilfs2_ondisk` description in the kernel's *documentation* (not the source).
- **Size.** Read-only 2 to 3 weeks (locating the newest valid checkpoint by scanning segments, DAT translation, B-tree maps for inode and checkpoint files, directories, regular files). A writer is a log-structured design with garbage collection: 4 to 5 weeks more and not recommended.
- **Oracle.** `nilfs-tools` (`mkfs.nilfs2`, `lscp`, `dumpseg`) via apt; kernel module absent from WSL, so the oracle compares `dumpseg` output and file contents only.
- **Value.** Low. Interesting property: every checkpoint is a snapshot, a natural fit for the existing snapshot UI.
- **First step.** Newest-checkpoint read-only, plus listing checkpoints as read-only snapshots.

### JFS
- **What it is.** IBM's journaled filesystem: aggregate with allocation groups, inode map and block map as B+-tree-like structures, extent-based inodes, an inline log, directory B+trees (`dtree`).
- **Sources.** IBM's *JFS Overview* (developerWorks article) and the JFS layout paper; kernel docs mention only the mount options.
- **Size.** Read-only 3 weeks; log replay (the replay-and-detect rule: a volume with an unreplayed log is refused for writing, not replayed by us in step one). Writer 4 to 5 weeks.
- **Oracle.** `jfsutils` via apt (`mkfs.jfs`, `jfs_fsck`, `jfs_debugfs`); kernel module absent in WSL (the oracle is `jfs_debugfs` and `jfs_fsck -n`).
- **Value.** Low and falling (JFS has had little development for years).

### BeFS (BeOS, Haiku)
- **What it is.** A 64-bit journaled filesystem with attributes and indexes (queries as a filesystem feature); small-data attributes live in the inode, big ones in a hidden directory.
- **Sources.** *Practical File System Design* (Giampaolo, 1999): a full layout book. Haiku's documentation for post-book changes.
- **Size.** Read-only 2 to 3 weeks; writer 3 to 4 (journal, bitmap, B+trees for directories and indexes).
- **Oracle.** None on Linux. Haiku images with Haiku's own `checkfs` run in a VM; no WSL path.
- **Value.** Low in volume, but the book makes it the cheapest *clean-room-perfect* format to add. Attribute and index support matches the app's xattr view.

### HAMMER2 (DragonFly BSD)
- **What it is.** A copy-on-write, block-checksummed filesystem with compression, dedup, snapshots and clusters; volume header with four copies, freemap, blockrefs, inodes and directory entries as B-tree-like trees of blockrefs.
- **Sources.** DragonFly's *HAMMER2* design document and man pages; the layout is also in a BSD header (see the clean-room note).
- **Size.** 6 to 8 weeks read-only; the writer is very large.
- **Oracle.** `hammer2(8)` from DragonFly in a VM only.
- **Value.** Low.

## Recommended order

Ranked by practical value per week at the Y5 data-safety bar, and by whether an oracle can run in the lane's environment:

1. **ZFS read-only** (after V3 pool discovery is on `dev`). Highest value; the oracle (`zdb`, `zpool import -d` on files) can be installed in WSL; the sources (the Sun specification plus OpenZFS feature-flag documentation) are public. Single-vdev and mirror pools only, no RAID-Z, no encryption in step one.
2. **UFS/UFS2 read-only, then its writer.** Fits the FFS family the team already knows; the practical audience (FreeBSD, NetBSD, OpenBSD) is real; the oracle needs a FreeBSD VM, a cost to approve.
3. **BeFS and NILFS2 read-only** (one lane, each about 2 to 3 weeks): small, well documented, cheap. BeFS first because the book is a complete specification.
4. **JFS read-only.** Documented, an apt oracle, low value.
5. **HAMMER2 read-only.** Moderate documentation, oracle only in a DragonFly VM.
6. **bcachefs.** Only after upstream states the on-disk format is stable.
7. **ReFS.** Blocked: no public specification. Not on the list unless Julian waives the clean-room rule for it.

None of these gets a writer in Y6 except UFS (a writer follows its read-only step) and, possibly later, the small ones (BeFS, NILFS2, JFS) under the same release bar as Y4: our check, the outside checker, crash cuts, 10 minutes of fuzz, read back. **ZFS, bcachefs, ReFS and HAMMER2 are never written.**

## What a first read-only step looks like, common to all

1. `atlas-<name>` crate on `atlas-fs-core` with `probe`, `mount_read_only`, `health()` (a dirty or unreplayed volume reported), `volume_uuid()`, `capabilities()`; cells *not supported* for every feature the step does not read.
2. Every length, offset and count validated (rule 2); a fuzz target and seeds from the first commit; 10 minutes of fuzz at the end.
3. A generated-image corpus under `X:\disk-atlas-testing\y6-<lane>\` made by the native tool and read back with the oracle: tree, metadata and hashes compared (A2's `tools/y5/diff-check.sh` gets a row).
4. A row in `docs/capabilities.md`, the README table, and the probe table of `fs/probe.rs`, in the same commit.

## Question to Julian (the order)

Which P3 filesystem does Y6 start with? The lead recommends ZFS read-only (single-vdev and mirror pools, after V3's discovery), then UFS/UFS2, then BeFS and NILFS2; ReFS stays blocked on the missing public specification unless you waive the clean-room rule for it.

**Julian's answer (ask e1215183632499, 2026-12-15): ZFS read-only first.** Y6 starts with the ZFS read-only step above (single-vdev and mirror pools, after V3's pool discovery is on `dev`); the rest of the order stays the lead's recommendation until he says otherwise.
