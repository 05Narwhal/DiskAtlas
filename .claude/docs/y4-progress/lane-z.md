# Lane Z progress

## Early start in y4-e (2026-12-13), closed without work

Unit Z started in pane y4-e at 19:09 because lane E's E7 hand-off said `NEXT: Z` where it should have said `LANE-DONE`. Lanes F, X, B and C were still on their own units (F7, X5, B7, C6), so Z's precondition ("all six lanes are done") did not hold. Julian answered e12131911356d5 with "End lane E with LANE-DONE and wait for the real Z". This session started no Z step, ran no cargo command and changed no file apart from this entry. The real Z starts in y4-f when the supervisor sees every lane done, and reads the ledger as it stands then.

**Open.** none

## Z, session 1 (2026-12-14, pane y4-f): relicensing, the first gates, the hand-check list

All six lane branches are already on `dev` (`git rev-list dev..<branch>` is 0 for each; `dev` = `y4-x-xfs` at the start). No process skills, no subagents, **no advisor call** in this session (it did no engine, `unsafe` or shared-engine change; the one change to shared files is two table rows and a test module). Toolchain's own `cargo.exe`. No trailer in any commit, here or in an `atlas-*` repo; nothing pushed.

**The ledger.** `open-items.jsonl` has 748 rows; the prompt's 182 are the 115 owner-`Z` rows (76 distinct texts, the rest are the same line carried from unit to unit) and the 67 owner-`hand-check` rows (41 distinct). The 27 `Julian <id>` / `accepted <id>` rows were decided by Julian and stay as they are.

**Step 1 done in this session**
- **Julian's relicensing request** (listed on the ledger 18 times, from E0 on). The list went to him as `e1214131338e1f`; his answer: **"Relicense the ten"**, i.e. `atlas-ntfs`, `-apfs`, `-hfsplus`, `-hfs`, `-udf`, `-xfs`, `-btrfs`, `-fat`, `-exfat`, `-dmg` (each between 7k and 34k lines with a writer, sole author him); `atlas-fs-core`, `-partition`, `-iso9660`, `-dc42`, `-vhd`, `-vmdk`, `-vdi`, `-dsstore`, `-luks`, `-bitlocker`, `-sparsebundle` stay `MIT OR Apache-2.0`. Done in each crate's `main` (one commit each, `69faabd` ntfs, `dc9b701` apfs, `d3fe8b8` hfsplus, `87e3b72` hfs, `46d5a9a` udf, `2d64565` xfs, `ddbb87a` btrfs, `5b2103c` fat, `b4193a2` exfat, `cc8c3cb` dmg): `license = "GPL-3.0-or-later"` in `Cargo.toml`, the SPDX line of every source, fuzz target and script (323 files), `LICENSE-APACHE` and `LICENSE-MIT` replaced by the GPL text `LICENSE`, the README's Licence section (it says releases before 26.1.0-a stay under MIT OR Apache-2.0), a line in `atlas-btrfs/CHANGELOG.md`. `atlas-ntfs`'s commit also carries the version bump to 26.0.3-a that was lying uncommitted in its `Cargo.toml` and `fuzz/Cargo.toml` (step 5 sets 26.1.0-a). The `atlas-*-y4*` worktrees are old branches already fast-forwarded and were not touched. Rule 10's own sentence in `.claude/CLAUDE.md` says nothing about licence, so nothing to change there.
- **The freedesktop bin on real writers** (F2, F4, X7 carried it four times): XFS and UDF were already proven by `bin_xfs_tests.rs` and `bin_udf_tests.rs`; `bin_linux_writers_tests.rs` (new) now does the same round (to the bin, restore, empty, `check` clean, closed, read again with the reader) on `atlas-ext` (the `groups` fixture) and `atlas-btrfs` (`tiny`); both pass on the first run. F2FS has `bin_f2fs_tests.rs`.
- **The extension rows** U had on its list since E6, E7 and B6: `format.rs` now labels `cpio`, `a`, `cab`, `lzh`, `lha` (archives) and `qcow2`, `qcow`, `adf`, `hdf`, `lfs`, `sqfs`, `cramfs` (disk images, so the open button and double-click work); `search/kind.rs` classes `adf`, `hdf`, `qcow`, `qcow2`, `sqfs`, `cramfs`, `lfs`, `vhd`, `vhdx`, `vmdk`, `vdi` as Disk image (the last four were missing too). Tests `tables_are_sorted_and_unique`, `every_listed_extension_classifies_as_listed` and the app's 44 `format` tests pass.
- **`hand-check.md`** written (Windows, Linux, the Mac rows, and a "known limits, not hardware" section for the E5, E6, E7 and X7 engine caveats): every `hand-check` row of the ledger and the Z rows that need hardware, a person, or a platform nobody here has.

**Step 2, so far** (on `dev` after the relicensing and the commit `2f2664c`): `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets --all-features -- -D warnings` exit 0; `cargo test --workspace` **2336 passed, 0 failed, 92 ignored**; after the new rows, clippy of `disk-atlas-lib` and `disk-atlas` again clean; `graphify update .` ran (24 693 nodes, 65 086 edges). **Not finished:** every crate's own `cargo test` and `cargo package --list`: the script `X:\disk-atlas-testing\y4-z\crates.ps1` writes one line per crate to `X:\disk-atlas-testing\y4-z\crates.log` (own target dir under `y4-z\target`, `--allow-dirty` because `atlas-apfs` has an untracked `target-b/`); `atlas-affs` is clean (14 passed, `LICENSE` in the package list), the rest was still running at the hand-off (a crate's tests take 1 to 5 minutes). Z2 reads the log; if it has no `DONE` line, it re-runs the script from the first crate missing in the log.

**Left for Z2, in this order**
1. Finish step 2 (the crate log), then rerun the workspace gates after any code change.
2. The Z rows that are a drive of the running app (scratch profile `y4-z`, UI lock, by pid; dark and light, which is also step 4): the Btrfs row (Enable writing, the confirmation, a refusal, the bin, a name of a multi-name file, a symlink); ext (selection marks, Properties for links, refusal texts, a copy of a hard-linked pair); a SquashFS and a cramfs image (list, read, Properties, the pending bar's busy band, a second tab after Apply); F2FS (sidebar mark, browsing, Properties, Restore from the Bin, a name in a casefold folder); qcow2 (listing, strip, the Enable writing note) and the new archives (listing, extract, Quick Look, search inside); UDF, FAT and exFAT Delete to the bin; F4's screens (FAT and exFAT confirmation, a dirty volume's refusal, the two `linux_owner.*` rows, a BitLocker To Go copy unlocked and written; the exFAT "grow a folder" message in the window); F6's compressed-DMG confirmation paragraph and a saved image; X9's casefold name; U5's Columns keys (Enter, Space, Shift+drag of a resize handle, a drag onto a folder of another column); U6/U7's review (duplicates after the hashing, a category detail on an open volume, the open-image guard); U8; the new extension rows.
3. Step 3: `release.md`, one row per format of the list in the plan, from each lane's progress entry and the design's "Changes during build"; a row that fails goes back to its lane as a new unit. Starting points: lane F `lane-f.md` lines 88 (exFAT), 278 (DMG, sparse), 392 (burning); lane X 521 (UDF VAT); lane C 44, 73 (APFS Encrypted, CoreStorage); the E and B rows need their E5/E6 and B3/B4/B7 entries; fuzz minutes are scattered (grep `minutes`).
4. Step 4: the screenshots, the `f6` Apple-target type check (`cargo check --target aarch64-apple-darwin` for the F6 crates, or say it cannot be done here).
5. Step 5: versions `26.1.0-a` (every crate, the app `26.1.0-beta`), README, CHANGELOG, `docs/`, the crates' READMEs (feature table; the ten relicensed ones say GPL already), the website's formats and privacy text (`y4-app.md` §15) and **its licence text for the relicensed crates**, `cargo publish --dry-run` in dependency order (`atlas-casefold` before `atlas-ext` and `atlas-f2fs`; relicensed crates now depend on nothing GPL, but `atlas-fs-core` stays permissive), then the one `Publish` question.
6. Step 6: the roadmap's Y4 entry.

**Open.**
- missing: step 2's per-crate `cargo test` and `cargo package --list` are running in the background and not complete (`X:\disk-atlas-testing\y4-z\crates.log`) -> Z2
- missing: step 3, `release.md` (one row per writer, five columns) is not written -> Z2
- missing: step 4's dark and light screenshots and the running-app drives listed above (every Z row of the ledger that says "in the running app", "not driven" or "watched in motion" except the motion ones, which are in `hand-check.md`) -> Z2
- missing: step 5, the release preparation (versions, documents, website text, `cargo publish --dry-run`, the `Publish` question) -> Z2
- missing: step 6, the roadmap's Y4 entry -> Z2
- unverified: the new extension rows (`format.rs`, `search/kind.rs`) were tested as tables, not seen in the running window (a `.cab`, a `.qcow2`, a `.sqfs` in a list with the open button) -> Z2
- unverified: the F6 crates and `fs/bin` on the Apple targets are not type-checked in this session -> Z2
- unverified: every `hand-check` row of the ledger, and the Z rows that need hardware, a Mac, Linux or Julian's eyes in motion (the whole of `hand-check.md`, including its known-limits section) -> hand-check
- unverified: the three relicensed-crate commits and nine others were committed in the crates' `main` only; none is pushed or published (Publish waits for Julian's answer) -> Z2

```
NEXT: Z2 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit Z2)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
