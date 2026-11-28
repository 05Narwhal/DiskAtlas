# Lane H progress (Y2)

Worktree `.worktrees/y2-h`, branch `y2-h-hfs`. Order: H2, H3, H1 (after U1 on `dev`), H4, H5.

## H2: HFS and HFS+ writer safety audit (2026-11-28)

**Done**

- Audit against the spec's list. Already in the X9 writers and covered by tests: hardware and software lock refusal, unclean (bit 8) refusal with the journal exception, `lastMountedVersion` `'ATLS'` / `'HFSJ'` and bit 8 cleared on the first operation and set on `close`, journaled volumes always through `journal_write`, `.journal` / `.journal_info_block` / private-directory names refused on create, counts and alternate header (the checker verifies `fileCount`, `folderCount`, `freeBlocks`, `nextCatalogID`), classic HFS: locks, unclean, embedded-HFS+ refusal (`drEmbedSigWord`), alternate MDB, `drNxtCNID` `checked_add`.
- **New in `atlas-hfsplus` (`write.rs`)**: immutable (`uchg`, `schg`) and append-only (`uappnd`, `sappnd`) BSD flags (owner and admin byte, bits 0x02 and 0x04). An item with either flag cannot be renamed, removed or overwritten; an immutable folder takes nothing in or out; an append-only folder takes new items but gives none up (`check_changeable`, `check_leaving`, `checked_name`, `do_rename` destination, `write_support` kept in step). The root's existing `.journal` and `.journal_info_block` (and the private directory) cannot be renamed, removed or overwritten (`is_system_name`, shared with `encode_name`).
- Tests (`atlas-hfsplus` `write_tests.rs`): `immutable_and_append_only_items_and_folders_are_refused_with_a_reason`, `the_journal_files_of_the_volume_are_never_changed`, `catalog_ids_stop_at_the_margin_and_never_wrap`, ignored `write_fsck_images`.
- **Partitions (`crates/lib`)**: `write_guard` refuses every write on a disk whose partition map the reader could only partly use (`Layout::Damaged`: a damaged GPT header copy, or entries dropped; a dropped entry could overlap the range). Tests: hybrid MBR never beats the GPT (the MBR's 0xAF range and the protective range are refused, the GPT's HFS partition is accepted), protective MBR with no usable GPT writes nothing, damaged primary GPT header refuses, damaged backup header with a good primary is fine (never read, never written). `writable.rs`: `writing_a_gpt_partition_leaves_the_rest_of_the_disk_alone` writes through `open_image_writable` into a GPT image and asserts every byte outside the partition (protective MBR, both headers and arrays) is unchanged. `atlas-fs-core`'s `WritableSlice` bound test is the existing `raw_images_open_whole_or_as_a_slice_and_write_through`.
- **WSL `fsck.hfsplus -fn`** (hfsprogs 540.1 in the `kali-linux` distro; run `MSYS_NO_PATHCONV=1 wsl -d kali-linux -- bash //mnt/x/disk-atlas-testing/fsck-h2/run.sh` after `DISK_ATLAS_FSCK_DIR='X:\disk-atlas-testing\fsck-h2' cargo test -p atlas-hfsplus --lib write_fsck_images -- --ignored`): images after a write session (40 files, folders, rename, remove, overwrite) on **plain HFS+ and HFSX: "appears to be OK"**. The journaled image reports 65 orphaned blocks, and the untouched fixture reports the same 65: the test volume's journal has no `.journal` / `.journal_info_block` catalog records. A fixture gap, not a writer fault; the writer adds nothing on top.

**Decisions** (for "Changes during build")

- The HFS wrapper (HFS+ embedded in HFS) is **refused**, in both writers (`atlas-hfs` refuses an embedded volume, `atlas-hfsplus` refuses a wrapped one). Respecting the wrapper means never writing across it.
- Catalog ids never wrap: the mount and every new id keep a 2^20 margin below `u32::MAX`, so `kHFSCatalogNodeIDsReusedBit` (bit 12) is never set by us; a volume that has it set is refused.

**Left from H2**

- **Journal replay before the first write** (spec: "refuse an unclean volume unless the journal replays cleanly first"). Today a journaled volume whose journal holds transactions is refused with "the journal needs replaying". Plan: at mount keep the read-only overlay; on the first operation copy each replayed patch (`JournalOverlay.patches`) to its place, flush, `JournalWriter::reset`, flush, then rebuild the volume state (split `mount_writable_with` into a re-runnable open). Not started: it needs a restructure of the mount and its own crash-point tests. Suggested as unit **H2b** after H3.
- A `.journal` / `.journal_info_block` catalog pair in the journaled test volume (`Blank`) so `fsck.hfsplus` is clean on it.
- APM disk case in the `write_guard` tests (no builder for APM in `atlas-partition`'s test util; the type names are covered by `partition_types_that_count_as_apple_hfs`).

**Advisor calls**: 2. (1) After the reading: order of work, journal replay, immutable flags, partition checks, WSL. (2) Before the commit: ready; asked to check what counts as map damage (all `damage` sites in `atlas-partition` are genuine damage, so `Damaged` stays), to fix the `run.sh` loop, to put the decisions in the spec, and to make the deferred journal replay visible to Julian.

**For H3**: its "`fsck.hfsplus -fn` accepts the image" check must use a non-journaled `Blank` (plain or HFSX), or first add `.journal` and `.journal_info_block` records to the journaled fixture; the journaled image fails `fsck` for the 65 journal blocks whatever the writer does.

**Where the code is**: the atlas crate edits are in `X:\Documents\Coding\Projects\Libraries\Rust\atlas-hfsplus` (its own repo, commit `90e238c` on `main`; every worktree builds against that one working copy). The lane branch holds `crates/lib` (`write_guard.rs`, `writable.rs`) and this file.
