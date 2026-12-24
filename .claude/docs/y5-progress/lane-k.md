# Lane K (Y6: proof, power cuts, speed)

Units are the rows of `y6/lane-k.md`; the run adds this lane to Y5's (`y6-lanes.md` "Running inside Y5's run").

## K1: the test tool (done, 2026-12-24)

**What there is.** `atlas-fs-core` feature `model`, module `testkit::model` (crate `main` at `9d29779`): random sequences of writes (make, overwrite and resize, rename, move, remove, attributes, dates, cancel, close and mount again) from a saved seed, run on a writer and on a model of the tree. After each step names, contents, kinds, sizes, dates and attributes are compared; at the end the writer's `check` must be clean and a fresh reader and a fresh mount must see the same. `proptest` 1.12.0 (MIT OR Apache-2.0, released 2026-10-10, MSRV 1.88, `std` only) generates and shrinks; a last pass then drops every step the failure does not need. It is not part of the `testkit` feature, which `disk-atlas-lib` enables in normal builds.

**Adding a format** (K2 to K5): implement `model::Format` from the specification, not from the writer (`atlas-fat src/write/model_tests.rs` is the pattern), and call `model::run`. `ATLAS_MODEL_SEED`, `ATLAS_MODEL_CASES`, `ATLAS_MODEL_STEPS` set a run. A failure prints the steps and one command that repeats it (PowerShell form on Windows).

**`atlas-fat`** (`df28d27`, `998c9c2`): model tests on FAT12, a FAT12 that fills up, FAT16 and FAT32 (with an FSInfo sector), 64 sequences each by default (16 for FAT32).

**Bug found and fixed.** The writer used its cache of known folders as the visited set of the search for a node's folder, so it never looked below a folder it had read before: rename, remove, overwrite, dates and attributes on anything two or more folders below such a folder failed with "node does not exist". Nothing was written. In the writer since `36ec2f2` (Y4, 2026-12-03), so **26.1.0-beta has it**. Regression test `an_item_below_an_already_loaded_folder_is_still_found` (seen to fail first). exFAT's `search` keeps its own visited set and does not have it.

**Planted bugs** (all found and shrunk):
- kept in the tests: overwrite writes wrong bytes, right size and date: 2 steps, "wrong bytes near offset 0", the same steps again from its seed;
- uncommitted: overwrite keeps the old clusters: 2 steps, found by `check`; the printed command, run as printed in PowerShell, gave the same seed and steps;
- uncommitted: the FSInfo free count off by one: found by `check` after closing (FAT32).

**Runs.** 4 volumes x 3,000 sequences of up to 150 steps (207 s, release), then 4 x 1,000 of up to 120 on the final code (55 s): no difference.

**Release bar for the writer change.** Crash cuts (`the_standard_operations_survive_a_cut_anywhere`) pass. `fsck.fat -n`: mkfs.fat FAT12/16/32 images written by `outside_images` clean; the images after the regression test clean for FAT12/16, and for FAT32 only the two notes the unwritten test image gets too (no backup boot sector, no FSInfo). Fuzz `fat_write`, 10 minutes on the final code: no finding, no artifacts. The first run was stopped by the harness for low memory on the PC after 57,176 runs; a second carried on from its corpus to `DONE`: 42,283 runs in 541 s, cov 3870.

**Gates.** fmt; clippy `-D warnings` (all targets, all features; and `--lib`, for fs-core also `--lib --features model`); `cargo test` of `atlas-fs-core` (79) and `atlas-fat` (67); `disk-atlas-lib`'s FAT tests against the landed crates (11 passed, 2 ignored).

**Open.**
- missing: 26.1.0-beta has the FAT folder-search bug (fixed in `atlas-fat` 998c9c2, in `main`); name it in the notes of the release that follows Y5 -> Z
- missing: FAT (read and write mounts) has no `FileSystem::file_attributes`, so a copy from FAT cannot carry read-only, system or archive -> Z
- missing: the model cannot write a sequence's final image to a file, which the outside checker of K2 to K5 ("accepts a sample") needs -> K2
- missing: the model has no `batch`, link, xattr, mode or owner steps; formats that have them need them -> K2

```
NEXT: K10
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## K10: test pipe and Y5's unverified list (in progress, stopped 2026-12-24 for an account limit)

A fresh session goes on with K10. Branch `y6-k-proof`, worktree `.worktrees/y5-k`.

**Done.**
- Pipe code, **written but never compiled** (the first build was still on dependencies after 25 minutes, other lanes building). New requests `menu`, `menu_pick`, `enter`, `password`, `name_edit`, `answer`, `settings`, and `main` to name a second window (`new_window` already exists); new `state` fields `prompt`, `menu`, `name_edit`, `notice`, `dialog`, `busy`, `settings`, `main`, `main_windows`. A confined instance (`DISK_ATLAS_TEST_ROOT`) keeps a clipboard of its own (`platform/clipboard.rs` `own`), so `copy`, `cut`, `paste`, `paste_into` run there (the last two need writes). `menu_pick` is judged by an action allow-list (`menu_class` in `app/test_driver.rs`, unknown = refused). Hooks: `views/explorer/test_hooks.rs` (one `mod` line in `explorer.rs`) and `test_*` methods in `menu.rs`, `modal.rs`, `unlock_sheet.rs`, `archive_password.rs`, `statusbar.rs`, `settings.rs`, `cards.rs`.
- Carried from K1: `CHANGELOG.md` names the FAT folder bug of 26.1.0-beta; `file_attributes` on both FAT mounts (`atlas-fat` `60ddf79`, in `main`, gates pass); the model keeps sample images, `ATLAS_MODEL_OUT=<folder>`, `ATLAS_MODEL_SAMPLE=<n>` (`atlas-fs-core` `3efb78f`, in `main`, gates pass, seen on FAT).

**Next, in this order.**
1. `cargo build -p disk-atlas --features test-driver --bin disk-atlas`; fix what it says.
2. Tests of `test_pipe` and `test_driver` with the feature; clippy `-D warnings` for `disk-atlas` with and without it; `cargo fmt --all --check`.
3. One smoke check per new command in `tools/test-pipe/smoke.ps1`, in a second instance started with `DISK_ATLAS_TEST_ALLOW_WRITES=1` (`paste` stays refused in the first). Password: the app asks on a zip with encrypted files only when a file is read, or on a 7z with encrypted names on `enter` (the RAR fixtures refuse encryption), so embed a tiny archive made for it. Check the real clipboard is untouched (sequence number before and after).
4. `docs/test-pipe.md`: the requests, the state fields, `main`, the clipboard rule (its "Commands never available" text is now wrong).
5. Y5's list: `rtk grep "unverified:.*(-> *hand|-> *Z)" .claude/docs/y5-progress` (173 lines with repeats; `y6-lanes.md` counts 82 distinct). Give each one outcome (script it, `hand-check.md`, not worth it with the reason) in `.claude/docs/y6/`.

**Open.**
- missing: the K10 pipe code is not compiled or tested -> K10
- missing: smoke checks for the new commands, and `docs/test-pipe.md` -> K10
- missing: Y5's unverified list is not sorted -> K10
- missing: the model has no `batch`, link, xattr, mode or owner steps; formats that have them need them -> K2
