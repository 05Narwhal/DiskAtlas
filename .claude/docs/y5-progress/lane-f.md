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

- missing: **exFAT `RepairInWrite`** (carried from A1, owner **M2**): bitmap against the chains and free-count mismatch, same contract (`RepairJournal`, nothing without one, nothing on a dirty volume). The app already hands the journal to FAT only: `open_exfat` in `crates/lib/src/fs/writable.rs` needs the same `with_repair` once the crate has it.
- missing: **UDF `RepairInWrite`** stays `not supported` (owner M3).
- unverified: a Windows `chkdsk` on a repaired FAT image: hand-check list for the Y4 release bar (owner Z).

NEXT: M2
MODEL: sonnet   ADVISOR: opus   EFFORT: high
