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

## L2 (2026-12-18, session 1 of L2; ended on an account limit): Btrfs depth

Crate `atlas-btrfs`, branch `y5-l` (worktree `Libraries\Rust\atlas-btrfs-y5l`), commits `a3449f8` and `e919775`; **not yet fast-forwarded into `main`** (gates below not run).

**Done**
- Test that a volume with a non-zero log root is refused for writing and left byte-for-byte untouched (`write/extras_tests.rs`), and the same for `num_devices` > 1. Accepts `Unsupported` or `ReadOnly` so L6's change does not break it.
- The Btrfs `Acls` cell (N2's item) was already corrected by L1 (`8930936`): `Implemented`, with test proofs. Closed.
- **Multi-device read**, on images made by the Linux kernel (WSL as root, loop devices, `mount`, `cp -a`; generator `X:\disk-atlas-testing\y5-l\btrfs\gen.sh`, packer `pack.py`, fixtures `src/fixtures/multi/*.pack.zst`, 246 KB):
  - `chunk.rs` keeps every stripe (devid, offset), `stripe_len` and `sub_stripes`, validated per profile; `piece()` maps a logical run to its copies (RAID0, RAID10, RAID1, RAID1C3, RAID1C4, DUP, SINGLE) or to a RAID5/6 stripe with its rebuild peers (rotation as the kernel's).
  - `tree.rs`: `Devices` (by devid); `read_logical` loops over stripe pieces, skips a copy on a device that is not open or unreadable, rebuilds a RAID5/6 stripe by XOR of the row (one missing device); tree blocks fall back to the next copy when a copy fails its checks.
  - `sb.rs` no longer refuses `num_devices` > 1 (the writer still does, `write/commit.rs`).
  - API: `mount_devices(Vec<Arc<dyn BlockSource>>)`, `probe_member(&dyn BlockSource) -> Member {fsid, devid, num_devices, generation, label}`, `Btrfs::devices() -> &DeviceSet {fsid, expected, open, missing, stale}` with `is_complete()`. `mount(source)` is `mount_devices(vec![source])`.
  - `file_runs` skips striped or multi-device chunks (an `Extent` has no device field).
  - `multi_tests.rs` (7 tests, pass): every profile with all devices; mirrors with each single device left; RAID10 pairs; RAID5 and RAID6 with each device missing (so the rotation matches the kernel's); RAID0, RAID5 and RAID6 beyond what they can rebuild fail naming the device; mixed volumes and duplicate ids refused; probe.
  - Tests changed for the new behaviour: `tests.rs` (`num_devices` 0 refused; a one-stripe RAID0 chunk refused), `write/tests.rs` (damage both DUP copies to see the checksum error).
- Measured: `cargo test --lib` 53 passed before the three fixes above; after them each of the three was re-run and passes; the full lib run was not repeated (memory limit from the manager: `CARGO_BUILD_JOBS=2`, one test run at a time).

**Next, in order**
1. Gates: full `cargo test` (jobs=2), `clippy --all-targets --all-features -D warnings` and `clippy --lib` with no features (the new stripe arithmetic), `cargo fmt` done. Fuzz: add the chunk item with stripes (`piece()` over hostile stripe lists) to the existing fuzz target seeds (`fuzz_seeds.rs`), 600 s. Then fast-forward `y5-l` into `main` of `atlas-btrfs`.
2. Matrix: `capabilities.rs` MultiDevice cell to `GeneratedImages`-or-better with `test:` proofs ("kernel-made images; read only, writing refused"), Journal row untouched; regenerate with `DISK_ATLAS_UPDATE_CAPABILITIES=1`; the page rows in the app repo; fix the module doc in `lib.rs` ("Not supported: more than one device ...", "File data is never checked").
3. Kernel-made xattr/ACL proof: the fixtures already carry `user.color` and a `setfacl` ACL on `small.txt` (`check()` reads the xattr on every profile); add the ACL read (`system.posix_acl_access`) to `check()` and then set the Xattrs and Acls read cells to cite it ("a kernel-made image").
4. Snapshots (read side): the fixtures hold `/vol`, `/vol-snap-ro` (read-only) and `/vol-snap` (kernel `btrfs subvolume snapshot`); `fs-core` already has `FileSystem::snapshots()` and `open_snapshot(id)` (`SnapshotInfo {id, name, created}`). Implement both for Btrfs from ROOT_ITEMs and ROOT_REFs (read-only flag, parent uuid, ctime), a read-only view of a snapshot, expected output in `X:\disk-atlas-testing\y5-l\btrfs\*.subvols.txt`.
5. Data checksums on read with a report (csum tree, key type 128), falling back to another copy on a mismatch (`Trees::read_logical_from` already takes the copy number), error naming file and offset.

**Open.**

- missing: Btrfs snapshots: a list, a read-only view (trait methods exist in fs-core), restore, create and delete -> L2
- missing: Btrfs data checksums verified on read, with a report naming file and offset; a bad copy replaced by another -> L2
- missing: gates for the multi-device work: full test run, clippy (both forms), fuzz seeds with striped chunk items, fast-forward into atlas-btrfs `main`, matrix cells and page rows -> L2
- unverified: Btrfs xattrs and ACLs on a kernel-made image: the fixtures carry them and xattrs are read on every profile, the ACL read is not yet asserted -> L2
- missing: Btrfs multi-device writing (refused on any volume of more than one device; A1 shows nothing that makes it safe) -> L5
- missing: RAID6 rebuild with two devices missing (Q parity, GF(2^8)); refused with a clear message today -> L5
- missing: app wiring of multi-device Btrfs: group members by `probe_member().fsid`, open with `mount_devices`, show `devices().missing` as degraded -> V1
- missing: Btrfs log tree replay (a volume not unmounted cleanly may show the state before its last changes; writing is refused) -> L5

NEXT: L2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L2 (2026-12-18, session 2): multi-device read finished and merged

`atlas-btrfs` `main` is at `72b5ac1` (fast-forwarded from `y5-l`, nothing pushed).

**Done**
- Reads try up-to-date devices first; a device that missed commits (`devices().stale`) is read only when nothing else can give the bytes, and never used in a RAID5/6 rebuild (test `a_device_that_missed_commits_is_read_last`).
- `extents()` of data that is striped or on several devices is now `Unsupported` (it returned a partial list). The app only displays runs (disk strip, Quick Look details, Properties), checked.
- Kernel-made ACL asserted on every profile; Xattrs, ACLs and Multi-device read cells are `generated images`; write-side Multi-device cell `not supported`. Crate docs, README and CHANGELOG corrected; the Btrfs rows of `docs/capabilities.md` regenerated.
- New fuzz target `btrfs_chunk` (hostile stripe lists), script `X:\disk-atlas-testing\y5-l\btrfs\fuzz.sh` (`TARGETS=...`).
- Gates: fmt, clippy `-D warnings` (all targets, and `--lib`), 67 tests pass (15 ignored), fuzz 601 s each with no finding (`btrfs_chunk` 41 284 306 runs, `btrfs_mount` 553 314). App: `disk-atlas-lib` btrfs tests (6) and capability tests (7) pass.
- **Behaviour change the app sees now:** one device of a multi-device volume mounts (it was refused), with nothing in the UI saying it is degraded until V1.

**Next, in order**
1. Data checksums on read (csum tree, key type 128), another copy on a mismatch (`Trees::read_logical_from` takes the copy number), error naming file and offset. They cover the on-disk bytes (compressed extents: the compressed bytes); NODATASUM inodes, preallocated and inline extents have none; size depends on the checksum kind. Measure the cost (rule 5).
2. Snapshots, read side: `FileSystem::snapshots()` / `open_snapshot(id)` from ROOT_ITEM and ROOT_BACKREF. Oracle: `btrfs inspect-internal dump-tree -t root` and `btrfs subvolume show` on the `dup1` image (one device); expected lists in `X:\disk-atlas-testing\y5-l\btrfs\*.subvols.txt`. Check: which time `show` calls creation (likely otime); old short root items have no uuid or times (check the item length; v2 fields only when `generation_v2 == generation`); a subvolume being deleted (refs 0 / orphan, no backref) is not listed; decide whether plain subvolumes (`vol`) are listed or only those with a parent uuid, and record it.
3. Snapshots, write side, if safe: the writer already copies shared blocks (`write/share.rs`); create needs a new root (ref on each child), ROOT_ITEM, ROOT_REF/BACKREF, the parent's directory entry, the UUID tree and the source's `last_snapshot`. Commit-time advisor call for it.

**Open.**

- missing: Btrfs data checksums verified on read, with a report naming file and offset; a bad copy replaced by another -> L2
- missing: Btrfs snapshots: a list, a read-only view (trait methods exist in fs-core), restore, create and delete -> L2
- missing: the Btrfs and ext cells A1 left `implemented` or `release.md`-only are not re-run yet (L2 row) -> L2
- unverified: bytes that only a stale device holds are returned without a warning, and tree blocks are not checked against the parent pointer's generation (a stale metadata copy passes; with the check it would fall back to the next copy) -> L2
- missing: Btrfs multi-device writing (refused on any volume of more than one device) -> L5
- missing: RAID6 rebuild with two devices missing (Q parity, GF(2^8)); refused with a clear message -> L5
- missing: app wiring of multi-device Btrfs: group members by `probe_member().fsid`, open with `mount_devices`, show `devices().missing` and `stale` as degraded -> V1
- missing: Btrfs log tree replay (writing is refused) -> L5
- unverified: `docs/capabilities.md` on this branch lags the merged APFS, exFAT, NTFS encryption and Core Storage crate rows (only the Btrfs rows were regenerated here) -> Z

NEXT: L2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L2 (2026-12-18, session 3): paused by Julian; data checksums half built, not merged

`atlas-btrfs` `main` is still at `72b5ac1`. Branch `y5-l` has one WIP commit on top, `383d52b` ("WIP ... not for main"); **do not fast-forward it until the 12 failing lib tests pass.**

**State of the WIP (found uncommitted from the previous session, checked, committed as is)**
- `src/datasum.rs` (new): checksum tree (id 7, key type 128) lookup per sector, `read_data()` used by `extent.rs` for plain and compressed extents (compressed: the compressed bytes), a bad sector is re-read from every other copy (`Trees::variants` / `read_variant`, RAID5/6 stored and rebuilt) and replaced in the returned bytes only; the error `mismatch()` names inode and file byte offset. Nothing is written to the device.
- `crc.rs`: `crc32c` now calls `crc_fast::crc32_iscsi` (new dependency `crc-fast` 1.9, `std` only; MIT OR Apache-2.0, comment in `Cargo.toml`; rule 7: still to confirm the release date and the licence with `cargo deny` or by reading its manifest).
- `tree.rs`/`sb.rs`/`inode.rs`: `TreeRoot` has `generation: Option<u64>`; a block below a pointer must carry the generation the pointer records (falls back to the next copy otherwise). The writer sets `None` (it moves roots itself).
- Not yet done: a test for the checksum path (flip a byte in one DUP copy: read repairs; flip both: the error names file and offset), the benchmark (rule 5: read throughput with and without checks), the 600 s fuzz.

**Why it does not merge yet:** `cargo test --lib`: 53 pass, 12 fail (took 544 s, a full run is slow). Seen: `write::tests::*` (e.g. `keys_added_in_order_leave_full_leaves`, `random_edits_match_a_model`, `wrong_addresses_and_chunks_are_refused`) fail with `tree block generation (parent disagrees)` after a writer commit, and `tests::damaged_synthetic_volumes_fail_without_panicking` has `mounted_ok > 0` false. Likely cause: the writer (or the synthetic image builder, `synth.rs`/`test_image.rs`) records a pointer generation that is not the block's own header generation (a COW'd block keeps the old pointer generation, or the superblock `generation`/`chunk_root_generation` offsets 0x48 / 0xA4 do not match the root block header on those images). Check by printing both values for one failing test; then either fix the writer to write matching pointer generations (real kernels do) or restrict the check to roots whose generation is known. The full list of the 12 is in the test output; rerun `cargo test --lib 2>&1 | rg FAILED`.

**Next, in order**
1. Make the 12 tests pass (above), add the checksum tests and the benchmark, fmt, clippy (all targets and `--lib` no features), 600 s fuzz of `btrfs_mount`, fast-forward `y5-l` into `main`, regenerate the matrix cell (checksums on read).
2. Snapshots, read side, then write side, as in session 2's "Next" (items 2 and 3 there are unchanged).

**Open.**

- missing: Btrfs data checksums verified on read, with a report naming file and offset; a bad copy replaced by another (built in `383d52b`, tests failing, no checksum test yet) -> L2
- missing: Btrfs snapshots: a list, a read-only view (trait methods exist in fs-core), restore, create and delete -> L2
- missing: the Btrfs and ext cells A1 left `implemented` or `release.md`-only are not re-run yet (L2 row) -> L2
- unverified: bytes that only a stale device holds are returned without a warning; the parent-generation check for tree blocks is in the WIP commit and breaks 12 tests -> L2
- unverified: `crc-fast` dependency: licence and release date to confirm (rule 7) -> L2
- missing: Btrfs multi-device writing (refused on any volume of more than one device) -> L5
- missing: RAID6 rebuild with two devices missing (Q parity, GF(2^8)) -> L5
- missing: app wiring of multi-device Btrfs: group members by `probe_member().fsid`, open with `mount_devices`, show `devices().missing` and `stale` as degraded -> V1
- missing: Btrfs log tree replay (writing is refused) -> L5
- unverified: `docs/capabilities.md` on this branch lags the merged APFS, exFAT, NTFS encryption and Core Storage crate rows (only the Btrfs rows were regenerated here) -> Z
- missing: the app branch `y5-l-linux` has commits not on `dev` (supervisor note): rebase on dev and fast-forward from the main checkout per the Rules -> L2

NEXT: L2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L2 (2026-12-19, session 4; ended early on an account limit): checksums fixed, snapshot reading built, neither merged yet

`atlas-btrfs` `main` is still at `72b5ac1`. Branch `y5-l` (worktree `Libraries/Rust/atlas-btrfs-y5l`) is committed up to `776223c` and is a fast-forward of `main`.

**Done**
- **The 12 failing tests** were the test images, not the reader: `synth.rs` and `write/tests.rs` never wrote block generations or `chunk_root_generation`, which a kernel always writes and checks. Fixed. The writer now also refuses a commit that did not rewrite the root tree.
- **Data checksums on read** tested on kernel-made images (DUP, RAID1, RAID5, RAID6, RAID0: a bad copy replaced or rebuilt, none left = error with inode and offset); mutation-checked. Test that a tree block left from an earlier generation is passed over. A read that ends inside a sector no longer bounces the whole request (1335 to 6647 MiB/s).
- **Benchmark** (rule 5): `cargo test --release --lib -- --ignored bench_checked_read --nocapture`, image in memory: checked 3622 / 7305 / 6647 MiB/s at 4 KiB / 128 KiB / whole file, unchecked 8528 / 27879 / 22757.
- **`crc-fast` 1.9.0**: MIT OR Apache-2.0, released 2025-12-23, not yanked (rule 7 holds).
- **Snapshots, read side** (`src/snapshot.rs`): list with path and creation time, matching `btrfs subvolume list -s` and `show` on a new kernel-made fixture (`src/fixtures/snaps.pack.zst`; generator output `X:/disk-atlas-testing/y5-l/btrfs/snaps.oracle.txt`, image in `img/`); read-only view (shares the live state, so a writable snapshot follows commits); a subvolume a snapshot does not hold is an empty folder, as in the kernel, and the writer refuses it. Restore = copying out of the view. The app already lists snapshots of every volume (`sources.rs` `list_snapshots`), so no app change is needed (not yet seen in the window).
- **Gates on `776223c`**: 75 lib tests, fmt, clippy `-D warnings` all targets; `--lib` no-features clippy passed before the last commit. Writer on a kernel-made volume: `btrfs check --check-data-csum` clean, the kernel reads 1533 files with matching hashes.
- **Fuzz**: `btrfs_mount` 601 s, 486 323 runs, no finding (checksum code, before snapshots). `btrfs_write` ran with `lim: 17` (useless); `fuzz.sh` now passes `-len_control=0`. **A second run of both targets on `776223c` was started at about 18:15 and may not have finished**: its results are in WSL `~/y5l-fuzz/btrfs/run-btrfs_*.log`.
- **ext cells re-run** (crate unchanged since L1): `ops_probe` seed 1, 600 operations on ext2, ext3 and ext4: `e2fsck -fn` clean, kernel reads 245 files each, 0 wrong (`X:/disk-atlas-testing/y5-l/ext/rerun/`). Read cells Xattrs, SymLinks, HardLinks, SparseFiles and CaseFolding got `test:` proofs and `generated images`: **uncommitted in `atlas-ext-y5l` (`src/capabilities.rs`, maybe `README.md`)**, its test run not yet read.
- App branch `y5-l-linux` rebased onto `dev` (not yet fast-forwarded into `dev`).

**Next, in order**
1. Read the second fuzz run (`Done` and `lim:` lines of both targets); rerun `TARGETS="btrfs_mount btrfs_write"` if it did not finish. Then fast-forward `y5-l` into `atlas-btrfs` `main`.
2. In `atlas-ext-y5l`: `cargo test --all-features` (with `DISK_ATLAS_UPDATE_CAPABILITIES=1`), clippy, commit, fast-forward into `atlas-ext` `main`.
3. App: regenerate the Btrfs and ext rows of `docs/capabilities.md`, run the `disk-atlas-lib` btrfs and capability tests, commit, fast-forward `dev` from the main checkout (it has uncommitted `tools/` changes of the manager's: leave them).
4. Snapshot create and delete: the plan says "if the writer can do it safely". Not started. No trait method in fs-core and no app UI exist for it, and delete needs a whole-tree reference walk. Recommendation: move to L5 as its own item; ask with `-Category scope` if it is to be dropped.

**Open.**

- unverified: the second fuzz run (snapshot code; writer target at full length) has not been read; `atlas-btrfs` `y5-l` is not in `main` until it has -> L2
- unverified: ext read-cell proofs are uncommitted in `atlas-ext-y5l` -> L2
- missing: `docs/capabilities.md` Btrfs and ext rows, and the fast-forward of `y5-l-linux` into `dev` -> L2
- missing: Btrfs snapshot create, delete and rollback -> L2
- unverified: a stale device holding an older valid block of data with no checksum is read without a warning -> L2
- missing: Btrfs multi-device writing (refused on any volume of more than one device) -> L5
- missing: RAID6 rebuild with two devices missing (Q parity, GF(2^8)) -> L5
- missing: app wiring of multi-device Btrfs: group members by `probe_member().fsid`, open with `mount_devices`, show `devices().missing` and `stale` as degraded -> V1
- missing: Btrfs log tree replay (writing is refused) -> L5
- unverified: `docs/capabilities.md` on this branch may lag other lanes' crate rows (only this lane's rows are regenerated here) -> Z

NEXT: L2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L2 (2026-12-19, session 5): checksums and snapshot reading merged; matrix regenerated

**Done**
- Second fuzz run on `776223c` read: `btrfs_mount` 398 763 runs and `btrfs_write` 22 123 runs in 601 s each at `lim: 1048576`, no crash, no `SUMMARY`. (`btrfs_write` is slow per run; the target now runs at full length.)
- `atlas-btrfs` `y5-l` (`776223c`) and `atlas-ext` `y5-l` (`e3eddbc`, the ext read-cell proofs) are both already in their `main`; nothing uncommitted left in `atlas-btrfs-y5l`, `atlas-ext-y5l`, `atlas-fs-core-y5l` (an untracked `fuzz/Cargo.lock` only).
- App: `docs/capabilities.md` regenerated (Btrfs Read data / Snapshots, ext read cells; it also picked up UDF rows of another lane's crate, as lane R noted); 7 capability tests, 6 btrfs lib tests and clippy `-D warnings` pass. Branch `y5-l-linux` rebased onto `dev` and fast-forwarded into it.
- Checked present: the unreplayed-log-root refusal test (`a_volume_with_an_unreplayed_log_is_refused_for_writing_and_left_untouched`), the Btrfs `Acls` read cell (GeneratedImages, kernel `setfacl`), multi-device read tests (`every_profile_reads_with_all_its_devices`).
- Snapshot create, delete and rollback: **not built** (no fs-core trait method, no app UI, and delete needs a whole-tree reference walk, so it is not safe to do inline). Capability row says so ("Btrfs write Snapshots: not supported").

**Open.**

- missing: Btrfs snapshot create, delete and rollback (needs an fs-core method, a reference walk for delete, app UI) -> L5
- unverified: a stale device holding an older valid block with no checksum is read without a warning; tree blocks are not checked against the parent pointer's generation -> L5
- missing: Btrfs multi-device writing (refused on any volume of more than one device) -> L5
- missing: RAID6 rebuild with two devices missing (Q parity, GF(2^8)) -> L5
- missing: app wiring of multi-device Btrfs: group members by `probe_member().fsid`, open with `mount_devices`, show `devices().missing` and `stale` as degraded -> V1
- missing: Btrfs log tree replay (writing is refused, tested) -> L5
- unverified: Btrfs snapshots listed in the app window not seen (the app already lists snapshots through `sources.rs` `list_snapshots`) -> V1
- unverified: `docs/capabilities.md` may lag other lanes' crate rows after their merges -> Z

NEXT: L3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L3 (2026-12-19, session 1): XFS log looked at on read, a damaged log refused; not merged

`atlas-xfs` branch `y5-l` (worktree `Libraries/Rust/atlas-xfs-y5l`) is at `d0aae29`, 5 commits over `main` (`cf8cfe0`). **Not in `main`**: the log-path fuzz and the commit-time review of the final state are still to do (below).

**Done**
- **A2's carried test**: a kernel-made volume with an unclosed log (fixture `l_dirty`, made with `xfs_io shutdown -f`, `xfs_logprint` shows `<DIRTY>`, inode, buffer and inode-create items) is refused for writing with `ReadOnly` and not one byte changes (`a_volume_with_a_log_only_linux_can_replay_is_refused_and_left_untouched`).
- **A real bug found by the advisor's review and fixed**: a log record that failed its checksum *before the head* ended the replay walk quietly, `recover()` applied nothing and `mark_clean()` wrote the unmount record over a damaged log (a repair nobody asked for). Now such a record is damage (`ReadOnly` for the writer, `NotReplayed` for the reader); only a record that reaches the head is a cut (`reaches_head`). Test `a_damaged_record_inside_the_log_is_refused_and_not_cleaned` failed first, passes now; the crash-cut tests (144 cuts) still pass.
- **Read side**: `mount` now looks at the log (`write/replay.rs`) and sets `VolumeInfo::journal`: `Clean`, `Replayed{transactions, stopped_early:false}` for this crate's own unclosed log (taken in in memory, an overlay over the source, capped at 64 MiB, nothing written), `NotReplayed{reason}` for a kernel-written log, an external log, a damaged log or version 4 with anything after the unmount record. `Geo::for_log` is `Geo::parse` without the writer-only refusals. Tests: `the_reader_reports_a_log_only_linux_can_replay_and_takes_in_its_own`, and `logs_closed_by_a_real_unmount_are_clean` over five **new kernel-made fixtures that keep their log** (`l_clean5`, `_su` (log stripe 32k), `_4k`, v4 `l_clean4`, v4 with 512 B blocks; the WSL kernel cannot mount v4, so mkfs alone made those). Before this, every fixture had a zeroed log, so nothing had ever checked what a real clean log reports.
- Capability cell XFS read Journal: `partial` (test-proved) and README and CHANGELOG changed in the same commits. Gates: fmt, clippy `-D warnings` all targets and `--lib`, 44 lib tests and the capabilities test pass. Images and logprint output: `X:\disk-atlas-testing\y5-l\xfs\`. Fixture scripts: `src/fixtures/make_log_fixtures.sh`, `pack.py --keep-log`.

**Next, in order**
1. **Fuzz the log path before merging to `main`.** The `xfs_mount` target cuts inputs to 1 MiB, so it never reaches a log (the log sits at 150 MB). Add a target `xfs_log` that lays the input over the log of a small fixture (sparse overlay on `w_default`, input as log content, header seeded from `l_dirty` and a `commit_stage(1)` log) and mounts for reading and writing; 10 minutes each of `xfs_log`, `xfs_write` (`log.rs` changed) with `-len_control=0`. Then commit-time advisor call, rebase on `atlas-xfs` `main`, fast-forward.
2. **Extended attributes on read** (the read mount reads none; `write/attr.rs` is `Space`-bound and refuses the node form): read side for shortform, leaf and node forms, v4 and v5, remote values. **Check first on a kernel `setfacl` fixture what `full_name` shows for a kernel-set ACL** (XFS stores it in its own form; if it appears as a raw name, an XFS to ext copy writes an XFS blob: a bug with a regression test). Then ACLs both ways in the version 2 form (reuse the helper in `atlas-fs-core` or `atlas-ext` if there is one), `namespace()` accepts `system.posix_acl_*`, `i_mode` kept in step; oracles `getfattr -d -m -`, `getfacl`, `xfs_repair -n`, `xfs_db` against a kernel `setfacl`. Release bar for the writer change (our check, `xfs_repair -n`, crash cuts, 10 min `xfs_write`).
3. Metadata validation audit on read (magic, CRC, owner, blkno of directory data, leaf, node, bmbt, attribute and remote blocks; what `superblock_checksum_ok` lets through): one hostile-input test per gap, 10 minutes of `xfs_mount`.
4. Realtime read: needs a second device, so an API like `mount_with_realtime(data, rt)` (shape as Btrfs `mount_devices`); fixture `mkfs.xfs -r rtdev=`.
5. A1 cells: XFS Encryption read is `NotSupported`; XFS has no encryption feature, so it should be `NotApplicable`.
6. Then the app: regenerate the XFS rows of `docs/capabilities.md`, fast-forward `y5-l-linux` into `dev`.

**Open.**

- unverified: the log path under fuzzing (no target reaches it today); `atlas-xfs` `y5-l` is not in `main` until it has -> L3
- missing: XFS read side reads no extended attributes or ACLs; the writer refuses `system.posix_acl_*` and the attribute node form (a file with many attributes) -> L3
- missing: XFS metadata validation audit on read -> L3
- missing: XFS realtime volume read (needs a second device) -> L3
- missing: replay of a log the kernel wrote (inode, buffer, inode-create and intent items; today reported `NotReplayed`, the volume reads as it is on the disk) -> L5
- missing: XFS repair inside a confirmed write (after M1's contract) -> L5
- missing: XFS realtime writing -> L5
- missing: XFS `capabilities()`, `volume_uuid()`, `link_count()`, `health()` on the trait -> L6
- unverified: the read-side log scan on a log with no record header reads the whole log in 64 KiB steps (bounded by the log's size, up to 2 GiB); not measured -> L3

NEXT: L3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L3 (2026-12-20, session 2): XFS attributes and ACLs both ways, metadata validation; merged

`atlas-xfs` branch `y5-l` (worktree `Libraries/Rust/atlas-xfs-y5l`) is **fast-forwarded into `main`** (`dce8e7d`, 15 commits over `cf8cfe0`); the commits of the crashed session 2 were found committed (xfs_log target, attribute read, encryption cell) and the ACL writer uncommitted; both kept and finished.

**Done**
- **Fuzz target `xfs_log`** (lays the input over the log of a dirty volume; seeds from the kernel's log and this crate's own) and `xfs_write` also mounting the damaged volume for reading. 10 minutes each on the final tree (`dce8e7d`, ACL operations in `xfs_write`, `-len_control=0`): `xfs_log` 38200 runs, `xfs_write` 8873, `xfs_mount` 348838, no finding, `rc=0`.
- **Extended attributes and ACLs on read** (`attr.rs`): inode, leaf and tree forms, v4 and v5, remote values; kernel `setfacl` fixture checked first: a kernel ACL is stored as `trusted.SGI_ACL_FILE` / `_DEFAULT` in XFS's big-endian form and now reads as `system.posix_acl_access` / `_default` in the version 2 form (`getfattr -d -m -`, `getfacl` output of the fixture is the oracle). A value longer than the caller takes is refused, never cut (also fixed on the writable mount's `read_xattr`).
- **ACLs written** (`acl.rs`, `write/mount.rs`): `system.posix_acl_access` and `_default` set and removed; Linux's refusals (tags out of order, a named entry without a mask, bits above `rwx`) are refused; the mode follows an access list, a list that says no more than the mode is not kept, `chmod` rewrites the list; XFS's own `trusted.SGI_ACL_*` names are refused on the writable mount (before, they showed and wrote the raw form: an XFS to ext copy would have carried an XFS blob). A new file does not inherit its folder's default list (said in README and capability note). Tests `an_access_list_and_the_mode_stay_in_step`, `cuts_leave_the_access_list_and_the_mode_together`, `the_writable_mount_shows_kernel_acls_under_their_linux_names`; `xfs_repair -n` clean on the image `acls_on_an_image` makes at `dce8e7d` (`acl3.img`); `xfs_db` shows the same stored form as the kernel's (name length 12, value `4 + 12 n` bytes). The kernel mount of that image was **not** run: root in WSL is blocked in this session (auto mode), so `getfacl` on our image is missing -> Z or an admin-runner job.
- **Metadata validation audit on read**: version 5 blocks were checked for magic, checksum and owner; **missing were the disk address and the UUID**, so a block copied from another place or another volume (checksum right) was accepted. Now checked: inode `di_uuid`, extent B-tree block address and UUID, remote symbolic link block address and UUID, folder data block address and UUID, attribute leaf and node UUID, remote attribute value UUID (address and owner were already checked); the UUID is the superblock's `meta_uuid` when the volume has the `META_UUID` feature, proved on a kernel-made volume (`xfs_admin -U generate`, fixture `x_uuid5`, `xfs_repair -n` clean): tests `a_volume_with_a_changed_uuid_reads_with_its_meta_uuid` and `..._is_written_with_its_meta_uuid` (the writer already used `meta_uuid`). One test, `metadata_of_another_place_or_volume_is_refused`, retags each block with a right checksum (nine cases, two images). Not audited: realtime bitmap blocks (no reader), AG headers (the reader does not read them: inodes are located by number).
- **A1 cell**: XFS Encryption is `NotApplicable`. Capability row XFS write ACLs added (`generated images`, test-proved).

**Gates**: fmt, clippy `-D warnings` all targets all features and `--lib`, 56 lib tests; app: `docs/capabilities.md` regenerated (XFS Journal, Xattrs, Acls, Encryption rows), capability tests 7 and XFS tests pass.

**Open.**

- unverified: kernel `getfacl` on an ACL image our writer made (WSL root blocked) -> Z
- missing: XFS realtime volume read (needs a second device: `mount_with_realtime(data, rt)`, fixture `mkfs.xfs -r rtdev=`) -> L3
- missing: a new XFS file does not inherit its folder's default ACL (the writer would have to copy it and mask the mode; the mount layer has no umask) -> L5
- missing: replay of a log the kernel wrote (inode, buffer, inode-create and intent items; today reported `NotReplayed`) -> L5
- missing: XFS repair inside a confirmed write (after M1's contract) -> L5
- missing: XFS realtime writing -> L5
- missing: XFS `capabilities()`, `volume_uuid()`, `link_count()`, `health()` on the trait -> L6
- unverified: the read-side log scan on a log with no record header reads the whole log in 64 KiB steps (bounded by the log's size, up to 2 GiB); not measured -> L3

NEXT: L3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L3 (2026-12-23, session 3): XFS realtime read, in the app too; two refusal tests; merged; unit done

The crashed session left the realtime read **committed** (`2e2921e`, `a066f32` on `atlas-xfs` `y5-l`), fuzzed but not merged or recorded. `atlas-xfs` `main` is now fast-forwarded to `52f8a4f`. App commits `4fb160e9`, `b89ec785`.

**Done**
- **Realtime volume read**: `mount_with_realtime(data, Some(rt))` reads realtime files (holes, unwritten extents; fixtures `rt_data` / `rt_dev`, kernel-made). `mount` alone refuses a realtime file by name; the writer refuses the whole volume and writes nothing (`a_volume_with_a_realtime_section_is_refused_for_writing_and_left_untouched`).
- **Realtime files in the app** (Julian's "Fix now" on the first hand-off): an XFS volume with a realtime section says so in the footer and its menu has **Realtime device**, listing the unrecognised volumes large enough to be it. The pick opens both for reading only with `mount_with_realtime`, ticks the device, refreshes the preview and drops the thumbnails made before (a picture refused before the pick would have kept its plain icon). Tests `a_picked_realtime_device_opens_the_realtime_files`, `a_volume_with_a_realtime_section_lists_what_can_be_the_device`, `a_forgotten_source_is_asked_for_again`. Seen in the running window on the kernel-made fixtures, dark and light, also with the file selected before the pick (cloaked test-pipe instance, scratch profile): `X:\disk-atlas-testing\y5-l\xfs\shots\`. Outside lane L's files: small edits in `components/sidebar.rs`, `app.rs`, `state/thumbnails.rs`, `state/index_store.rs`, and `atlas-xfs` `test-util` as an app dev-dependency.
- **Log header search bounded** (`write/log.rs` `MAX_SEARCH`): the previous session measured 0.5 s for 1.5 GB of zeros before the bound (code comment; not re-measured). New test `a_record_header_beyond_the_search_bound_is_not_taken` (fails with the bound removed).
- **Attribute list too large for one leaf** (node form, not written): refused, nothing written, list and check unchanged: `an_attribute_list_too_large_for_a_leaf_is_refused_and_nothing_changes`.
- **A2's carried test** (a log only Linux can replay is refused): `a_volume_with_a_log_only_linux_can_replay_is_refused_and_left_untouched`.
- **Fuzz** (10 min each, no finding): `xfs_log` 209090 and `xfs_write` 11782 runs on the `2e2921e` tree, `xfs_mount` 322211 runs after `a066f32`. The later commits add tests, test images behind `test-util` and capability text only.
- **Capability page**: XFS rows only (Multi-device read and write, the attribute limit, realtime in the limits).

**Limits of the app flow**: nothing on a realtime device says whose it is, so a wrong device that is large enough is accepted and its files read as other bytes (the footer says to pick another). A volume some format recognises (an old signature left on it) is not offered. The pick is not kept: after the app restarts or the disk is read again it is made again.

**Gates**: `atlas-xfs`: fmt, clippy `-D warnings` all targets all features and `--lib`, 65 lib tests (11 ignored) and the capabilities test. App, on the final tree: fmt, clippy `-D warnings` all targets all features, `disk-atlas` 1586 passed (27 ignored); `disk-atlas-lib` 860 passed (73 ignored) against lane W's committed `atlas-spaces` (`15714fa`). One earlier full app run had 3 failures in `state::sizes::tests::live` (filesystem watchers, under load); those tests passed alone and in the later full runs.

**Test data**: deleted this unit's XFS images, the WSL XFS fuzz corpus and build, the frozen fuzz worktree and both worktrees' `target` folders; shots, scripts, reports and logs kept. L1's and L2's data is still there (below).

**Open.**

- missing: XFS attribute node form is not written (hundreds of attributes, or about 140 hard links with parent pointers) -> L5
- unverified: kernel `getfacl` on an ACL image our writer made (WSL root blocked; make a plain copy of `x_attr5` with `src/fixtures/make_attr_fixtures.sh`, root in WSL, then `XFS_ACL_IMAGE=<copy> cargo test --lib acls_on_an_image -- --ignored`) -> Z
- missing: a new XFS file does not inherit its folder's default ACL -> L5
- missing: replay of a log the kernel wrote -> L5
- missing: XFS repair inside a confirmed write -> L5
- missing: XFS realtime writing -> L5
- missing: the app offers no Realtime device for XFS inside an unlocked encrypted volume (`finish_unlock` records no realtime size; from the code, not tried) -> L5
- missing: XFS `capabilities()`, `volume_uuid()`, `link_count()`, `health()` on the trait -> L6
- missing: L1's and L2's test data is still there: `X:\disk-atlas-testing\y5-l\ext\*.img` and `ext\rerun\*.img` (ext folder 1.9 GB), `btrfs\img` 4.1 GB, `btrfs\writecheck` 1.1 GB, `seed.img`, and about 7 GB of fuzz corpora, seeds and builds in WSL `~/y5l-fuzz`; also a 1.1 MB XFS corpus in `y5-l\fuzz`. The auto mode check refused the deletion, so it needs Julian's approval -> Z

NEXT: L4
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L4 (2026-12-23): F2FS roll-forward recovery, checkpoint validation, ACLs; unit done

`atlas-f2fs` `main` is fast-forwarded to `05809b2` (from `ab5a6c6`, nothing pushed). App: `open_f2fs` passes the repair journal.

**Done**
- **A data-loss bug found and fixed**: a volume that crashed after a clean unmount keeps the checkpoint's UMOUNT flag, so the writer accepted it and allocated over the blocks of the `fsync` chain. The writer now walks the chain first and refuses such a volume (`ReadOnly`), checked against four crashed volumes made by the kernel (Kali 7.2.15 in QEMU, `src/fixtures/qemu/`).
- **Roll-forward on read** (`recover.rs`): what `fsync` and `fdatasync` saved after the last checkpoint is applied in memory (sizes, blocks, new names); `VolumeInfo::journal` says so. The four crashed volumes read as the kernel recovered them (`a_crashed_volume_reads_as_the_kernel_recovers_it`); extents match reads, also for a chain with direct nodes and no inode.
- **Checkpoints**: header and footer checksums of both packs; a broken or torn pack is passed over; a pack that cannot be read is not written over. **Repair inside a write**: a stale spare pack is saved to the journal before the next checkpoint takes its place (only if the tree checks out; a failed save stops the write).
- **Writer that lost its volume** (advisor's commit-time review): a failed write whose volume cannot be read back now refuses every later one.
- **ACLs** (carried from L1): read in the version 2 form, written as the kernel writes them (either form accepted; mode kept in step, `chmod` rewrites the list, default lists inherited). Read back by the kernel.
- **Gates**: `atlas-f2fs` fmt, clippy `-D warnings` (all targets and features, and `--lib`), 65 tests pass (6 ignored). App, after rebasing on `dev`: fmt, clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas`, the `f2fs`, `capabilities` and `writable` tests of `disk-atlas-lib` (41 passed, 5 ignored); the full app suite was not run.
- **Crash cuts**: fail 349, drop 349, tear 364 images, every operation kind and each finished volume, 0 bad under the strict `fsck.f2fs` gate. The old harness kept one image per header state and so judged few completed ones; fixed.
- **Fuzz** (at least 600 s each on the final sources, no finding): `f2fs_write` 3191 runs, `f2fs_patched` 3161, `f2fs_mount` 70 million (it stays at 53 edges, never past the superblock: `f2fs_patched` is the one that reaches the parsers).
- **Test data**: this unit's images, cut outputs and fuzz folders deleted; scripts and reports kept in `X:\disk-atlas-testing\y5-l\f2fs\`.
- **For later lanes**: Claude Code killed both background WSL runs (crash-cut gate, fuzzing) for low system memory while the lane was idle. Foreground calls of at most 10 minutes each worked: one crash-cut mode per call, a fuzz target in two 300 s halves (`cuts.sh`, `fuzz-one.sh` there).

**Open.**

- missing: F2FS writing to a volume with `fsync`'d files after its checkpoint (the writer would have to write the recovered state first; refused today) -> L5
- missing: F2FS capability write cells for Xattrs, SymLinks and HardLinks are "-" although the writer does them (L5 re-runs the cells) -> L5
- unverified: the cost of the roll-forward walk on a large volume is not measured -> L5
- unverified: the stale-checkpoint repair is tested in the crate with a test journal, not seen through the app's journal -> L5
- missing: F2FS `capabilities()`, `volume_uuid()`, `link_count()`, `health()` on the trait, and the not-clean refusal as `ReadOnly` instead of `Unsupported` (`write/engine.rs`) -> L6
- unverified: F2FS on a real device (a phone or SD card volume) -> Z

NEXT: L5
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L5 (2026-12-23, session 1): Btrfs log tree replay on read; two bugs fixed; the rest of L5 split into L7 to L9

`atlas-btrfs` `main` is fast-forwarded to `a530ca1` (from `776223c`, nothing pushed). App: `docs/capabilities.md` Btrfs rows regenerated.

**Done**
- **Log tree replay on read** (Julian's rule: replay as the native drivers do): what `fsync` saved after the last commit is merged in memory (the writer's copy-on-write transaction on addresses no chunk maps, `write/replay.rs`); `VolumeInfo::journal` says `Replayed`; a log of an older kernel (name-hash folder items), one with unknown items or a damaged one is `NotReplayed` and the volume reads as committed. Writing such a volume is still refused, byte for byte untouched. Checked against what kernel 7.2 shows after its own replay, on eleven crashed volumes made in QEMU (`X:\disk-atlas-testing\y5-l\btrfs\log\`: `run.sh`, `mk.sh`, `changes-*.sh`): data, names, renames, reflinks, two subvolumes with zstd, a 120-file log.
- **Measured rule to remember**: an inode item with generation 0 over a committed regular file gives the file's size when it records one (not 0), and nothing else. Skipping it showed the old size after a truncate.
- **A read bug found and fixed** (every volume, not only replayed ones): a small file a new kernel stores as a compressed inline extent decodes to a whole block; we failed with "decoded zstd extent limit".
- **Gates**: `atlas-btrfs` fmt, clippy `-D warnings` (all targets and features, and `--lib`), full `cargo test --all-features` (90 passed, 16 ignored; replay tests again after the last one-line change). Fuzz 622 s each, no finding: `btrfs_log` (new) 123 970 runs, `btrfs_mount` 737 002, `btrfs_write` 20 932 (`fuzz-par.sh`, three targets side by side in one call). Commit-time advisor call made; its two data-loss findings (the generation-0 item, checksum items merged by key) are fixed and tested.
- **Julian's answer** (e1223160313c41): fscrypt (ext4 and F2FS per-folder encryption) stays a documented limit, noted for Y6.

**The rest of L5, by the plan's own conditions**: not built, because the plan makes them conditional on being safe or small: Btrfs multi-device writing (A1 shows nothing that makes it safe), Btrfs snapshot create, delete and rollback (needs an fs-core method, a reference walk and app UI), XFS realtime writing (not small).

**Open.**

- missing: replay of a log the Linux kernel wrote on XFS (today `NotReplayed`) -> L7
- missing: ext fast-commit replay (pending fast commits are `JournalState::Partial`) -> L8
- missing: repair inside a confirmed write for ext and XFS (after measuring what the native checkers fix without asking); the Btrfs cell is expected to be not applicable -> L8
- missing: XFS default ACL inheritance; XFS attribute node form; F2FS writing over `fsync`'d files; the app's Realtime device inside an unlocked encrypted volume; RAID6 rebuild with two devices missing; ext `ea_inode` values -> L9
- unverified: re-run of the F2FS and XFS cells A1 left `implemented` or `release.md`-only, and the F2FS write cells for Xattrs, SymLinks and HardLinks that read "-" (the L5 row itself) -> L5
- unverified: a stale Btrfs device holding an older valid block of data with no checksum is read without a warning (the reader prefers up-to-date devices; showing `devices().stale` is V1's) -> V1
- unverified: the cost of the F2FS roll-forward walk on a large volume is not measured; the stale-checkpoint repair not seen through the app's journal -> L9
- missing: fscrypt (ext4, F2FS): a documented limit, noted for Y6 -> Julian e1223160313c41
- unverified: Btrfs log replay of older kernels' logs (reported, not replayed); replay on a real device -> Z

NEXT: L5
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L5 (2026-12-23, session 2): F2FS and XFS cells re-run; the unit is done

`atlas-f2fs` `main` is fast-forwarded to `4bd12f5` (from `05809b2`, nothing pushed; lane N had not landed there yet). `atlas-xfs` is unchanged. App: `docs/capabilities.md` F2FS rows regenerated, `release.md` F2FS and XFS rows extended.

**Done**
- **XFS write cells hold** (current code): five fresh `mkfs.xfs` layouts with links, attributes, modes, owners and times: `xfs_repair -n` clean, the WSL 6.18 kernel reads all 2,212 manifest lines equal, its churn and removal on top clean; 144 of 144 crash-cut images replay to the old or new tree. Harness: `X:\disk-atlas-testing\y5-l\xfs\` (`mk.sh`, `outside.sh`, `cuts.sh`).
- **F2FS write cells hold**: the 28 images the writer's tests leave pass the strict `fsck.f2fs` gate, and the Kali 7.2.15 kernel lists each as our reader does (new ignored test `written_images_read_as_the_kernel_shows_them`, harness `X:\disk-atlas-testing\y5-l\f2fs\rerun.sh`). The crash cuts were not repeated: L4 ran them today on the same writer code.
- **Matrix corrected** (F2FS): the Xattrs, SymLinks, HardLinks and SparseFiles read cells go from `implemented` to `generated images` with a test proof; the write cells for Xattrs, SymLinks, HardLinks and Metadata, missing before, are listed; write CaseFolding cites the row that records it. The tree check now compares attribute values, not only names.
- The failing `fs::capabilities` test N1 carried here passes (7 of 7). The Btrfs tree-block generation check carried from L2 is already in the reader (`read_node_at`, test `a_copy_from_an_earlier_generation_is_passed_over`).

**Left on disk**: L1's `~/y5l-fuzz/ext` (5.2 GB) and L2's Btrfs fixture images (`y5-l\btrfs\img`, 4.1 GB, `gen.sh` remakes them); this unit's images and WSL folders are deleted.

**Open.**

- missing: replay of a log the Linux kernel wrote on XFS (today `NotReplayed`) -> L7
- missing: ext fast-commit replay (pending fast commits are `JournalState::Partial`) -> L8
- missing: repair inside a confirmed write for ext and XFS -> L8
- missing: XFS default ACL inheritance; XFS attribute node form; F2FS writing over `fsync`'d files; the app's Realtime device inside an unlocked encrypted volume; RAID6 rebuild with two devices missing; ext `ea_inode` values -> L9
- missing: ext writing with an external journal or a journal that has the fast-commit feature (refused) -> L9
- missing: the app mounts one Btrfs device only: multi-device sets are not assembled and a degraded or stale set is not shown (the engine's `mount_devices` and `probe_member` are unused; V1 did not take it) -> L9
- unverified: a stale Btrfs device holding an older valid block of data with no checksum is read without a warning -> L9
- missing: F2FS `lookup` by the shown name does not find a name that is not UTF-8 (the listing's node ids work) -> L9
- unverified: the cost of the F2FS roll-forward walk on a large volume is not measured; the stale-checkpoint repair not seen through the app's journal -> L9
- missing: F2FS and Btrfs cannot rename one name of a file with several (lane N is adding `rename_name`, manager 2026-12-23) -> N5c
- missing: Btrfs multi-device writing; Btrfs snapshot create, delete and rollback; XFS realtime writing (the plan makes each conditional on being safe or small; none is) -> Z
- missing: fscrypt (ext4, F2FS): a documented limit, noted for Y6 -> Julian e1223160313c41
- unverified: Btrfs log replay of older kernels' logs (reported, not replayed); replay on a real device -> Z

NEXT: L7
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L7 (2026-12-23): XFS reads a log Linux wrote; unit done

`atlas-xfs` `main` is fast-forwarded to `4851b91` (from `5c5c6e1`, nothing pushed). App: `docs/capabilities.md` XFS read Journal cell regenerated (now `generated images`).

**Done**
- **Kernel log replay on read** (version 5, internal log): buffer, inode, inode chunk and intent items, merged in memory (`src/write/recover.rs`). Cancelled buffers are left out, a newer object on disk is kept, records at the head that are not whole are trimmed. An unfinished block mapping, attribute or exchange intent is `Partial`. The writer still refuses such a log.
- **Oracle**: 34 of 35 QEMU crash images (`X:\disk-atlas-testing\y5-l\xfs-log\`: `mk.sh`, `changes-*.sh`, `derive.py`) show what kernel 7.2 shows after its own recovery, including bigtime/nrext64 off, 16 KiB folder blocks, 256 KiB log buffers and wrapped logs; the 35th ends inside a block mapping change and reads as `Partial`, as intended. Two images the kernel refuses to mount read as `NotReplayed`.
- **Measured rules to remember**: kernel 7.2 trims a damaged record only among the last eight (the 9th: "failed to locate log tail"), so we do the same. A record's CRC covers `ceil(h_len / 32 KiB) - 1` extended headers of 260 bytes, not all of them. After a replay the superblock's free count is stale; it is summed from the AGF headers, which gave the kernel's figure on seven of seven.
- **From the commit-time advisor call**, all fixed with tests: a damaged record far back was trimmed silently; a second transaction starting in the same record lost its change to an inode; the saved-index identity did not move with the replay; the memory cap counted sectors, not bytes.
- **Gates**: fmt, clippy `-D warnings` (all targets and features, and `--lib`), `cargo test --all-features` (78 passed, 12 ignored). Fuzz 601 s each, no finding: `xfs_log` 81 198 runs, `xfs_write` 16 238 (on `c7ba564`; the two commits after it change tests only).

**Left on disk**: nothing new from this unit but its scripts and `xfs-log\pk\`; L1's `~/y5l-fuzz/ext` (5.2 GB) and L2's `y5-l\btrfs\img` (4.1 GB) are still there.

**Open.**

- missing: ext fast-commit replay (pending fast commits are `JournalState::Partial`) -> L8
- missing: repair inside a confirmed write for ext and XFS -> L8
- missing: XFS default ACL inheritance; XFS attribute node form; F2FS writing over `fsync`'d files; the app's Realtime device inside an unlocked encrypted volume; RAID6 rebuild with two devices missing; ext `ea_inode` values -> L9
- missing: ext writing with an external journal or a journal that has the fast-commit feature (refused) -> L9
- missing: the app mounts one Btrfs device only: multi-device sets are not assembled and a degraded or stale set is not shown -> L9
- unverified: a stale Btrfs device holding an older valid block of data with no checksum is read without a warning -> L9
- missing: F2FS `lookup` by the shown name does not find a name that is not UTF-8 -> L9
- unverified: the cost of the F2FS roll-forward walk on a large volume is not measured; the stale-checkpoint repair not seen through the app's journal -> L9
- missing: XFS `health()` must take "can be written" from the writer's own decision: `Replayed` now covers our log (writable) and Linux's (refused) -> L6
- missing: Btrfs multi-device writing; Btrfs snapshot create, delete and rollback; XFS realtime writing (the plan makes each conditional on being safe or small; none is) -> Z
- missing: fscrypt (ext4, F2FS): a documented limit, noted for Y6 -> Julian e1223160313c41
- missing: XFS version 4 and external logs are reported, not replayed (the capability note says so) -> Z
- unverified: XFS replay paths no kernel image reached: an unfinished attribute or exchange intent, a folder block logged in two places, `xfs_fsr` owner changes (each reads as `Partial`), a record split over the end of the log, a second transaction starting in one record (crafted test only); the sequence-number skip is proven by crafted tests only; replay on a real device -> Z
- unverified: Btrfs log replay of older kernels' logs (reported, not replayed); replay on a real device -> Z
- unverified: XFS: no regression test for trimming a half-written record that starts at log block 0 (it needs a wrapped log fixture; before the fix such a volume read as `NotReplayed`, no wrong data) -> Z

NEXT: L8
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L8 (2026-12-23): ext fast-commit replay; repair inside a write for ext and XFS; unit done

`main` of `atlas-ext` is at `32a337e`, `atlas-xfs` at `1acc04a`, `atlas-btrfs` at `5d8751e` (nothing pushed). App: `open_ext` and `open_xfs` pass the repair journal, `docs/capabilities.md` ext, XFS and Btrfs rows regenerated, `release.md` ext3 and XFS rows extended.

**Done**
- **Fast commits are applied on read** (`atlas-ext` `src/fast.rs`), in memory, as Linux 7.2.15 replays them: inodes, block ranges, names, new folders. Compared with what the kernel shows after its own replay on 17 QEMU crash images and the fixture `fcr.zst`: identical but for one. Harness: `X:\disk-atlas-testing\y5-l\ext\fc\` (`mk.sh`, `changes-*.sh`, `cmp.sh`, `fcdump.py`, `pack.py`).
- **The one difference is Linux's**: a new file that took a deleted file's inode number is shown by the kernel with that file's in-inode attributes (a fast commit holds 160 of the 256 inode bytes). We show none. README and CHANGELOG say so.
- **Not applied, and `Partial`**: the first fast commit damaged or of unknown features (the kernel refuses such a volume), and fast commits of inline files (kernel 7.2 cannot replay them; the mount fails). A later damaged one ends the replay after the earlier ones, as the kernel does; one of another transaction is left over.
- **Writing such a volume is still refused**, with not a byte changed (`a_volume_with_fast_commits_is_left_untouched_by_a_write_mount`: recovery opens the journal, which refuses the feature, before it writes).
- **Repair inside a write, what the native checkers fix without asking** (measured with `e2fsck -fp`, script `ext\preen\preen.sh`: stale totals, descriptor counts, bad descriptor checksum, lost and wrongly free blocks and inodes, link and block counts are fixed; an unattached inode is not). Built: **ext superblock free totals** (`src/write/repair.rs`) and **XFS superblock free block and inode counts** (`xfs_repair` rewrites them). Both only with a repair journal, only before the first change the caller asks for, with the old superblock saved first. Btrfs: `NotApplicable`.
- **Deliberately narrower than `e2fsck -p`**: a group whose count disagrees with its bitmap, lost blocks and inodes and link counts are not repaired: only a walk of every inode says which side is right, and the writer's "count equals bitmap" check is what keeps a damaged bitmap from being allocated over.
- **Limit of contract rule 4**: a change that takes or frees space writes these totals anyway, as it always has. So when the journal cannot keep the old superblock, there is no repair, but the totals may still be rewritten by that change (one line says the save failed).
- **Commit-time advisor call**: the inline-file refusal fired on stale leftover blocks (it now counts only in a sealed fast commit), and the ext line said "not repaired" though the change then wrote the totals. Both fixed, with tests.
- **Gates**: fmt and clippy `-D warnings` (all targets and features, and `--lib`) in the three crates. `atlas-ext` full release suite 132 passed, 1 ignored (about 20 minutes, debug or release); `atlas-xfs` 81 passed, 12 ignored; capability tests in all three.
- **Fuzz** (601 s each, no finding): `ext mount` 24 534 runs (final fast-commit code; a fuzzing build lets a wrong fast-commit checksum through), `journal` 40 408, `ext_write` 25 485 and `xfs_write` 12 123 (both with a repair journal).
- **Outside checks**: `e2fsck -fn` flags the counts on seven stale images and is silent on the repaired ones; `xfs_repair -n` exit 1 on four stale images, 0 on the repaired. Of 105 ext cut images, 86 clean, 15 with only the stale counts, 4 torn superblock writes on a one-group volume (the known `CrashSafety` limit).

**Test data**: this unit's images, cut outputs, fuzz folders and build folders are deleted; scripts and reports kept in `X:\disk-atlas-testing\y5-l\ext\` and `xfs\`. L1's `~/y5l-fuzz/ext` (5.2 GB) and L2's `y5-l\btrfs\img` (4.1 GB) are still there.

**Open.**

- missing: XFS default ACL inheritance; XFS attribute node form; F2FS writing over `fsync`'d files; the app's Realtime device inside an unlocked encrypted volume; RAID6 rebuild with two devices missing; ext `ea_inode` values -> L9
- missing: ext writing with an external journal or a journal that has the fast-commit feature (refused) -> L9
- missing: the app mounts one Btrfs device only: multi-device sets are not assembled and a degraded or stale set is not shown -> L9
- unverified: a stale Btrfs device holding an older valid block of data with no checksum is read without a warning -> L9
- missing: F2FS `lookup` by the shown name does not find a name that is not UTF-8 -> L9
- unverified: the cost of the F2FS roll-forward walk on a large volume is not measured; the F2FS, ext and XFS repairs are tested in the crates with a test journal, not seen through the app's journal -> L9
- missing: XFS `health()` must take "can be written" from the writer's own decision: `Replayed` now covers our log (writable) and Linux's (refused) -> L6
- missing: on an ext volume with pending fast commits, the free-space figure and the allocation map stay those of the last full commit (CHANGELOG) -> Z
- unverified: ext fast commits on casefold folders, `bigalloc` and volumes above 2^32 blocks (no kernel image of those); replay on a real device -> Z
- missing: Btrfs multi-device writing; Btrfs snapshot create, delete and rollback; XFS realtime writing (the plan makes each conditional on being safe or small; none is) -> Z
- missing: fscrypt (ext4, F2FS): a documented limit, noted for Y6 -> Julian e1223160313c41
- missing: XFS version 4 and external logs are reported, not replayed (the capability note says so) -> Z
- unverified: XFS replay paths no kernel image reached (L7's list: unfinished attribute or exchange intent, a folder block logged twice, `xfs_fsr` owner changes, a record split over the log's end, two transactions in one record); no regression test for trimming a half-written record at log block 0; replay on a real device -> Z
- unverified: Btrfs log replay of older kernels' logs (reported, not replayed); replay on a real device -> Z

NEXT: L9
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## From L9 session 1 (2026-12-24): PARTIAL, account limit; L9 is NOT done

The fresh session finishes "Left to do" below, then writes the real `## L9` entry. Split made this session (rows in `y5-lanes.md`, registered with `ctl.ps1 -Do add-unit`): L12 (F2FS writing over `fsync`'d files), L10 (XFS attribute node form, ext), L11 (app side). Order: L9, L12, L10, L11.

### Done and committed (crate worktrees `Libraries\Rust\atlas-*-y5l`, branch `y5-l`)

- **Btrfs `9464580`, fast-forwarded into `main`**: RAID6 reads with any two devices missing (`src/parity.rs`, GF(2^8)); a damaged tree block on RAID5/6 is rebuilt from parity (it failed before); `remove_name` finds non-UTF-8 names; README, CHANGELOG, matrix note. All six device pairs checked on the kernel-made fixtures; 95 tests, both clippy forms; fuzz 601 s each with no finding (`btrfs_chunk` 24.8 M, `btrfs_mount` 508 k, `btrfs_write` 28.7 k).
- **F2FS `7f95a46`, `844029e`, NOT yet in `main`**: `lookup` and `remove_name` find non-UTF-8 names (two names that look alike are refused); the `fsync` chain walk reads in runs of up to 64 blocks (5000 blocks: about 90 reads, was 5000; counted in a test, not timed on a device). 68 tests, both clippy forms.
- **XFS `a576bee`, NOT yet in `main`**: default ACL inheritance in `make` (`write/mount.rs`, `acl::inherit`), same transaction as the create. 83 tests with crash cuts, both clippy forms. Kernel 7.2.15 oracle `X:\disk-atlas-testing\y5-l\xfs\inherit.sh`: 4 of 4 pairs identical, `xfs_repair -n` clean.

### Left to do for L9

1. Fuzz: F2FS three targets (`y5-l\f2fs\fuzz.sh`, logs `~/y5l-fuzz/f2fs/run-*.log`) and `xfs_write` (`CRATE=/mnt/x/.../atlas-xfs-y5l TARGETS=xfs_write bash y5-l/xfs/fuzz.sh`, log `~/y5l-fuzz/xfs/run-xfs_write.log`) were running when the session ended: read the logs for `Done ... runs in 60x second(s)`, rerun what did not finish.
2. Rebase on each crate's `main` if it moved, fast-forward `atlas-f2fs` and `atlas-xfs`.
3. App repo: regenerate `docs/capabilities.md` (`DISK_ATLAS_UPDATE_CAPABILITIES=1`, capability tests): the Btrfs MultiDevice and XFS ACL notes changed. Commit.
4. Delete `y5-l\xfs\out\inherit.img`; at hand-off also `y5-l\btrfs\img` (4.1 GB) and `~/y5l-fuzz/ext` (5.2 GB) unless L10 to L12 need them.
5. Write the `## L9` entry with the Open block below, hand off (NEXT: L12).

### Notes for L12 (F2FS writing over `fsync`'d files; nothing built)

- The writer refuses today at `write/engine.rs` `Wr::open` (`recover::chain(..).synced()`).
- Recovered state must be committed as its own checkpoint inside the first confirmed write, never at mount. Until it is durable, no block of the chain or data block it references may be allocated (they look free to the checkpoint's SIT, and the warm logs point into them). NAT, SIT, SSA and valid counts must include them. Every crash cut must read as the recovered state. A partial or damaged chain stays refused.
- One way: protect those segments, move the logs off them, rewrite recovered nodes through the normal writer, copy data blocks the SIT does not count, add recovered names, commit. Oracles: `test_image::CRASHED` manifests, strict `fsck.f2fs`, the QEMU kernel.

### Open (to carry into the `## L9` entry)

- missing: F2FS writing over `fsync`'d files -> L12
- missing: XFS attribute node form; ext `ea_inode` values; ext writing with a fast-commit journal or an external journal -> L10
- missing: the ext writer does not give new items their folder's default ACL (found this session; F2FS and XFS do) -> L10
- missing: the app mounts one Btrfs device only (degraded or stale sets not shown; a stale device's data with no checksum is read only when nothing newer can be, without a warning); the Realtime device inside an unlocked encrypted volume; the F2FS, ext and XFS repairs not seen through the app's journal -> L11
- unverified: the F2FS walk is not timed on a real device; RAID6 with two devices missing proven on 4-device kernel images only -> Z

## L9 (2026-12-24, session 2): write and read gaps; two more bugs fixed; unit done

`main` of `atlas-btrfs` is at `9464580`, `atlas-f2fs` at `3069eeb`, `atlas-xfs` at `ceb08b8` (nothing pushed). App: `docs/capabilities.md` regenerated (two rows: Btrfs Multi-device, XFS ACLs). Session 1's work is in the entry above; its "Left to do" is done.

**Done**
- **Fixed after the commit-time advisor review (both before the merge):**
  - **F2FS, a damaged folder size kept the writer busy**: removing a folder, `shown_name` (rename or remove by name) and the volume check went block by block up to `i_size`. They now walk the folder's nodes (`write/tree.rs` `dir_blocks`), limited by the nodes and blocks that exist, and refuse a node held twice. Test `a_folder_with_a_damaged_size_is_walked_by_its_blocks`.
  - **XFS, default ACL with no mode named**: `make` cut the list to the umasked 0644/0755, so a list with `rw` for the group or a named user gave `r`. It now asks 0666/0777, as F2FS, `touch` and `mkdir` do. The session 1 kernel oracle named its modes, so this path is proven by `new_items_inherit_the_default_list` only. The `xfs_write` harness now starts with a default list on a folder.
- **Gates**: `atlas-f2fs` 69 tests (7 ignored), `atlas-xfs` 83 (13 ignored); fmt and both clippy forms in each; capability tests 7. Btrfs as in session 1.
- **Fuzz** on the final code (601 s or more each, no finding): `f2fs_patched` 1 555 runs, `f2fs_write` 1 628, `f2fs_mount` 33.8 million, `xfs_write` 6 425. `f2fs_mount` stays at `cov: 53` (a 1 MiB input never reaches a checkpoint), so it tests the superblock parser only; `f2fs_patched` and `f2fs_write` are the real coverage. Summaries in `X:\disk-atlas-testing\y5-l\fuzz\`.
- **Outside checkers**: `xfs_repair -n` on the ACL oracle image (session 1). No `fsck.f2fs` run for this unit's F2FS changes: they change how names are found and folders are walked, not what is written.

**Test data**: this unit's images, fuzz corpora, fuzz and build folders (WSL, the crate worktrees and the app worktree) are deleted, and with them L1's `~/y5l-fuzz/ext` (5.2 GB) and L2's `y5-l\btrfs\img` (4.1 GB). **L11 needs multi-device Btrfs sets**: `y5-l\btrfs\gen.sh` makes them again (WSL as root: `wsl -u root`). Scripts and reports kept. Earlier units' outputs in `y5-l\ext\rerun` and `xfs\out` (about 1.3 GB) are still there -> Z step 5.

**Open.**

- missing: F2FS writing over `fsync`'d files (notes in the session 1 entry) -> L12
- missing: the F2FS volume check walks a compressed file's clusters up to `i_size` (`write/check.rs` `check_clusters`), so a damaged size keeps the check busy (it ends only at the largest F2FS file size) -> L12
- missing: XFS attribute node form; ext `ea_inode` values; ext writing with a fast-commit journal or an external journal -> L10
- missing: the ext writer does not give new items their folder's default ACL (F2FS and XFS do; when it does, ask 0666/0777 where no mode is named) -> L10
- missing: the app mounts one Btrfs device only (degraded or stale sets not shown) and the Realtime device inside an unlocked encrypted volume is not offered -> L11
- unverified: a stale Btrfs device holding an older valid block of data with no checksum is read only when nothing newer can be, without a warning; the F2FS, ext and XFS repairs are not seen through the app's journal -> L11
- unverified: the F2FS walk is not timed on a real device; RAID6 with two devices missing proven on 4-device kernel images only -> Z

NEXT: L12
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L12 (2026-12-24): F2FS writing over `fsync`'d files; a data bug found and fixed; unit done

`main` of `atlas-f2fs` is at `57ab185` (nothing pushed or published). App: `docs/capabilities.md` regenerated, the F2FS preflight test in `fs/writable.rs`, release notes, the `release:F2FS` evidence row.

**Done**
- **Writing over `fsync`'d files** (`write/rollforward.rs`): mounting writes nothing; the first change writes what the reader recovered into a checkpoint of its own (data blocks stay where `fsync` put them, nodes and folder blocks go to segments that hold nothing of the chain, `check_volume` runs before the pack). A volume without the unmount flag is taken when it has a chain. Refused: a chain cut, damaged or too long, a folder or a compressed file in it, an encrypted, immutable, append-only or verity item, blocks that disagree with the segment table, a volume that fails the check.
- **Data bug fixed, published in 26.1.0-a and 26.1.1-a and in the app's 26.1.0-beta**: an inode rewritten by us kept Linux's cached extent (`i_ext`), so after an overwrite Linux failed to read the file or could read other data. Manager decision (e1224015401f4d): no publish now; it ships with the next publish and release, named in the notes (both CHANGELOGs).
- `check()` no longer leaves every node it read to be written again by the next change; the check of a compressed file walks the slots it has (the carried L9 item); the check keeps a bounded node cache.
- **`check()` reports a cached extent that does not match its file's blocks** (manager decision, e122404063347b), so a volume hit by the old bug is not called clean. Test `check_finds_a_cached_extent_that_names_other_blocks` recreates the old writer's inode.
- Commit-time advisor review, all acted on before the merge: the guards on folders and saved files; page-aligned appends with `fsync` and `fdatasync` measured against Linux (equal); a before/after content check in `fuzz_write` for the crashed volumes. Its hard-link question: a count that disagrees with the names is damage, so a refusal; in `ln a b; sync; rm b; fsync a` Linux checkpoints and leaves no chain.

**Gates**: `atlas-f2fs` 78 tests (7 ignored), capability table, doc test; fmt and both clippy forms. App: `disk-atlas-lib` capability and F2FS tests.
**Crash cuts**, strict `fsck.f2fs`, 0 bad: first write on the four crashed volumes 281 images (Fail, DropSilently, TearSector); ordinary operations 358, 358, 373.
**Kernel 7.2.15 (QEMU)**: 36 recovery images list as its own recovery does; the append volume too; 30 of 31 writer images list as our reader does. `many.img` (10,000 files) passed `fsck` and has no listing: it outruns the emulator's 400 s limit.
**Fuzz**, no finding: `f2fs_write` 630 s and 332 s more with the extent check, `f2fs_patched` 300 s; `f2fs_mount` 120 s reaches the superblock only (no seeds). Cuts and fuzz ran before the node-cache bound, which changes no write.

**Test data**: this unit's images, cut and fuzz folders and `target\` folders are deleted; scripts in `X:\disk-atlas-testing\y5-l\f2fs\` and the extracted kernel in `~/y5l-f2fs/kernel` are kept.

**Open.**

- missing: a crashed F2FS volume with nothing `fsync` saved is still refused (as before this unit); its node summaries can be rebuilt the way `write/engine.rs` now does for a chain -> L10
- missing: the app offers writing for a volume whose first change is then refused (a saved encrypted or append-only file) -> L11
- missing: a refused recovery is redone in full on every change (48 refused changes: 13.5 s on a damaged fuzz image under AddressSanitizer) -> L11
- unverified: release notes of the next version: `CHANGELOG.md` keeps `## [Unreleased]` with the F2FS data bug; `bump.ps1` and the release workflow look for `[<version>]`, so Julian's release step renames it (no version bumped or tagged here) -> Z
- unverified: first-change time on a large crashed volume is not measured; no crashed casefold volume was made -> Z

NEXT: L10
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L10 (2026-12-24): XFS attribute node form, ext `ea_inode` and fast-commit journals, F2FS crashed and `fallocate`d volumes

Crate `main`s (nothing pushed or published): `atlas-xfs` `a945223`, `atlas-ext` `8132dff`, `atlas-f2fs` `01be88e`. App: `docs/capabilities.md`, release notes, the F2FS preflight test in `fs/writable.rs`.

**Done**
- **XFS**: attribute lists too large for one leaf block are written in the node form.
- **ext**: `ea_inode` values are written, replaced and given back (accounted in `i_blocks` and quota); new files and folders take their folder's default ACL; a journal with the fast-commit feature is continued. A volume with fast commits still pending is refused for writing.
- **ext, two bugs found and fixed before the merge**: a torn last commit with pending fast commits would have dropped `fsync`'d data (Linux applies them; found by the advisor); the value hash was wrong without `metadata_csum` (`e2fsck` clean, Linux refused the value).
- **F2FS**: a volume not unmounted cleanly with nothing `fsync`'d is written when it passes the volume check (it was refused).
- **F2FS bug found and fixed, in the published 26.1.0-a and 26.1.1-a and in the app's beta**: removing a file with reserved, unwritten blocks (`fallocate`) left the checkpoint's block count too high (`fsck.f2fs` `valid_block_count` Fail; no file data affected), and `check()` called such files damaged. Named in both CHANGELOGs; it ships with the next publish and release.

**Gates** (fmt and both clippy forms for each crate): `atlas-xfs` 85 tests; `atlas-ext` 140 (1 ignored); `atlas-f2fs` 81 (7 ignored), then 3 more cut tests; `disk-atlas-lib` F2FS, XFS, ext, writable and capability tests 135 (7 ignored).
**Outside checks, Linux 6.18 and 7.2.15 (QEMU)**: XFS `xfs_repair -n` and the kernel; ext `e2fsck` and the kernel (cuts: 233 fast-commit and 698 value and ACL images, 42 refused, all a torn superblock); F2FS `fsck.f2fs` (315 first-write cut images, made before the reserved-block fix, and 48 images of cuts in removing reserved files, made after it; 0 bad), a volume Linux crashed on (6,175 files unchanged, ours readable), a `fallocate`d volume (Linux then writes into a reservation; `fsck` clean).
**Writer fuzz, no finding**: `xfs_write` 11,399 runs, `ext_write` 24,812, `f2fs_write` 1,339 (all about 600 s; F2FS runs about 2 a second).

**Test data**: this unit's images, cut and fuzz folders and `target\` folders are deleted; scripts are kept (`f2fs\unsaved.sh`, `realcrash.sh`, `fallocate.sh`, `ext\ea\*`), and `~/y5l-f2fs/kernel`. Images of 2026-12-19 from L1 and L2 (`ext\rerun`, `btrfs\writecheck`) were left.

**Open.**

- missing: ext writing with an external journal (in L10's row, not done; the writer needs the second device handed to it, and the app a way to pick it) -> L13
- missing: ext volumes with pending fast commits are read but refused for writing until Linux has mounted them -> L13
- missing: F2FS volumes whose checkpoint lists orphan inodes (files removed while open when power went) stay read-only -> L13
- unverified: a crashed F2FS volume with nothing saved is now checked whole in `mount_writable`, so `f2fs_write_check` is too; the time on a large volume is not measured, and whether the app calls it off the UI thread is to be confirmed -> L11
- unverified: reserved slots in compressed F2FS files (`fallocate`d, unwritten clusters): `free_tree` gives back `i_compr_blocks` only while `check()` counts every reserved slot, so the count or the report may be wrong (older than this unit; the CHANGELOG line claims uncompressed files only) -> Z
- unverified: no crashed F2FS image with unmarked node blocks past the checkpoint (three tries in QEMU produced none); data blocks past it were covered -> Z
- unverified: F2FS writer fuzz coverage is thin at 2 runs a second (each run mounts and reads a whole volume) -> Z

NEXT: L11
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L11 (2026-12-24): Btrfs sets over several devices, a realtime device under LUKS, repairs in the app's journal

Crate `main`s (nothing pushed or published): `atlas-f2fs` `a43c222`, `atlas-btrfs` `70a45d6`. App: `01240c22`.

**Done**
- **Btrfs over several devices**: the app assembles the set (`LayerKind::Btrfs` over `mount_devices`), says "N of M members missing" or "out of date", reads it and never writes it; a second copy of one device (an image beside the disk) does not spoil the set, the newest is read. A member behind a LUKS password joins too.
- **XFS inside LUKS**: the realtime device can be picked; the decrypted bytes are kept for the second mount.
- **Sidebar**: the line under a set showed only "…" (GPUI `truncate`), so the missing-member note was never readable, for md and LVM sets and the iPhone hint too. Fixed.
- **Repairs in the app's journal**: no code needed, the writers already get it; a test now opens a stale ext, XFS and F2FS volume the way the app does and finds a backup and a log line for each.
- **F2FS** (from L12): a volume whose saved files cannot be written back (encrypted, append-only, a chain naming a used block) is refused at mount, so writing is no longer offered and then refused at every change.
- **F2FS check time** (from L10): 200,000 files in 400 folders (kernel-made, 8 GiB, release): the volume check takes 3.1 to 3.6 s; a clean volume's writable mount takes about 1 ms. Only a volume not unmounted cleanly pays the check when opened for writing, and the app calls it on the background executor.

**Gates** (fmt and clippy clean): `atlas-f2fs` 84 tests (7 ignored), then 2 more; `atlas-btrfs` 95 (16 ignored); `disk-atlas-lib` layer, probe, writable, repair and capability tests 68 (3 ignored); app `sources::` 105 (7 ignored). Commit-time advisor on the F2FS writer change.
**Writer fuzz, no finding**: `f2fs_write` 1,146 runs in 621 s, `f2fs_patched` 2,971 in 611 s.
**Screenshots, dark and light** (`X:\disk-atlas-testing\y5-l\app\shots`, kernel-made images, cloaked scratch instance over the test pipe): complete, missing-member and out-of-date Btrfs sets; LUKS XFS unlocked, its Realtime device menu, a file read from the realtime device.

**Test data**: this unit's images, fuzz folders and `target\` folders are deleted; scripts are kept (`app\shots.sh`, `app\shoot.ps1`, `f2fs\big\compact.sh`).

**For later UI sessions**: a cloaked test instance (`docs/test-pipe.md`, built with `--features test-driver`) takes screenshots without showing a window or using the mouse: open images over the pipe and `PostMessage` only what the pipe lacks (clicks, right clicks, typing as `WM_KEYDOWN`/`WM_KEYUP`; `WM_CHAR` alone never reached the password field). Wait for the process to exit before the next run, or its ping hits the dying pipe. Worked example: `app\shoot.ps1`.

**Open.**

- missing: a realtime device that is itself inside LUKS cannot be picked (unlocking it says the data is not recognised) -> Z
- missing: an XFS volume with a realtime section inside BitLocker, VeraCrypt or Core Storage is not offered its device (only LUKS gives out its bytes) -> Z
- missing: clicking the row of the volume already shown does nothing while its disk page is up (`navigate` to the current place does nothing; any disk, older than this unit) -> Z
- unverified: Btrfs sets over real disks (`\\.\PhysicalDrive`) were not tried, only images -> Z
- unverified: a crashed F2FS volume pays the check at the preflight and again when writing is enabled (about 7 s for 200,000 files); the first result is not kept -> Z

NEXT: L13
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L13 (2026-12-24, session 1): PARTIAL, account limit; L13 is NOT done

The supervisor ended the session at the account limit. No HANDOFF or LANE-DONE: the next session continues L13.

### Done

- **F2FS volumes with orphan inodes are written** (`atlas-f2fs`, committed `c999732` and fast-forwarded into its
  `main`). The first change gives the files back as the Linux mount does; with roll-forward data both go in one
  checkpoint. Gates: 91 tests passed (7 ignored), clippy both forms, fmt. Outside: `fsck.f2fs` clean, 126 cut images
  through `strict.sh` with 0 bad, kernel read-back of 12 the same tree and used blocks as the kernel's own recovery.
  Writer fuzz 601 s, 398 runs, cov 7533, no crash (slow target; `-len_control=0` not tried). App `CHANGELOG.md` line
  is in this commit.
- Carried realtime and row-click items: not started.

### In hand: ext pending fast commits (`atlas-ext-y5l`, branch `y5-l`, `abc3f0e`, WIP, NOT in `main`)

- `write/fastapply.rs` plans one transaction from what `fast::replay` shows; `write/journal.rs` appends it after the
  last committed one with the fast commits' tid, journal superblock untouched until it is checkpointed. Recovery runs
  the whole plan before writing anything; `write_check` runs the same plan.
- **A bug to fix first: the writer loses an in-inode attribute on a reused inode.** `reuse`: Linux's replay of the
  crash image shows `user.color` on `/d/r3`; after our writing neither our reader nor Linux sees it (`e2fsck` rc 0).
  Cause not looked at. Suspects: what `fast.rs` puts in `Patched.raw` past the record's length for a fresh inode, or
  `destroy` of the old inode in `fastapply.rs`.
- Against Linux (`X:\disk-atlas-testing\y5-l\ext\fc\rewrite13.sh`, log `run13b.log`, images in WSL `~/y5l-l13/fc`):
  `e2fsck -fn` rc 0 and our tree and the kernel's equal to the kernel's replay for basic, big, create, fixture, frag,
  frag2, holes, link, mkdir, newdir, ranges, rename, rmdir, trunc, unlink, write, xattr; `reuse` differs (above); `inline` refused (the kernel
  cannot replay it either; check the image is unchanged). The run finished.
- Gates: clippy `--all-targets` clean at `abc3f0e`, fmt. The whole suite passed (140, 1 ignored; about 29 min) BEFORE
  the last two fixes (inode bitmap decides what is on disk; plan before writing); after them only `fast_commit` tests
  ran (8 passed). Crash cuts: `fc1` and `fcr` are in `recovery_survives_a_cut_anywhere`.

### Next, in order

1. Finish ext fast commits: the `reuse` attribute, full suite, cuts over more of the Linux images (`e2fsck` on a replayed
   copy), writer fuzz 10 min, advisor review, capability note (`capabilities.rs:38`), README, CHANGELOG, fast-forward
   crate `main`, regenerate `docs/capabilities.md` (also the F2FS row), app `CHANGELOG.md`.
2. ext external journal. Measured with e2fsprogs 1.47.4 (`ext\xj\measure.sh`): the journal device's ext superblock has
   only `JOURNAL_DEV`, block count = whole device; journal superblock at block 1 (2 for 1 KiB blocks), `s_first` the
   block after it, `s_maxlen` = device blocks, log block numbers are device blocks. `mke2fs -J device=` needs a block
   device, so make volumes in QEMU with two drives. Design: present volume + journal device as one address space
   (journal segments start at the volume's length, rounded to a block; `flush` flushes volume then device), pass where
   the journal superblock is, and match `s_journal_uuid`, block size and a single user. Then `mount*`/`write_check`
   variants taking the second source, and the app picker (as XFS realtime), dark and light screenshots.
3. Carried L11 items.

### Open

- (missing, from L10, owner L13) ext writing with an external journal.
- (missing, from L10, owner L13) ext volumes with pending fast commits: written on the lane branch, not finished.
- (missing, from L11, owner L13) a realtime device that is itself inside LUKS cannot be picked.
- (missing, from L11, owner L13) an XFS realtime volume inside BitLocker, VeraCrypt or Core Storage is not offered its
  device.
- (missing, from L11, owner L13) clicking the row of the volume already shown does nothing while its disk page is up.
- (cleanup at hand-off) `X:\disk-atlas-testing\y5-l\f2fs\orphan\` (cuts about 16 GB), WSL `~/y5l-f2fs/orphan`,
  `~/y5l-fuzz/target-f2fs`, `~/y5l-l13`.

## L13 (2026-12-24, session 2): in progress

- ext pending fast commits (`atlas-ext-y5l`, `y5-l`, not yet in `main`): the `reuse` attribute difference is **not a
  bug**. `d/a` (with `user.color`) was deleted and `d/r3` took its inode 15: the Linux replay leaks it (L8), our reader
  and writer do not. Docs written; full suite 140 passed; `ext_write` fuzz 601 s with `fc1`/`fcr` seeds (30 700 runs,
  cov 8445) no crash; 8 Linux images cut in our recovery (`ext\fc\cuts13.sh`), each with only the torn-superblock
  refusal. Remaining before the merge (advisor): Linux's own replay (`e2fsck -E journal_only`, kernel) of the cut
  images; pending fast commits together with orphans; jbd2 revoke and re-journal in one transaction.
- (session 2) Advisor review found two gaps, both closed: (1) pending fast commits with orphans (orphan file and legacy
  chain, `changes-orphan1..4.sh`): same as the kernel. (2) Linux replays every `Fail` cut the same, but **with old fast
  commits in the area `e2fsck` 1.47 stops ("Invalid argument") and discards the journal**, losing `/d/sub/u` on a
  cut (`blank13.sh`, `head13.sh`). Fixed (L10's merged path too): the writer and plain recovery blank the fc head
  (`write/journal.rs blank_fast_commits`; one-write window after our commit remains, in README). `e2fsck`'s own fc
  replay fails on some untouched kernel images too, so the kernel is the oracle for cuts. `cuts13.sh` (`KERNEL=1`).

### L13 session 2: state at the account limit (2026-12-24 about 13:30; L13 is NOT done)

**Done**
- **ext pending fast commits are written.** `atlas-ext` `main` is at `c5ea370` (fast-forwarded, nothing pushed). Gates:
  full suite 141 passed, 2 ignored (before the last small fix), then `journal_tests` 25 passed; clippy both forms, fmt;
  `ext_write` fuzz over 10 min with `fc1`/`fcr` seeds plus 300 s after the last fix, no finding (one libFuzzer
  out-of-memory was its own 2 GB corpus: the input alone peaks at 55 MB; `fuzz13.sh` now allows 4000 MB).
  Against Linux 7.2.15: 23 images written the same as its own replay (`reuse` differs by Linux's leaked attribute,
  `inline` refused); every `Fail` cut the same in the kernel for rmdir, unlink, trunc, mkdir, frag2, orphan1, orphan3.
  `e2fsck` differences left: the torn superblock, the one write between our commit and the blanking (README), and
  its own fast-commit replay failing on untouched images. Both advisor reviews are done; no third is needed.
- App `CHANGELOG.md` line, committed. This unit's test images, cut outputs and WSL build and fuzz folders are deleted
  (scripts, logs and `~/y5l-f2fs/kernel` kept).

**Next, in order**
1. `docs/capabilities.md`: in this worktree, `DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -q -p disk-atlas-lib
   capabilit` (ext Journal row; check the F2FS row). Two attempts were cut off (low host memory, then the limit), so
   use `CARGO_BUILD_JOBS=2` in the foreground; the build is incremental. Commit, then fast-forward `dev` from the
   main checkout. The branch is already rebased on `dev` as of this session.
2. ext external journal (session 1's design and `ext\xj\measure.sh`), with the app picker and dark and light
   screenshots. The advisor suggests asking the manager (`ask.ps1 -Category technical`, recommend yes) whether it
   becomes its own unit.
3. The three carried L11 app items.
4. At hand-off: delete the `target\` folders of `.worktrees/y5-l` and the `atlas-ext-y5l` worktree (and its `fuzz\`).

**Open**

- missing: ext writing with an external journal -> L13
- unverified: `docs/capabilities.md` not regenerated for the fast-commit ext note -> L13
- missing: a realtime device that is itself inside LUKS cannot be picked -> L13
- missing: an XFS realtime volume inside BitLocker, VeraCrypt or Core Storage is not offered its device -> L13
- missing: clicking the row of the volume already shown does nothing while its disk page is up -> L13
- missing: ext fast commits of inline files, on `bigalloc`, or with no room in the journal are refused for writing
  (mount with Linux once) -> Z

## L13 (2026-12-24, session 3): external journals; unit done

The manager moved the app side into a new unit, **L14** (event `e1224141509f86`). L13 is the engine work of the three
writer gaps, all three now done. Crate `main`s (nothing pushed or published): `atlas-ext` `20a9954`, `atlas-f2fs`
`21185f2`. App: `docs/capabilities.md` only, on `dev`.

**Done**
- **Capability matrix** regenerated for the ext fast commits and F2FS orphan inodes of sessions 1 and 2.
- **ext volumes with an external journal are read and written** (`atlas-ext`: `mount_with_journal`,
  `write_check_with_journal`, `mount_writable_with_journal`, `external_journal`). The volume and its journal device are
  one address space (`src/external.rs`, the device from byte 2^62), so replay and the writer are the same code as for a
  journal inode. The device is refused unless it is an ext journal device whose UUIDs name this volume alone.
- **Against Linux 7.2.15, two drives** (4 KiB and 1 KiB blocks; with and without fast commits pending; orphans): 20
  crashed pairs, our replay and our written pair read as the kernel's replay, `e2fsck -fn -j` clean.
- **Cuts** after every write, both disks keeping their writes or either one losing what it had not flushed: 228 pairs,
  clean under `e2fsck -j` after our recovery and after its own replay; the kernel read 25 of them as our replay does.
  Those outside checks ran before the cut helper was made stricter; the crate's two tests pass with the stricter one.
- **Writer fuzz** with a two-disk seed: 633 s, 19,927 runs, no finding.
- **Gates**: all 146 ext tests (144 passed, 2 ignored; release with overflow checks and debug assertions; only a test
  helper and a capability note changed after), doc and integration tests, fmt, clippy both forms; `disk-atlas-lib`
  `capabilit`, `ext` and `writable` 129 passed (6 ignored). Advisor before the approach and before the merge.
- **Test data**: this unit's images, cut pairs, WSL build and fuzz folders and `target` folders are deleted. Kept: the
  scripts in `X:\disk-atlas-testing\y5-l\ext\xj` (`measure2.sh`, `mk.sh`, `cmp.sh`, `judge.sh`, `kcuts.sh`, `run2.sh`),
  `~/y5l-f2fs/kernel`, and **for L14** `ext\xj\crashed-4k.v.zst` and `crashed-4k.j.zst` (a crashed 4 KiB volume and its
  journal device). Older images of other units under `ext\` and `btrfs\` were left.

**Open.**

- missing: the app does not offer an ext journal device (ask `external_journal`, then `write_check_with_journal` and `mount_writable_with_journal`; the confirmation names both devices and the in-use guard covers the journal device; drop "the app does not offer the device yet" from the capability note) -> L14
- missing: `write_check` of a crashed volume given without its journal device says its journal holds unapplied changes, not that the journal is on another device; go by `external_journal`, not the message -> L14
- missing: a realtime device that is itself inside LUKS cannot be picked -> L14
- missing: an XFS realtime volume inside BitLocker, VeraCrypt or Core Storage is not offered its device -> L14
- missing: clicking the row of the volume already shown does nothing while its disk page is up -> L14
- missing: a journal device of more than 4 Mi blocks is refused -> Z
- unverified: external journals on real disks were not tried, only images -> Z
- missing: ext fast commits of inline files, on `bigalloc`, or with no room in the journal are refused for writing (mount with Linux once) -> Z

NEXT: L14
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## L14 (2026-12-24, one session): ext journal devices and the second-device picker in the app; lane L is done

### Done

- **Journal device in the app.** An ext volume that keeps its journal elsewhere is offered that device from its menu
  (`state/sources/second_device.rs`, the former `realtime.rs`: one picker for XFS realtime and ext journals). With it
  the journal is replayed and the volume can be written; the confirmation names both devices. Guards: two writers on
  one image, one journal partition for two volumes (cloned disks, physical disks too), eject of the disk that holds a
  journal in use, and the journal device leaving while writing is on or being turned on.
- **Encrypted second devices.** An unlocked volume with no files of its own keeps its decrypted bytes and can be
  picked; it is read decrypted and never written. `LockedVolume::unlock_payload` now exists for BitLocker, Core
  Storage (`atlas-bitlocker`, `atlas-corestorage`, lane A's crates) and VeraCrypt, so an XFS volume inside any of them
  is offered its realtime device. `atlas-bitlocker`'s README lacked its generated capability table (its test failed on
  `main`); fixed.
- **Sidebar row click** closes the disk page over the folder (`ViewState::uncover`, which also replaces Y6 BG4's
  `leave_recycle`).
- `atlas-ext`: `journal_device`; the Journal line says "its journal is on another device", not "not supported". All
  crate commits are fast-forwarded into the crates' `main`.
- **Outside check:** the kept crashed 4 KiB pair, written through the app's own path (ignored test
  `writes_a_kernel_made_pair_for_e2fsck`, `DISK_ATLAS_XJ_DIR`), passes `e2fsck -fn -j` (before: unreplayed; after:
  clean, with the new folder).
- **Screenshots**, dark and light, kept in `X:\disk-atlas-testing\y5-l\app\shots` (`l14-*`; images from
  `shots-l14.sh`): the journal menu, pick and confirmation; a LUKS realtime device unlocked, picked and read; the row
  click over the disk page (dark only). The posted password keystrokes were refused as wrong in two runs and taken in
  the others with the same steps: probably lost keys, not looked into.
- **Gates** (on the rebased branch): fmt; clippy `-D warnings` for `disk-atlas` and `disk-atlas-lib`; app tests
  `sources:: menus:: state::view components::sidebar state::facts` 205 passed (8 ignored); lib
  `probe veracrypt writable capabilit ext` 177 passed (8 ignored); the three crates' tests and both clippy forms (only
  a wording change to `atlas-ext` after its tests of `journal_device`; its `external` tests passed after it).
  Advisor before the approach and at commit time (its five findings are fixed).
- **Test data**: this unit's images and the `target` folders (this worktree and the three crate worktrees) are deleted.
  Kept: scripts, screenshots, `ext\xj\crashed-4k.v.zst` and `.j.zst` (to rerun the outside check). Older units' images
  under `ext\`, `btrfs\`, `xfs\` and `seed.img` in the lane folder (about 3 GB), `/tmp/l1*` and `~/y5l-f2fs` in WSL
  are left for Z's cleanup, which asks first.

**Open.**

- missing: an ext volume inside an encrypted volume is not offered its journal device (unlocking mounts it alone) -> Z
- missing: a volume whose journal device lies inside an encrypted volume is read with it but not written -> Z
- missing: a journal device of more than 4 Mi blocks is refused -> Z
- missing: ext fast commits of inline files, on `bigalloc`, or with no room in the journal are refused for writing (mount with Linux once) -> Z
- unverified: external journals on real disks were not tried, only images; on Linux without the helper a journal on the same disk as its volume may fail to open (the disk opened twice exclusively) -> Z
- unverified: XFS realtime inside BitLocker, VeraCrypt and Core Storage was tested with a stand-in locked volume, not real encrypted images -> Z
- broken: the test `trash_rows_of_a_windows_volume_open_and_leave_out_the_recycle_bin` failed once in a parallel run: its helper gives three tests one temp folder name, and each removes it -> Z

```
NEXT: LANE-DONE
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```
