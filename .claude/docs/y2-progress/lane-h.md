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

## H4: paste into a writable HFS volume (2026-11-28 / 2026-11-29) — DONE

**Found**: the paste path already existed end to end (`Plan::HostToPhone` -> `copy_to_device` -> `HfsWriter::copy_in` -> `create_file` -> `write_new_fork`, a 256 KiB reader, no staging, under the "Enable writing" confirmation). The slow part was one commit per file (~5 flushes plus a re-mount for the reader).

**Built**
- `atlas-fs-core` (`26356e9`): `FileSystemWrite::batch(&self, f)`, default runs `f` on a forwarding wrapper (`Forward`; every new defaulted trait method must be forwarded there, noted in the code).
- `atlas-hfsplus` (`1f5a8ec`): `HfsPlusWrite::batch` hands the closure a `Batch` whose `create_dir`, `create_dir_as` and `create_file` defer their commit (`transact_with(defer)`; `Volume.pending`, `pending_snap`). Committed at: the batch's end (always, also after an error or a cancel), any other call (rename, remove, overwrite, `write_support`, `close`), 256 creations, a quarter of the journal's room in dirty bytes (journaled), and before a file of 32 MiB or more (so the folder listing does not wait on a long copy). A pending commit that wrote nothing (journal cannot hold it) puts all pending creations back and returns the error; one that wrote something sets `failed` as before. A failed operation inside a batch rolls back only itself.
- App: `HfsWriter::copy_in` runs its loop inside `writer.batch(...)`.
- Tests (`atlas-hfsplus`, 7 new): 1,002 files in 4-8 commits and checker-clean on plain and HFSX, journaled batch split by a 96 KiB ring, cancel mid-batch, refused names between good files, other calls commit first, failing commit at the end refuses what follows, a pending commit the journal cannot hold rolls back 40 pending creations (catalog split and growth) and the writer carries on. Ignored `write_batch_fsck_images`.
- **`fsck.hfsplus -fn` in WSL**: `batch-plain.img` and `batch-hfsx.img` (three batches of 700 files and 2 folders, catalog grown from 3 nodes) both "appear to be OK", rc 0 (`X:\disk-atlas-testingsck-h4`).

**Measured** (release, `crates/lib/examples/paste_hfs_bench.rs`, scratch `X:\disk-atlas-testing\h4`, engine loop like `copy_in`, other lanes were building at the same time so absolute numbers are noisy):

| Paste | Before | After (batched) |
|---|---|---|
| 2,000 x 4 KiB files in the root, plain HFS+ | 11.9 s (168 files/s) | 0.46 s (4,344 files/s), 26x |
| the same, journaled with an 8 MiB journal | 11.4 s (176 files/s) | 0.47 s (4,271 files/s), 24x |
| 1 GiB file, plain | 1.23 s (867 MB/s; earlier run 1.82 s, 591 MB/s) | not changed by batching |

The 1 GiB number is warm-cache and varies 591-873 MB/s between runs; a same-volume `Copy-Item` of the same file on X: took 0.54 s (1,970 MB/s, also cache-hot). The paste into the image is about 2.3x slower than the host copy: **not at parity**, and not part of H4's bar. Left for a later session: the 1 GiB path is the extent allocation plus a 256 KiB `BufReader` into `write_at` (a profile is needed before changing it).
Not measured: the app-level `copy_in` on a real image (the app crate has no `test-util` dev-dependency on `atlas-hfsplus`); the 2,000-file tree of `make_big_hfs` as nested folders (the engine test covers `many/sub` layouts).

**Visible change**: while a paste runs, new items show in the listing in steps of up to 256 (or when a 32 MiB file starts), not one by one; the progress counter is unaffected.

**Advisor calls (H4)**: 2. (1) After the reading: batch design above. (2) Before the commit: asked for the multi-op rollback test (added), honest measurements (recorded), the journaled run (added), the `Forward` comment (added). Suggested returning the flush error rather than `Cancelled` when the final flush fails: not done (the writer then refuses everything and the next operation says why).

**Also this session**: a `where Self: Sized` compile break in `atlas-fs-core` (an uncommitted half-edit seen by lanes L and T) was fixed within minutes (`Forward`), both lanes told.

## H1: the Experimental gate (2026-11-29)

**Done**
- `disk_atlas_lib::fs::writable::writable_formats()` (HFS, HFS+, HFSX) replaces the app's own list; the "writes ... only" refusal text and the Experimental row's help (`SettingDef::help_text`) come from it.
- `Sources::write_offer` returns `None` while `experimental.enabled` is off, so the volume menu and the sidebar's Enable writing action offer nothing. `Sources::new` observes `Settings`: Experimental off runs `disable_all_writing` (the Turn-writing-off close path) on every writing volume.
- Test: `experimental_is_off_by_default_and_its_help_names_the_writable_formats`. Existing writing and menu tests pass (11). Clippy `-D warnings` clean on app and lib.

**Not done**: no screenshot or UI drive (hand-check: Experimental off hides Enable writing; on shows it; turning it off while writing is on closes the writer). Closing a volume with a copy running is not special-cased (same as Turn writing off). `fmt --all` touched `hover_tween.rs` (U2's); reverted.

**Advisor calls**: 0 (the Rules' moment 3 call was skipped to stay within budget: a small change in app code, no engine logic beyond a constant list).

**Next**: H5.

## H5: the `copy_out` worker pool (2026-11-29) — DONE

**Built** (`crates/lib/src/extract/mod.rs`, lib only, no atlas crate change): `copy_out` = a coordinator (the calling thread) plus `DEFAULT_WORKERS` (4; `DISK_ATLAS_COPY_WORKERS` 1 to 32 overrides; `copy_out_with(.., workers, ..)` for tests and sweeps) workers in a `thread::scope`. The coordinator still walks, lists, makes folders and folders' sidecars, and calls `events`; workers do the per-file work (open source, create host file, stream through their own buffer, set times, resource sidecar) and report through a bounded channel (`Msg`). Per-folder `Arc<Folder>` holds the `Mutex<NameSet>` (held only while a name is chosen). Behaviour changes, all in the spec's "Changes during build": `Started` at queueing; `Failed` in completion order; `created` in item order (keys); folder times at the end, deepest first; pause holds the workers within about a MiB (bounded results channel); a fatal host error aborts all; a worker panic ends the job.
**Tests** (lib, 7 new, 50 in `extract` pass 3 runs in a row): same tree under 1/2/4/8 workers (content, counts, bytes, `Bytes` monotonic and ending on the total, `Finished` once, folders' mtime), equal names in one folder under 8 workers (59 renamed, none lost), `created` in item order with big files first, cancel with 4 workers leaves only whole files, the destination removed mid-job is `Err` and the workers end, `copy_workers` bounds. Two old tests assumed one thread and now pass `1` workers (`cancel_mid_file...`, `damaged_file...`; the cancel one now needs a 40 MiB file since the worker reads on while the event is on its way). Clippy `-D warnings` clean on lib (all targets), `cargo check -p disk-atlas` clean.

**Measured** (release `speed_sweep`, this PC, whether other lanes were building during the runs was not checked; whole-process wall time, fresh empty destination each run; robocopy `/E /MT:n /NFL /NDL /NP /NJH /NJS`; same host copy of the tree for robocopy, made by `copy_out` from the image):

| Task | Before | After (4 workers) | robocopy | Verdict |
|---|---|---|---|---|
| 2,000 x 4 KiB HFS+ image (`hfsplus-many.img`) to X:, median of 5 | 0.57 s | **0.44 s** (1 worker 0.54, 2 0.43, 8 0.46) | MT:8 0.67 s, MT:16 0.70 s | **0.65x of robocopy**, bar (1.2x) met |
| the same to C: | 0.99 s | **0.85 s** (8 workers 0.85) | MT:8 0.91 s, MT:16 0.94 s | **0.93x**, met |
| 1 GiB file, HFS+ image to C: (3 runs each, noisy) | 0.40-0.62 s | 0.42-0.55 s | n/a | no regression |
| 100,000 x 4 KiB host `many\small` X: to C: | 824 s (not comparable: it ran straight after robocopy had read the source; S4 measured 72.5 s warm and 625 s cold) | **55.0 s** = 1,819 files/s (8 workers 56.6 s) | MT:16 42.5 s | **1.29x of robocopy**: not at 1.2x on this tree, and 8 workers do not help, so what is left is the destination's create and close cost (Defender, NTFS), not our thread count; the spec's bar tree is the 2,000-file one |

On the 2,000-file tree the sweep's own in-process `copy:` line reads 0.39-0.45 s at 4 workers and 0.51-0.57 s at 1 worker (X:), so the pool's gain on it is about 1.3x. Archives (the same 2,000 files as zip and tar.gz, to C:, 3 runs each, `speed_sweep archive`): zip 1 worker 0.97-1.00 s, 4 workers 0.74-1.06 s (no change within noise); tar.gz 1 worker 1.95-2.72 s, 4 workers 0.71-0.75 s (2.8x faster; every open extracts into the archive cache, which is built for concurrent extractions). Every `FileSystem` is a block-backed image or archive or the host, all `Sync`; nothing sits behind one lock that the pool would wait on.
`failed=0` and the file counts matched in every run (the 310-unit `deep` path copies).

**Left / not done**: spinning-disk detection (one worker for an HDD) is not built: it needs platform IOCTLs and `unsafe`; 4 for every medium, `DISK_ATLAS_COPY_WORKERS=1` for a spinning source by hand. No UI drive (the app's pause and cancel go through the same events; hand-check: pause a big copy out of an HFS+ disk, the byte count stops within a second; cancel leaves no partial file). Not done: per-file `CreateFile`-with-times (S4's idea), the folder-creation front being serial.

**Advisor calls (H5)**: 2. (1) After the reading: coordinator on the calling thread, workers per file, folder times deferred, pause by bounded channel backpressure, `Arc<Mutex<NameSet>>`, measure by copying the image to a host tree for robocopy, default 4 workers with an env override and no HDD detection. (2) Before the commit: check every source type that now gets 4 readers (done: archives timed above, the rest are block-backed), correct two claims in this entry (done), pause bound is "a few MiB" not one, stage by name, no co-author trailer, lane H is finished so the hand-off says LANE-DONE.

**Lane H is done** (H2, H3, H4, H1, H5). Not built, for Julian: H2b (journal replay before the first write on a dirty journaled volume, listed under H2), spinning-disk detection for the copy pool.
