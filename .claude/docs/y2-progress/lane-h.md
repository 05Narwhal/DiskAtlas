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

## H3: the foreign bin (2026-11-28)

**Done**

- Engine: `disk_atlas_lib::fs::bin` (`crates/lib/src/fs/bin.rs`): `trash_dir(fs) -> TrashTarget` (`Existing`, `Create { parent, steps }`, `Unavailable(reason)`; `BinKind::Mac` / `Windows`), `choose_uid_folder`, `choose_sid_folder` (the NTFS `$RECYCLE.BIN\<SID>` rule, tested on a fixture listing; nothing creates a Windows bin before Y3), `move_to_trash(fs, from, items)` (renames, makes `.Trashes` and `<uid>` first, numbers a clash before the extension, refuses `from` = the bin or `.Trashes`, and refuses moving the bin, `.Trashes` or the root). D2 calls `trash_dir` / `move_to_trash`.
- Atlas crates: `FileSystemWrite::create_dir_as(parent, name, times, owner)` in `atlas-fs-core` (default method, falls back to `create_dir`); `atlas-hfsplus` implements it (test `a_folder_made_as_an_owner_keeps_that_owner_and_mode`).
- App: Delete on a writable disk or image goes to `.Trashes/<uid>` (`HfsWriter::trash`, `PortableWriter::can_trash` / `trash`, `Explorer::trash_on_device`); Shift+Delete keeps the permanent modal; phones and cameras unchanged. A failure says why and points at Shift+Delete.
- Tests (8 in `fs::bin`): uid and SID choice with junk names, numbering and the 255-unit cut, no-bin / `.Trashes` a file / `<uid>` a file, a delete on HFS+ and HFSX (owner, group and mode of both folders, clashes `a 2.txt`, `Stuff 2`, `a 3.txt`, the guards), an existing `502` is used and no `501` is made, the host fs is `Unavailable`. Ignored `write_bin_fsck_images`.
- **`fsck.hfsplus -fn` in WSL**: `bin-plain.img` and `bin-hfsx.img` (three rounds of 20 files and a folder deleted into the bin, clashes included) both "appear to be OK", rc 0.

**Not done / left**

- No screenshot (no UI added; the change is a different action under Delete). Z's hand-check: delete a file on a writable HFS+ image, the file appears under Trash in the sidebar.
- Undo (Ctrl+Z) for a bin move is not recorded. The sidebar's Trash row of the volume is not refreshed after a move (found at mount, `sources.rs:1444` refreshes on other events).
- Two refusals say "Unsupported" (shown with the reason); a dedicated error variant is not worth it yet.

- `numbered` counts UTF-16 units of the name as given; HFS+ limits the decomposed form. A long accented name that clashes in the bin fails with an `InvalidName` error instead of getting a number (Shift+Delete still works).
- Deleting from a subfolder inside `.Trashes/<uid>` moves the item up to the bin's top level instead of deleting it for good (Z's hand-check, with the undo and sidebar-refresh gaps above).

**Commits**: `atlas-fs-core` `4dbd96f` (`create_dir_as`), `atlas-hfsplus` `a0277ba` (its implementation and test), both on `main` of their own repos; the lane branch holds `crates/lib/src/fs/bin.rs`, the app wiring, the spec lines and this file.

**Advisor calls**: 2. (1) After the reading: default trait method for the owner (never leave the shared atlas working copies red), `TrashTarget` with `Existing` / `Create` / `Unavailable`, resolve at delete time, own numbering through `check_name`, classic HFS and NTFS choices. (2) Before the commit: check all Delete entry points (the menu and command bar both dispatch `MoveToTrash`, so they reach the bin), next unit not hard-coded (U1 of Y2 is not on `dev`, so H4 next), no co-author trailer, log the two gaps above.

**Next**: H4 (paste into a writable HFS volume). H1 waits for Y2 U1 on `dev`.

## H4: paste into a writable HFS volume (2026-11-28) — PARTLY DONE, usage limit hit

**Found (no code needed for the paste itself)**: the path already exists end to end: `Plan::HostToPhone` -> `copy_to_device` -> `HfsWriter::copy_in` -> `create_file` -> `write_new_fork`, streamed through a 256 KiB reader, no staging, under the "Enable writing" confirmation.

**Measured** (release, `crates/lib/examples/paste_hfs_bench.rs`, scratch `X:\disk-atlas-testing\h4`, plain HFS+, engine-level loop like `copy_in`): 1 GiB file in **1.82 s (591 MB/s)**; 2,000 x 4 KiB files in the root in **8.4 s (238 files/s)**. The small-file cost is the per-file commit in `atlas-hfsplus` (`transact` -> `commit`: ~5 flushes plus a re-`mount` for the reader, per file).

**Plan settled with the advisor (call 1), not built**
- `atlas-fs-core`: default method `FileSystemWrite::batch(&self, f: &mut dyn FnMut(&dyn FileSystemWrite) -> Result<()>) -> Result<()>` (default `f(self)`), so the shared working copies stay green.
- `atlas-hfsplus`: `HfsPlusWrite::batch` passes a thin `Batch` wrapper whose `create_dir` / `create_file` use `transact_with(defer = true)`; `Volume.pending` counts deferred ops. Any ordinary trait call, `close`, and the end of `batch` commit everything pending (a commit already commits all dirty state). Cap by op count (~256) and, on a journaled volume, by estimated transaction size (dirty tree nodes x node size + dirty bitmap pieces) <= `room()/4`, committing *before* the next op when over. A failed deferred commit with disk touched sets `failed`; `batch` returns the closure's error first, else the commit error, else `failed`. Cancel: the cancelled file rolls back to its own snapshot, the batch end commits the finished files.
- App: `HfsWriter::copy_in` wraps its loop in `writer.batch(...)`.
- Tests wanted: many files in one batch read back plus `fsck.hfsplus -fn` (plain and HFSX); cancel mid-batch; flush failure at batch end; journal split with `limit_room`; layout `many/a` + `many/b` (1,000 each), plain and journaled; timing from an `#[ignore]` test in `hfs_writer.rs`; a plain host copy of `big.bin` on X: as the 591 MB/s reference.
- Classic HFS (`atlas-hfs`) keeps the default (per-file commit) for now.

**Left**: everything under "Plan" above (no engine or app code written yet; the atlas working copies are untouched). Only the bench example and this note are committed. Advisor calls: 1 (after the reading); moment 3 (before commit) still due for the engine change.
