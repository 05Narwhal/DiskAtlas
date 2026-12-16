# Y5 lane L progress

## A1 gap list for lane L (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- ext2, ext3 and ext4, write side, CrashSafety: partial (a torn write of the 1 KiB superblock on a one-group volume has no backup and cannot be repaired (as for the kernel))
- F2FS, write side, CrashSafety: partial (140 old cut images judged by fsck exit code only; the stricter gate ran on 27 images and the casefold cuts)

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- ext2, ext3 and ext4, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- XFS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- Btrfs, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- F2FS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)

**Tier 3 missing feature or limit**

- ext2, ext3 and ext4, read side, Acls: partial (POSIX ACLs are extended attributes, readable raw)
- ext2, ext3 and ext4, read side, Encryption: not supported (fscrypt folders are not opened)
- XFS, read side, Journal: not supported (mount() does not replay the log; a volume that was not unmounted cleanly may show the state before its last changes)
- XFS, read side, Xattrs: not supported (extended attributes are not read by the read-only mount)
- XFS, read side, Encryption: not supported
- Btrfs, read side, Snapshots: partial (subvolumes and snapshots are folders of the default subvolume; no snapshot list or read-only view)
- Btrfs, read side, Xattrs: not supported (reading extended attributes)
- Btrfs, read side, MultiDevice: not supported (one device only; RAID0, RAID5, RAID6, RAID10 profiles)
- Btrfs, read side, Journal: not supported (log tree replay: a volume not unmounted cleanly may show the state before its last changes)
- Btrfs, read side, Encryption: not supported
- F2FS, read side, Encryption: not supported (encrypted files do not open; names list as base64)
- F2FS, write side, MultiDevice: not supported (several devices stay read-only)


## From A2 (2026-12-15): replay and detect, read from the refusal sites

- unverified: XFS refuses a log with changes only Linux can replay (`atlas-xfs write/log.rs:262`) and replays its own log on mount (`write/mount.rs:117`); no test shows a dirty volume refused; the read side does not replay (cell above) -> L3
- unverified: Btrfs refuses a non-zero log root on commit (`atlas-btrfs write/commit.rs:84`); no test found -> L2
- unverified: ext refuses at `mount_write.rs:83` (test `writable.rs:999`); F2FS at `write/engine.rs:175` (test `writable.rs:1031`)

## From A4 (2026-12-15): the P5 additions (unit L6)

fs-core has new defaulted `FileSystem` methods (`link_count`, `volume_uuid`, `health`, `capabilities`) and the rule that a state that forbids writing is `Error::ReadOnly`. Your part is unit L6 (row in the plan).

- missing: `capabilities()`, `volume_uuid()`, `link_count()` (lift the inherent method of xfs, btrfs, f2fs) and `health()` for ext, Btrfs, XFS and F2FS -> L6
- missing: Btrfs (`write/commit.rs:84`) and F2FS (`write/engine.rs:175`) refuse a not-clean volume with `Unsupported`; the rule says `ReadOnly` -> L6

## L1 (2026-12-16): ext2, ext3 and ext4

Crate commits (`atlas-ext`, branch `y5-l`, fast-forwarded into `main`; `atlas-fs-core` got `JournalState::Partial`, also on `main`):

- **ACLs**: `system.posix_acl_*` is read in the form Linux hands to programs (version 2), byte for byte what `getfattr` shows (fixture `acl1.zst`, made by the kernel; test `acls_the_kernel_wrote_read_as_getfattr_shows_them`), and accepted in either form on write, stored compactly in ext's own (test `an_acl_in_the_form_programs_see_is_kept_in_ours_and_read_back_in_theirs`); entries are checked as Linux checks them. **Behaviour change** (CHANGELOG): `read_xattr` no longer returns ext's on-disk form. Kernel and `e2fsck` read what we write (`getfacl`).
- **ACL and xattr preservation on copy**: the app's copy inside an ext volume keeps mode, owner, `user.*` attributes and the ACL (test `copy_within_an_ext_volume_keeps_mode_owner_and_attributes`, run on the app after the change).
- **JBD2**: pending fast commits are reported (`JournalState::Partial`; fixture `fc1.zst` and `fc-crash`/`fc-clean` images measured against a kernel: a volume copied while mounted is reported, a cleanly unmounted one is not; test `pending_fast_commits_are_reported_and_refused_for_writing`); a journal damaged inside a committed transaction, the newest included, is refused for writing (`ReadOnly`) and left untouched, a torn last commit is recovered as before (test `a_damaged_committed_transaction_is_refused_for_writing`; `write_check` refuses any journal the writer cannot continue).
- **Modern features**, measured against the kernel's tools (6.18, e2fsprogs 1.47.4): `metadata_csum_seed` (after `tune2fs -U random`) and `large_dir` (a folder of 80 000 entries, two indirect index levels) take 2 000 creates (and removals) with `e2fsck -fn` clean; `orphan_file` was already covered (README).
- **Stale prose**: the crate doc (`src/lib.rs`), the README's first line and the package description said "read-only, nothing is ever written"; it now says the crate writes. The README's "no public write API" was already gone.
- **Gates**: fmt, clippy `-D warnings` all targets and `--lib`, 124 tests pass (`--all-features`). Fuzz 600 s each, no finding (`X:\disk-atlas-testing\y5-l\ext\fuzz2.out`): `mount` 16 499 runs, `journal` 25 340, `ext_write` 20 233. Capability page: the ext Journal and ACLs rows and the gap-list line are regenerated and committed; the other crates' regenerated rows are left for their lanes (a full regeneration here fails `every_proof_points_at_something_that_exists` until lane A's SquashFS tests are merged).

- **The Btrfs audit A1 carried (settled here)**: the read side already reads extended attributes and POSIX ACLs (`xattr_list`, `xattr_value`), and the writer sets them (version 2 form, validated): the matrix said "not supported" and "not applicable", which was wrong. In `atlas-btrfs` `main` the Xattrs and Acls cells are now `implemented` with `test:` proofs (clippy and the two tests pass); the page rows are regenerated here. Snapshots (folders of the default subvolume only) and multi-device (one device only) were confirmed as real gaps and are listed below.
- **The ACL form across lane L**: ext now hands out the version 2 form; Btrfs stores and accepts it (an ext to Btrfs copy keeps the ACL); the F2FS writer (`write/xattr.rs:37`) and the XFS writer (`write/mount.rs:396`) refuse `system.posix_acl_*`, so an ext to F2FS or ext to XFS copy drops the ACL (the app logs the attribute, the copy goes on, nothing wrong is written).
- The ext limits that stay by the kernel's own rule: a torn 1 KiB primary superblock on a one-group volume has no backup (`CrashSafety` stays partial); the real-device cells are hand-checks.

**Open.**

- missing: Btrfs snapshots: a list, a read-only view, restore, create and delete (today a snapshot is a folder of the default subvolume) -> L2
- missing: Btrfs multi-device (assembling the devices; RAID0, RAID1, RAID10, RAID1C3, RAID1C4 read; RAID5 and RAID6 read with a missing device) -> L2
- unverified: Btrfs extended attributes and ACLs are proven on images our own writer made, not on a kernel-made image that carries them -> L2
- missing: ext writer: values kept in inodes of their own (ea_inode) are refused, as are fscrypt, an external journal and a journal with the fast-commit feature -> L5
- missing: ext fast-commit replay (pending fast commits are reported as JournalState::Partial, not applied) -> L5
- missing: ext repair inside a confirmed write (A1 Tier 2, RepairInWrite), after M1's contract in atlas-fs-core -> L5
- missing: ext capabilities(), volume_uuid(), link_count() and health() on the FileSystem trait -> L6
- missing: F2FS reads an ACL as stored (not the version 2 form) and its writer refuses ACLs; target: read version 2, accept either form -> L4
- missing: XFS writer refuses extended attributes and ACLs, and the read mount reads no attributes -> L3

NEXT: L2
MODEL: sonnet   ADVISOR: opus   EFFORT: high
