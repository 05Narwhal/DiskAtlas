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

### Open (L1)

- **Btrfs depth, owner L2**: ACL and xattr preservation (Btrfs read `Xattrs` cell says not supported), snapshots (browse, restore) and multi-device: not audited yet (A1's carried item).
- ext writer refusals that remain, by design: values kept in inodes of their own (`ea_inode`), fscrypt, an external journal, a journal with the fast-commit feature (refused for writing); fast-commit replay is not built (reported). Owner L5 if Julian wants them built.
- ext `RepairInWrite` (A1 Tier 2) is not built; it follows M1's contract in `atlas-fs-core` (`repair`). Owner L5.
- ext `CrashSafety` stays *partial*: a torn 1 KiB primary superblock on a one-group volume (the kernel has the same exposure).
- The `RealDevices` cells of ext stay hand-checks.
- ext `link_count`, `volume_uuid`, `health`, `capabilities` on the trait: L6.
- **ACL form across lane L (target shape, owners L2, L3, L4)**: every lane-L reader gives out the version 2 form and every lane-L writer accepts it. Checked in the sources after the ext change: Btrfs stores version 2 and validates the value (an ext→Btrfs copy now works); the F2FS writer (`write/xattr.rs:37`) and the XFS writer (`write/mount.rs:396`) refuse `system.posix_acl_*` with `Unsupported`, so an ext→F2FS or ext→XFS copy loses the ACL (the app logs the failed attribute and the copy goes on) but nothing wrong is written; F2FS reads its ACL as stored (own form, not version 2) and the XFS read mount reads no attributes. Owners: L4 (F2FS: read as version 2, accept either form), L3 (XFS: attributes and ACLs).
- **Resolved after the rebase on dev (both capability tests pass there)**; they had failed on the branch before it: `the_capability_page_is_current` (the page is regenerated for the ext rows only; the rest is lane A's and N's to regenerate) and `every_proof_points_at_something_that_exists` (lane A's SquashFS and cramfs `a_rebuilt_*_that_reads_back_wrong_*` tests are not in this branch). Fix: after the merge into `dev`, run `DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib the_capability_page`; lane A owns `docs/capabilities.md`.

NEXT: L2
MODEL: sonnet   ADVISOR: opus   EFFORT: high
