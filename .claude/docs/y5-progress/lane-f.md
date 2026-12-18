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
