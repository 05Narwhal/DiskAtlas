# Y5 lane F progress (tooling lane running lane M, branch y5-m-small)

## M1: repair inside a confirmed write, FAT (2026-12-18, closing session)

**Done (all committed; crates fast-forwarded into their `main`):**
- `atlas-fs-core` `repair.rs` (commit 32b9267): the contract, `RepairJournal` (`save` the old bytes first, `note` one line), the rule that a read-only check never repairs.
- `atlas-fat` (f859524, 7427129): the whole volume is checked at mount for writing (cross-linked chains, lost clusters, size mismatches, both FATs, FSInfo); damage is refused in words; with a journal (`WriteOptions::with_repair`) the first change frees lost clusters and corrects a stale FSInfo count, after the journal kept the sectors. Nothing is freed without a journal, when the FATs differ, or when the walk may have missed a file. `fsck.fat` oracle test on `mkfs.fat` images, a cut-during-repair test, fuzz target and seeds extended. README, CHANGELOG, capability row (`Repair inside a write`: generated images, no chkdsk run on a repaired volume).
- App (bbb85a61): `fs/repair.rs` `FileJournal` (backups under `repair-backups` in the config folder, one log line per repair), `set_repair_journal()` at start-up, FAT mounts (plain and under BitLocker) pass the journal; `docs/capabilities.md` regenerated.

**Gates this session:** atlas-fat: fmt, clippy `-D warnings` (all features and `--lib`), `cargo test` 47 passed. App: fmt, clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas` clean (one future-incompat note from `proc-macro-error2`, not ours), `repair` test passes.

**Also run this session:** rebased `y5-m-small` onto `dev` (43 commits) and re-ran the capability tests: all five pass, `docs/capabilities.md` needs no change (a stale base had made `every_proof_points_at_something_that_exists` fail on a squashfs proof; gone after the rebase). `atlas-fs-core`: fmt, clippy (all features and `--lib`), 77+2 tests clean. The `fsck.fat` oracle (`repair_an_image_from_outside`) on fresh `mkfs.fat` FAT32 and FAT16 images with a file in them: `lose` (41 clusters chained to nothing, FSInfo made stale) -> `fsck.fat -n` reports "Reclaimed 41 unused clusters" -> repair through the app's engine with a journal (mount and check 42.8 ms FAT32 / 4.1 ms FAT16 on a 64 MB image, first write 7.5 ms / 3.2 ms; notes: "freed 41 lost clusters; FSInfo said 129020 ... 128979") -> `fsck.fat -n` exit 0, no complaint. Fuzz `fat_write` (WSL, nightly): three 10-minute runs on 2026-12-16 (about 30,000 to 42,000 runs each, no crash) predate the last crate commit; a fourth 10-minute run on the final code (2026-12-18): 25,716 runs in 603 s, no crash.

**Not run:** a `chkdsk` pass on a repaired volume (the matrix row says so).

**Open.**

- missing: exFAT `RepairInWrite` (bitmap against the chains, free-count mismatch; same contract: `RepairJournal`, nothing without one, nothing on a dirty volume; then `open_exfat` in `crates/lib/src/fs/writable.rs` passes the journal as FAT does) -> M2
- missing: UDF `RepairInWrite` (stays not supported) -> M3
- unverified: Windows `chkdsk` on a repaired FAT image (the matrix row says no chkdsk run) -> Z

NEXT: M2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M2: exFAT repair inside a confirmed write (2026-12-18, session 1 of M2, cut short by the account limit)

**Done (crate `atlas-exfat`, sibling worktree `atlas-exfat-y5m`, branch `y5-m`, one WIP commit, NOT in `main`):**
- `write/check.rs`: `run` became `inspect(source, mounted, reserved) -> Inspection { report, used bitmap, unsure, other_damage }`; `check()` and `FileSystemWrite::check` use it. `reserved` clusters are claimed before the bitmap comparison (never lost). `unsure` is set when a folder could not be read in full or is longer than `MAX_DIR`, and when a chain is longer than its file. Builds; 55 lib tests pass. `Walk.system_entries` and `Inspection::is_used` are not used yet (dead-code warnings, expected).

**Design settled for the rest (modelled on `atlas-fat` f859524 / 7427129; read those diffs first):**
1. `check.rs` still to do: set `unsure` in `folder()` for (a) in-use entries after the 0x00 end marker, (b) top-level in-use entries not in {0x81, 0x82, 0x83, 0x85, 0xA0, 0xA1} and more than two 0x81/0x82 entries in all (`system_entries`), (c) extra secondary entries in a file set past stream and names that are not 0xE0 (0xE1 vendor allocation owns clusters), (d) "an empty file names a cluster". In `bitmap()` report "owned but free in the bitmap" with `self.report.add(Damage, ..)` directly so it does not set `other_damage`.
2. `write/mod.rs`: `ExFatWrite` gets `reserved: Vec<u32>` (from `reserved_clusters` in `open_checked`) and `label` (`exfat-<serial hex>`); `WriteOptions.repair: Option<Arc<dyn RepairJournal>>` and `with_repair`; `State.repair: Option<Repair{found}>`; `mount_writable` calls `examine()` after `open_checked`, before `set_dirty`: refuse (`Error::ReadOnly`, "the volume is damaged (...): run Windows' disk check on it first") if `other_damage`, or if the only damage is the unmarked kind and there is no journal. Rename `reopen` to `begin_write` (7 call sites) and run `repair()` on the first change.
3. `repair()` (needs `Bitmap::bit` and `Bitmap::pieces` made `pub(super)`): with the journal, never when `unsure` (except setting bits for owned-but-unmarked clusters, which only takes space): clear the bitmap bits of marked, unowned, unreserved clusters; zero the FAT entries of unowned clusters whose entry is `Data`/`End` (bad marks stay); set the bits of owned-but-unmarked clusters. Cap each list at 1<<20. Apply in memory, merge the touched bitmap byte ranges, read the old bytes of those pieces and of the FAT spans from the volume, `journal.save` (on error: undo in memory with the opposite `set` and `table.apply(old)`, note "repair skipped...", return Ok), then write, flush, adjust `st.used`, one `note` line. `PercentInUse` is the only exFAT "free count": `close` already rewrites it from `st.used`, so there is nothing more to repair there (say so in README and the matrix note).
4. Tests (`src/write/repair_tests.rs`, copy FAT's `Journal` helper): lost bits cleared with old bytes kept and check clean after; unmarked owned bits set; no journal or a full journal changes nothing (unmarked-only damage refused without a journal); other damage refused, nothing written; reserved clusters kept; each `unsure` case frees nothing (vendor-allocation entry, live entry past the end, tail chain); a cut during the repair leaves only leftovers (`run_crash_cuts`). Extend `fuzz/fuzz_targets/exfat_write.rs` and `src/fuzz_seeds.rs` with a journal and a lost-cluster seed.
5. Then: `capabilities.rs` row `RepairInWrite` -> `GeneratedImages` with proof `test:<name>` (FAT's wording; note "no chkdsk run on a repaired volume"; also say what the writer refuses and does: matrix coverage line asked by the plan), README + CHANGELOG, `fsck.exfat` oracle on a `mkfs.exfat` image (WSL, stdin closed; copy FAT's `repair_an_image_from_outside`), gates (fmt, clippy `-D warnings` all features and `--lib`, tests, 10 min `exfat_write` fuzz in WSL), rebase `y5-m` on the crate's `main` and fast-forward it.
6. App: `crates/lib/src/fs/writable.rs` `open_exfat` (line 224) and the BitLocker-exFAT mount (about line 625) pass the journal as FAT does (`with_repair` via `crate::fs::repair::journal()`); regenerate `docs/capabilities.md`; run the capability tests. Advisor (opus) once, at commit time, for the writer change (plan rule).

**Not run this session:** everything under 3 to 6; no gates beyond `cargo check` and `cargo test --lib` in the crate.

**Open.**

- missing: exFAT `RepairInWrite`: steps 1 to 6 above (check `unsure` triggers, `examine`/`repair`, tests, fuzz, README/CHANGELOG/matrix row, fsck.exfat oracle, app wiring, advisor call at commit time) -> M2
- missing: UDF `RepairInWrite` (stays not supported) -> M3
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image (the matrix rows say no chkdsk run) -> Z

NEXT: M2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M2: exFAT repair inside a confirmed write (2026-12-18, session 2 of M2, unit finished)

**Done.**
- Crate `atlas-exfat` (`main` fast-forwarded to 3d3d10d, from `y5-m`): `mount_writable` checks the whole volume first and refuses a damaged one. With a `RepairJournal`, the first change frees lost clusters, zeroes the FAT links of clusters nothing owns and marks used what files own but the bitmap has free, old bytes kept first. Without a journal nothing is repaired, and the last fault refuses the volume; with a journal that cannot keep the bytes, every write fails instead. Bad-marked and BitLocker clusters are never freed; nothing is freed when the walk may have missed a file. `PercentInUse` is the only free count (written at `close`, nothing more to repair).
- Fixed while doing it (check, regression test each): the up-case table was taken for one run even when its FAT chain is in pieces; a bad-marked cluster was reported lost.
- Matrix: the RepairInWrite row, and the writer's coverage (what it does and refuses) in the Create, Rename and Check notes. README, CHANGELOG.
- App: both exFAT mounts (plain and BitLocker) pass the journal. `docs/capabilities.md` on `dev` carries these rows through W1's ed3ca4b3, which regenerated the page first; my regeneration was identical and dropped out in the rebase, so 248595fb holds only `writable.rs`.

**Gates.** atlas-exfat: fmt, clippy `-D warnings` (all features and `--lib`), `cargo test` 65 passed (7 ignored). App: fmt, clippy `-D warnings` for `disk-atlas-lib`, tests `writable`, `repair`, `exfat` (32 passed) and the 7 capability tests (again after the rebase on `dev`). The `disk-atlas` app crate was not built (no change in it). A throwaway test ran one repair through the app's exFAT mount with a `FileJournal` (backup file and log line appeared), then was removed. Fuzz `exfat_write` (WSL, nightly): 115,124 runs in 602 s, no crash; only note text changed in the source after it started.

**Oracle** (`repair_an_image_from_outside`, 64 MB `mkfs.exfat` image, exfatprogs 1.4.5). Unmarked cluster: `fsck.exfat -n` reports it and exits 4, clean after our repair. `fsck.exfat -p` changes exactly one byte, the bitmap bit (despite its prompt saying "Truncate"), so our repair is the checker's own fix. Lost clusters: `fsck.exfat` does not look for them (`-n` calls the image clean before the repair, `-p` changes nothing), so there it only confirms the result; only our check sees the fault. Freeing them is `chkdsk /f`'s fix and is named in the Rules. Mount and check 5 to 10 ms, first write with the repair under 4 ms on that image (a few files).

**Open.**

- missing: the write preflight (`write_check`) of FAT and exFAT skips the whole-volume check, so the app can offer Enable writing on a volume the mount then refuses as damaged (with the reason) -> M4
- missing: UDF `RepairInWrite` (stays not supported) -> M3
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image (the matrix rows say no chkdsk run) -> Z

NEXT: M3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M3: UDF (2026-12-18, session 1 of M3, paused by the manager)

**Done (crate `atlas-udf`, sibling worktree `atlas-udf-y5m`, branch `y5-m`, commit 6a26be5, NOT in `main`):**
- Refusal of an unclosed or damaged UDF volume for writing: `write/mount.rs` has `forbidden()` and `damaged_descriptor()`, so a volume left open by another system, a damaged integrity descriptor, a damaged file entry or a bitmap/space finding is `Error::ReadOnly` (was `Unsupported`) at `write_check` and at the first write; `write/vat.rs` `mount_append` likewise. Doc of `mount_writable` corrected (write-once and virtual partitions refused).
- Tests in `write/tests.rs`: `refused()` helper (both `write_check` and `create_dir` give `ReadOnly`, image bytes unchanged), `a_volume_left_open_by_another_system_is_refused` (rewritten), `a_volume_with_a_damaged_entry_or_bitmap_is_refused`, `a_damaged_integrity_descriptor_is_refused_at_the_mount`.

**Gates:** `cargo test --lib` (CARGO_BUILD_JOBS=2): 91 passed, 1 failed, 12 ignored. The failure is the timing test `tests_ops::creating_many_files_with_data_is_not_quadratic` (300 creates 0.215 s, 2400 took 8.4 s) while the machine was short of memory and the run took 756 s; not touched by this change, to be re-run on a quiet machine. fmt and clippy not run yet.

**Not done:** writer coverage clarified in the capability matrix (in-place, VAT, sparable, which revisions); compatibility with media written by Windows, macOS and Nero-style tools from images; re-running the `implemented` or `release.md`-only cells for UDF, FAT and exFAT; README, CHANGELOG; fmt, clippy `-D warnings` (all features and `--lib`); fuzz; rebase of `y5-m` on `main` and fast-forward; the app side (capability page regenerated, `y5-m-small` rebased on `dev` and fast-forwarded as the supervisor asked); the advisor call at commit time.

**Open.**

- missing: M3 remainder, the "Not done" list above (matrix coverage, Windows/macOS/Nero-style image compatibility, re-run of implemented cells, README/CHANGELOG, fmt/clippy, rebase and fast-forward of the crate and of `y5-m-small`, advisor call) -> M3
- unverified: the timing test `creating_many_files_with_data_is_not_quadratic` failed under memory pressure, re-run on a quiet machine -> M3
- missing: UDF `RepairInWrite` (stays not supported; nothing was built for it) -> M3
- missing: the write preflight (`write_check`) of FAT and exFAT skips the whole-volume check -> M4
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image -> Z

NEXT: M3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M3: UDF (2026-12-19, session 2 of M3, stopped by the supervisor at the account limit)

**Done (crate `atlas-udf`, worktree `atlas-udf-y5m`, branch `y5-m`, all committed, NOT yet in `main`):**
- **Data-loss bug found and fixed:** a volume where two files share a block (bitmap agreeing) was accepted for writing, in place and on VAT discs; removing or overwriting one would free the other's blocks. `Scan` now claims each block once (`write/scan.rs`, `Marks::claim`), so `write_check`, the first write, `mount_append` and `check` all see it; `check_append`'s second pass is gone. Tests: `a_volume_with_two_files_on_one_block_is_refused` (failed before the fix), and `two_files_on_one_data_block_fail` now also asserts `ReadOnly` from `mount_append`.
- **Images other tools wrote** (`src/tests_compat.rs`, ignored tests, images under `X:\disk-atlas-testing\y5-f\udf-compat` and `udf-kernel`, not in the repo): Windows IMAPI2 1.02 to 2.50 (plain, one bridge) and `genisoimage -udf` (plain, bridge) read back byte for byte and are refused for writing with nothing written; with `-J` genisoimage stores names cut at 64 characters and the kernel reads the same. Kernel-written symlinks and a sparse file read right; that volume passes `write_check`. `genisoimage -udf` stood in for Nero-style tools; no real Nero or ImgBurn image, and no macOS-written disc, was tried.
- **Matrix and docs:** UDF Browse, ReadData, SparseFiles, SymLinks and the in-place write cells are `real images`; VAT, sparable and append stay `generated images`; coverage, revisions and refusals are in the notes, README ("What it has been tried on") and CHANGELOG. 2.60 in place is accepted but no rewritable 2.60 volume can be made here (mkudffs and Windows 11 cannot).
- **RepairInWrite (carried from M1 and M2): closed**, it stays not supported and the cell note says what is refused instead.
- **Known limit (manager decision e12191812266ff):** a cut during a rename or move can leave a file under both names; named in the crate's limits. My premise there was wrong (no intent record is needed, see Open); correction sent as e1219181658d00, not answered yet.
- **Cells re-run for UDF, FAT, exFAT** (Linux checkers only, `chkdsk` not run this session): `check-linux.sh` on outside images FAT 3/3, exFAT 3/3, UDF 79/79 (with read-back); crash cuts FAT 18/18, exFAT 10/10, UDF 226/226. Every `release:` cell held; FAT and exFAT needed no matrix change.

**Gates:** on the final code: fmt, clippy `-D warnings` (all features), kernel and foreign-image tests, capability test. Full `cargo test` 93 lib tests passed after the `Scan` fix (the timing test that failed last session passes). `clippy --lib` clean on the final writer code. Fuzz: two 10-minute runs on the final code (`/tmp/udf-final-udf_write.log`, `/tmp/udf-final-udf_append.log` in WSL, `-len_control=0`) were still running at this entry, no finding so far; earlier today `udf_write` 13,717 runs at `lim: 4096` and `udf_append` 93,433 runs, both without finding.

**Not done (next session, landing only):**
1. Read the two fuzz logs' `Done` lines (rerun if missing).
2. `git -C X:\Documents\Coding\Projects\Libraries\Rust\atlas-udf merge --ff-only y5-m` (run from the main checkout; `git rebase main` in the worktree first).
3. In `y5-m-small`: rebase on `dev`, regenerate `docs/capabilities.md`, run the capability tests, `cargo test -p disk-atlas-lib udf` and `a_copy_that_reads_back_wrong_stops_and_names_the_file` (in the background: a build took more than 10 minutes), commit, fast-forward `dev`.

**Open.**

- missing: landing of UDF (crate into its `main`, `docs/capabilities.md`, app UDF tests, `dev` fast-forward), steps above -> M3
- missing: UDF replay could drop the second name a cut file rename leaves, as it does for folders (signature: link count 1, two names, volume left open by us); a known limit by e12191812266ff unless the manager answers e1219181658d00 with a unit -> Z
- missing: the write preflight (`write_check`) of FAT and exFAT skips the whole-volume check -> M4
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image -> Z
- unverified: no UDF disc written by macOS or by real Nero or ImgBurn tried (for the no-Mac list) -> Z

NEXT: M3
MODEL: sonnet   ADVISOR: opus   EFFORT: medium

## M3: UDF landed (2026-12-19, session 3 of M3)

**Done:** both fuzz runs of the previous session finished clean on the final code (`udf_write` 13,392 runs, `udf_append` 81,250 runs, 601 s each, exit 0). `atlas-udf` `y5-m` rebased on its `main` (nothing to do) and fast-forwarded: `main` is at e26c31a. App: `y5-m-small` rebased on `dev`, `docs/capabilities.md` regenerated (UDF rows and the sibling crates' changes), `Cargo.lock` follows the path crates (crc-fast from atlas-btrfs). Capability tests 7/7, `cargo test -p disk-atlas-lib --lib udf` 5 passed (1 ignored), `a_copy_that_reads_back_wrong_stops_and_names_the_file` in `-p disk-atlas`.

**Open.**

- missing: UDF replay could drop the second name a cut file rename leaves, as it does for folders (signature: link count 1, two names, volume left open by us); a known limit until then -> M4b
- missing: the write preflight (`write_check`) of FAT and exFAT skips the whole-volume check -> M4
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image -> Z
- unverified: no UDF disc written by macOS or by real Nero or ImgBurn tried (for the no-Mac list) -> Z
- unverified: UDF `RepairInWrite` stays not supported (carried from M1 and M2; the cell note says what is refused instead), whether that is acceptable to Julian -> hand-check

**Landed.** `dev` was ahead by W3 part 2 (only `lane-w.md` changed, so the regenerated `capabilities.md` and `Cargo.lock` stand); `y5-m-small` rebased and fast-forwarded into `dev` at 4928b458. `atlas-udf` `y5-m` is an ancestor of its `main` (e26c31a). The cut-rename item is owned by M4b (manager, e1219191305bbe). The `-> M4` item is M4's own `write_check` gap, next to its `health()` verdicts.

NEXT: M4
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M4: the P5 additions for FAT, exFAT, UDF (2026-12-19, session 1 of M4, unit finished but for the final fuzz run)

**Done (crates `atlas-fat` fda7eeb, `atlas-exfat` 2562545, `atlas-udf` d2baf49, all fast-forwarded into `main`):**
- `capabilities()` (`Some(&CAPABILITIES[0])`), `volume_uuid()`, `health()` and `identity()` on every read and write mount of the three crates; UDF also `link_count()` (the file entry's stored count; FAT and exFAT have no hard links, so the default `None`).
- **health**, one decision per crate shared with the write mount's refusal (`src/health.rs`): FAT and exFAT: a medium shorter than the volume (`ErrorsRecorded`), a FAT32 version or active second FAT / TexFAT (`ReadOnlyFeature`), dirty marks in the boot sector or the FAT (`Dirty`), exFAT medium failure (`ErrorsRecorded`); the first the mount checks is the verdict. UDF: write-protect flag and partition access types (`ReadOnlyFeature`), a damaged integrity descriptor (`ErrorsRecorded`), a volume another system left open (`Refused(Unfinished)`, as the plan said), one Disk Atlas left open (`Unfinished`, `AllowedAfterReplay`); what the writer does not build (write-once partition, revision above 2.60, strategy 4096, partition tables or no bitmap, a chain of integrity descriptors, a newer min-write revision) is `Unknown`, and the mount says `Unsupported` from the same functions (`health::unsupported`, `Lvid::peek`). A write mount's own `health()` is clean once mounted (UDF: until another system's open state, before the first write). A test per verdict: the read mount says it, then the write mount and `write_check` do it (`ReadOnly`, same words).
- **identity** (advisor: must answer from memory): FAT read mount: `id` = serial, size, cluster size; `change` = mix of the FAT from the third entry (the dirty mark is left out; first and last 64 KiB of a FAT over 64 MiB, untested branch) and the root folder's first 16 KiB read at mount, made on first call. exFAT read mount: bitmap (both ends past 1 MiB) and the root's first 64 KiB, made at mount. UDF: volume set and logical volume identifiers and block size; integrity descriptor time, unique ID, counts, and a VAT's length and entry block; the write mount answers live from the descriptor in memory. **FAT and exFAT write mounts report `None`** (the volume changes under them). A change that touches only a subfolder file's content in place is not seen; said in each crate's limits.
- `volume_uuid`: FAT and exFAT `Serial32` (shown `1234-ABCD`), none without an extended boot signature (FAT); UDF `Serial64` from the first 16 hex characters of the volume set identifier (the fs-core doc lists UDF under `Uuid`; a 64-bit value cannot be one honestly), none when they are not hex.
- **The write preflight (open item from M2 and M3):** `write::write_check_with(source, options)` in `atlas-fat` and `atlas-exfat`; `write_check` now also walks the volume as the mount does, so the app no longer offers Enable writing on a volume the mount then refuses as damaged (same words, tested). The app's `fat_write_check` and `exfat_write_check` pass the repair journal. Cost: the whole-volume check at preflight (the mount's own: 4 to 43 ms on a 64 MB image, measured in M1); not re-measured on a large volume. `read_check` is blocking and was already reading the disk; I did not check which thread calls it.
- Carried items: **FAT 8.3-only (Q1)**: closed by explanation, not by a check: nothing on a FAT volume says its readers lack long names, and the writer always writes the long entries beside the alias (an 8.3-only reader sees the alias); crate limit and `name_rules.rs` note reworded. **Saved index for FAT, exFAT, UDF (A5):** `search::run_job` loads a saved index for any volume that has an identity, so FAT and exFAT read mounts now save and reload one (test `fat_and_exfat_save_an_index_and_load_it_back`); UDF: not tried in the app (the crate's `test_image` volumes have no integrity descriptor, so the test uses crate tests on `mkudffs` and Windows images for identity).
- Fuzz targets: the three mount targets call `identity`, `volume_uuid`, `health`, `link_count`; `fat_write` and `exfat_write` call `write_check_with`. App: `docs/capabilities.md` regenerated (limits of the three crates).

**Gates:** crates: fmt, clippy `-D warnings` (all features and `--lib`), `cargo test --lib`: FAT 59, exFAT 76, UDF 105 passed; capability tests of each crate. App: fmt, clippy `-D warnings` `disk-atlas-lib --all-targets`, tests `capabilit` (7), `writable` (29), the index test. The `disk-atlas` app crate was not built (no change in it).

**Advisor (opus, commit time):** found identity doing I/O on every call, UDF health saying Allowed where the mount says Unsupported, a stale VAT marker; all fixed above.

**Not run: the 600 s fuzz on the final code** (`fat_mount`, `exfat_mount`, `udf_mount`, `fat_write`, `exfat_write`, `udf_write`, `udf_append`). I started it once and stopped it for the manager's memory message; the restart was denied by auto mode (WSL launch from the lane session). The script is `C:\Users\Julian\AppData\Local\Temp\claude\s\868536409388\scratchpad\m4-fuzz.sh` (`wsl -d kali-linux -u julian --exec bash <it> 600 600`, from PowerShell; it copies the crates to `~/m4-fuzz` and runs each target with `-len_control=0`).

**Open.**

- unverified: the 600 s fuzz of the seven targets on the final code (script above; read `lim:` in each DONE line) -> manager
- missing: UDF replay could drop the second name a cut file rename leaves (carried from M3) -> M4b
- unverified: the sampled branch of the FAT change marker (a FAT over 64 MiB) and a large exFAT bitmap have no test -> Z
- unverified: `identity` for a UDF volume in the app (saved index round trip); only the crate's tests -> Z
- unverified: the preflight's cost on a large volume, and that `read_check` runs off the UI thread -> Z
- missing: `link_count` is not forwarded by `PendingFs` and `sidecar_fs` (A4's wrappers forward the other three calls); forwarding on a pending node needs a decision -> A6
- unverified: a sparable UDF volume whose packets are not whole sectors of the target is `Allowed` by `health()` and refused `Unsupported` by the mount (the target's sector size is not known to a read mount) -> Z
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image -> Z
- unverified: no UDF disc written by macOS or by real Nero or ImgBurn tried (for the no-Mac list) -> Z
- unverified: UDF `RepairInWrite` stays not supported, whether that is acceptable to Julian -> hand-check

NEXT: M4b
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M4: closed (2026-12-19, session 2 of M4)

**Done:** the 600 s fuzz that the entry above lists as not run did run (WSL kali-linux, `~/m4-fuzz/summary.txt`, on crates `atlas-fat` fda7eeb, `atlas-exfat` 2562545, `atlas-udf` d2baf49): `fat_mount` 112,395 runs, `exfat_mount` 734,618, `udf_mount` 428,836, `fat_write` 49,155, `exfat_write` 152,297, `udf_write` 28,667, `udf_append` 121,084; 601 s each, `lim: 1048576`, no crash in any log. `PendingFs` and `SidecarFs` forward `link_count` (c8c3a985). Gates on it: `cargo fmt --all --check`, clippy `-D warnings` `disk-atlas-lib --all-targets --all-features`, 28 focused tests (`pending`, `sidecar`, `link_count`, `capabilit`). `dev` fast-forwarded to c8c3a985; the four crates' `main` already held the M4 commits.

**Open.**

- missing: UDF replay could drop the second name a cut file rename leaves (carried from M3) -> M4b
- unverified: the sampled branch of the FAT change marker (a FAT over 64 MiB) and a large exFAT bitmap have no test -> Z
- unverified: `identity` for a UDF volume in the app (saved index round trip); only the crate's tests -> Z
- unverified: the preflight's cost on a large volume, and that `read_check` runs off the UI thread -> Z
- unverified: a sparable UDF volume whose packets are not whole sectors of the target is `Allowed` by `health()` and refused `Unsupported` by the mount (the target's sector size is not known to a read mount) -> Z
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image -> Z
- unverified: no UDF disc written by macOS or by real Nero or ImgBurn tried (for the no-Mac list) -> Z
- unverified: UDF `RepairInWrite` stays not supported, whether that is acceptable to Julian -> hand-check

NEXT: M4b
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## M4b: UDF cut file rename (2026-12-20, session 2 of M4b)

**Done (crate `atlas-udf` 763f9c6 on `main`; app f0ef4f28 on `y5-m-small`):**
- Replay keeps exactly one name of a file a cut rename left under two (link count 1, two names): the name the file had or the one it was getting, as it already did for folders. `remove_name` never takes the other name of such a file. Tests: the replay itself cut at every step (`a_cut_file_rename_loses_one_name_and_never_the_file` and the replay cut suites), an outside-written cut image (`fixtures/cut-rename.img.zst`, marked two-name), and the `udf_write` fuzz target now lays a volume with a file under two names.
- Capability cells (`Rename and move`, `Crash safety`) are now `real images` with the test named; the crate limit, README and `docs/capabilities.md` say the next write's replay keeps one name. The app page was regenerated after the rebase onto V2 (the conflict in `docs/capabilities.md` was the generated file; taken from `dev` and regenerated, V2's rows are intact).
- Gates: crate fmt, clippy `-D warnings` (all features and `--lib`), `cargo test --lib`; app: fmt, `capabilit` (7).
- Fuzz (WSL kali-linux, `atlas-udf` 763f9c6, 300 s each, `lim: 1048576`, no crash): `udf_mount` 205,578 runs, `udf_write` 13,976, `udf_append` 58,163.

**Open.**

- unverified: the sampled branch of the FAT change marker (a FAT over 64 MiB) and a large exFAT bitmap have no test -> Z
- unverified: `identity` for a UDF volume in the app (saved index round trip) -> Z
- unverified: the preflight's cost on a large volume, and that `read_check` runs off the UI thread -> Z
- unverified: a sparable UDF volume whose packets are not whole sectors of the target is `Allowed` by `health()` and refused by the mount -> Z
- unverified: Windows `chkdsk` on a repaired FAT or exFAT image -> Z
- unverified: no UDF disc written by macOS or by real Nero or ImgBurn tried (no-Mac list) -> Z
- unverified: UDF `RepairInWrite` stays not supported, whether that is acceptable to Julian -> hand-check

**Hand-off.** NEXT: LANE-DONE (the cut-rename item is closed).
