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
- unverified: the ten relicensing commits were made in the crates' `main` only; none is pushed or published (Publish waits for Julian's answer) -> Z2

```
NEXT: Z2 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit Z2)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Z2 (2026-12-14, pane y4-f, the same session as Z session 1): the release bar, versions, the documents and the website copy

No process skills, **no advisor call** (no engine change; the changes are versions, licence files, documents, a test module and scripts), no trailer in any commit, nothing pushed or published. One subagent (`sonnet-builder`, brief with "do not consult the advisor", one pass) did the read-heavy extraction of `release.md`; its cells were spot-checked against the lane files (the UDF `udf_append` 137,178 runs, NTFS 43.2 M runs in 421 s, the 1,483 VeraCrypt cuts and the F2FS exit-code caveat all match their sources).

**Step 3: `release.md`** (33 rows): after the agent's pass **27 PASS, 4 FAIL, 1 UNKNOWN**; Z ran the three missing ten-minute fuzz runs itself in WSL (`y4-z\fuzz-y3.sh`, logs in `X:\disk-atlas-testing\y4-z\`): `hfs_write` 601 s, 120,199 runs; `hfsplus_write` 601 s, 53,641 runs; `ntfs_write` 601 s, 53,634,855 runs; no finding in any. **HFS+ is PASS now.** Still not passing, each sent back to a lane as a new unit (added to `y4-lanes.md`'s Units table and `tools/y4/plan.psd1`; E and C are the idle lanes; the supervisor must reread the plan): **E8** sparse bundle (cut model for band files and a `sparsebundle_write` fuzz target, 10 minutes; the work is in F's `atlas-sparsebundle`, run in lane E's pane because F's pane is Z's), **E9** classic HFS crash cuts and the NTFS cut images through `chkdsk` (and `ntfsfix -n`), **C8** VeraCrypt system volumes' crash cuts. CoreStorage new space is "refused by decision" (Julian e1214121156f96), not a failure. 22 PASS rows carry caveats (listed at the end of `release.md`: a one-group ext superblock has no backup; qcow2's `qemu-img check` shows leaks only on cuts; F2FS's old cut images were judged by `fsck.f2fs`'s exit code; APFS plain has only `apfsck` outside; APFS Encrypted has no outside checker; VeraCrypt fuzz inputs are at most 11 bytes; SquashFS and cramfs cuts are sampled; burning is the emulated drive only).

**Step 2, complete.** `cargo fmt --all --check` clean, workspace clippy `-D warnings` clean (after the version bump), `cargo test --workspace` 2336 passed, 0 failed, 92 ignored (before the version bump and the new rows; the focused tests after them pass; Z3 runs it once more after E8, E9 and C8 are on `dev`). Every one of the 34 `atlas-*` crates' own `cargo test` passes and `cargo package --list` shows the right licence files (`LICENSE` for the GPL ones, `LICENSE-APACHE` and `LICENSE-MIT` for the eleven permissive ones); log `X:\disk-atlas-testing\y4-z\crates.log`. The package list of `atlas-apfs` held 998 files of a stale 336 MB `target-b/` build directory, and four crates had an untracked `fuzz/Cargo.lock`: both are in `.gitignore` now (a dirty or untracked tree makes `cargo publish` refuse). `cargo publish --dry-run` ran clean for `atlas-casefold`, `-dsstore`, `-fs-core` and `-picker` (nothing uploaded); **it cannot run for the other 30 until their dependencies are on crates.io** (it resolves `26.1.0-a` siblings from the index), so their check is `package --list` plus the build and tests above; `publish-all.sh` then verifies each as it goes, in order.

**Step 5, prepared** (nothing published): every crate is `26.1.0-a` (commits "Version 26.1.0-a" and "Dependency versions 26.1.0-a" in each crate's `main`; the first pass missed the hyphenated `atlas-fs-core` in dependency lines, the second fixed it; `atlas-ext` also got a `cargo fmt` commit for X9's import order), the app is `26.1.0-beta` (`Cargo.toml` `[workspace.package]`), `cargo check --workspace --all-targets` passes. `README.md` (Formats table with the writers, the libraries section and its licence paragraph for the ten relicensed crates, the new crates) and `CHANGELOG.md` (the 26.1.0-beta section's Added and Known problems) are rewritten. **`publish-all.sh` was wrong for this release**: its `ORDER` held 20 crates and none of the 13 new ones (`atlas-casefold`, `-picker`, `-affs`, `-archive`, `-cramfs`, `-ext`, `-f2fs`, `-littlefs`, `-qcow2`, `-squashfs`, `-veracrypt`, `-corestorage`, `-optical`); it now has all 34 in a computed dependency order (dev-dependencies counted). **`create-github-repos.sh` would have created a public repository for every `atlas-*-y3*` and `-y4*` sibling worktree**: it skips them now. The website (`Websites\Vite\disk-atlas-website`, commit `29519a1`): the formats families, the crate list with the 13 new crates, the privacy and developers text (writers, the licence split), the site description, and the docs scene map for the new crates (its test "every crate has an animation" needs it); `tsc -b` clean, 217 tests pass.

**Left for Z3, in this order**
1. When E8, E9 and C8 are done: their rows of `release.md` read PASS (rerun the agent's cells or edit them by hand with the new numbers), then the workspace gates once more (`cargo test --workspace`, clippy, fmt) and the crates the three units changed.
2. Step 4, the running-app drives and the dark and light screenshots of every changed screen (the list in session 1's entry; scratch profile `y4-z`, UI lock, by pid) and `hand-check.md` updated for what they show.
3. Step 5, what is still open: the website's docs data for the new crates (`yarn docs:gen` needs the crates' rustdoc; the generated `src/features/docs/data/api/*.json` of the relicensed crates still say "read-only" and MIT in their text), the website's screenshots, `docs/` of the app if it mentions read-only, `THIRD-PARTY.md`, each crate's README feature table (read / write / experimental per format; the ten relicensed ones have the licence text only), the installer build and its SHA-256, the GitHub release text; then the single question `ask.ps1 -Kind decide -Text "Publish 26.1.0-a crates and the 26.1.0-beta release?" -Options "Publish|Not yet"`. After "Publish": `create-github-repos.sh`, push the app and the website, `publish-all.sh` (rate limited: a burst of 5 new crates, then about one per ten minutes; 13 are new, so about two hours), the GitHub release with the installer, the website production deploy.
4. Step 6: the roadmap's Y4 entry; remove the Y4 worktrees only when Julian says so.

**Open.**
- missing: `release.md`'s sparse bundle row fails (crash cuts for band files, a write fuzz target) -> E8
- missing: `release.md`'s classic HFS row (no crash cuts recorded) and NTFS row (cut images never through `chkdsk`) fail -> E9
- missing: `release.md`'s VeraCrypt system row has no crash-cut run -> C8
- missing: step 4, the running-app drives and the dark and light screenshots (session 1's list of Z rows, the new extension rows seen in a window, the F6 crates and `fs/bin` type-checked for the Apple targets) -> Z3
- missing: step 5's remaining parts (the website's docs data and shots, per-crate feature tables, `THIRD-PARTY.md`, `docs/`, the installer and release text, the `Publish` question) -> Z3
- missing: step 6, the roadmap's Y4 entry -> Z3
- unverified: `cargo publish --dry-run` for 30 of the 34 crates (it needs their dependencies on crates.io; `package --list`, the build and the tests passed) -> Z3
- unverified: every `hand-check` row of the ledger and the Z rows that need hardware, a Mac, Linux or Julian's eyes in motion (all of `hand-check.md`) -> hand-check

```
NEXT: Z3 (after E8, E9 and C8; the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit Z3)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Z3, session 1 (2026-12-14, pane y4-f): the Apple type check, and why Z3 waits for E8, E9 and C8

Z3's real work needs units E8, E9 and C8 on `dev` (their rows of `release.md`, then the final gates, then the release), and none of them has started: the supervisor had not yet relaunched lane E or C when this session began (its log says "hand-off of Z waits: the session still shows 'running'"), so this session did only what does not depend on them. Nothing pushed or published; no advisor call; no trailer.

- **The Apple targets** (an open item from F6): `cargo check --target x86_64-apple-darwin` passes for `atlas-sparsebundle`, `atlas-dmg`, `atlas-fat`, `atlas-exfat`, `atlas-ext`, `atlas-optical`, `atlas-udf` and `atlas-fs-core` (from Windows, own target dir `y4-z\target-apple`; the F6 `sync_dir` Unix code is in the first two). **Not possible here:** `atlas-qcow2` and `disk-atlas-lib` (so `fs/bin` and the macOS device code of F5, F7 and F8) stop in the build script of `zstd-sys`, which needs a C compiler for the target; lane F's F5 check passed before the lib took the zstd dependencies, with a "stand-in C compiler" that this session did not have. So the Apple type check of the lib is a hand-check line ("on a Mac or with a darwin cross toolchain, `cargo check -p disk-atlas-lib --target aarch64-apple-darwin`"), added to `hand-check.md` below.
- Everything else of Z3 stands as listed in the Z2 entry.

**Open.**
- missing: `release.md`'s sparse bundle row (crash cuts for band files, a write fuzz target) fails -> E8
- missing: `release.md`'s classic HFS row (no crash cuts) and NTFS row (cut images through `chkdsk`) fail -> E9
- missing: `release.md`'s VeraCrypt system row has no crash-cut run -> C8
- missing: step 4's running-app drives and dark and light screenshots, step 5's remaining parts (the website's generated docs data and shots, per-crate feature tables, `THIRD-PARTY.md`, `docs/`, the installer and release text, the `Publish` question), step 6's roadmap entry -> Z3
- unverified: `cargo publish --dry-run` for 30 of the 34 crates (it needs their dependencies online) -> Z3
- unverified: the Apple type check of `atlas-qcow2` and `disk-atlas-lib` (zstd-sys needs a darwin C compiler) and every other `hand-check` row -> hand-check

```
NEXT: Z3 (after E8, E9 and C8; the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit Z3)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Z3, session 2 (2026-12-14, pane y4-f): E8, E9 and C8 done in place ("Fix now", Julian e1214143156c74), the release rows closed, the Publish question asked

Julian's "Fix now" said the three failing rows could not go to a lane unit that does not run, so Z3 did them itself and took E8, E9 and C8 out of `tools/y4/plan.psd1` and the Units table. Advisor: two calls (before the work; before the hand-off: its list is what the rest of this entry closes). No subagent in this session. No trailer in any commit; nothing pushed or published.

**The three rows (all now PASS in `release.md`, with the numbers there)**
- **Classic HFS (`atlas-hfs` `write_tests.rs`, commit `f95d12e` and after):** 168 cuts (5 operation kinds x Fail, DropSilently, TearSector, on a `mkfs.hfs -h` base; the synthetic builder's volume is rejected by `fsck.hfs` itself, so the cuts are made on the real one): every cut mounts for reading, none has a block two forks share, a block in use that the bitmap calls free or an id used twice, an unflagged volume is whole and old or new. `fsck.hfs -fy` on a copy repairs 153, **15 not** (cuts inside the writes that touch two catalog leaves). Julian: "Accept the limit and document it" (e1214144610ea3). Documented: the Enable writing confirmation for classic HFS now says it (`state/sources/writing.rs`, `Preflight::classic_hfs`, tested; not seen in a window), the CHANGELOG's Known problems, `hand-check.md`. The five finished images are `fsck.hfs -fn` clean. 10-minute `hfs_write` fuzz: 120,199 runs.
- **NTFS (`atlas-ntfs` `write/windows_cuts_tests.rs`, `d6802c5`):** five operation kinds on a copy of a Windows-formatted base, 25 cut images; read-only `chkdsk` is clean on 9, the other 16 say only "errors in the MFT mirror" (the writer writes `$MFTMirr` after `$MFT`; `ntfsfix -n` says the same of 3 of its 25 and is clean after `ntfsfix`); Windows' own replay `chkdsk /f /x` on copies, then `check-win`: **16 of 16 CLEAN** (`y4-z\win-ntfs-replay.ps1`). 10-minute `ntfs_write` fuzz: 53,634,855 runs. **The queue also holds 77 `z3-ntfs-cut-*` entries that all read FAILED: they are cuts of the synthetic test fixture, which Windows ("mounted no file system") and `ntfsfix` reject before any cut; they are not evidence, they were queued before that was known and the queue contract forbids deleting them.** The evidence is `z3-ntfsw-cut-*` and its `-fixed` copies.
- **VeraCrypt system (`disk-atlas-lib` `veracrypt_write_tests.rs`):** the standard operations on `sys-abs.img`, three modes: **345 cuts**, each unlocks, passes the inner checker, old or new files, the first MiB (boot track, header) never changes; 18 sampled cut drives mapped by `veracrypt --mount-options=system` with `fsck.fat -n` clean on 6 and clean after `fsck.fat -a` on 12.
- **Sparse bundle (`atlas-sparsebundle`, `7a6fd6a` and after):** the writer logs its band-file operations (test builds only), a six-write session is cut at every prefix (Fail, a torn last write, three random subsets of the not-yet-synced operations): 84 states, every byte old or written, a negative control proves the judge can fail; new fuzz target `sparsebundle_write`: 601 s, 768,175 runs, no finding.

**Gates, rerun after all changes:** `cargo fmt --all --check` clean; workspace clippy `-D warnings` clean; `cargo test --workspace` **2339 passed, 0 failed, 92 ignored**; `atlas-hfs`, `-ntfs`, `-sparsebundle`, `-veracrypt` and `-hfsplus` tests pass and their `package --list` is clean with a clean tree (the 14 crates that lacked an `## Install` section in their README have one, and every install snippet says `26.1.0-a`); the website builds (`yarn build`), `tsc -b` and 217 tests pass; the Apple type check of the pure-Rust crates passes (the lib and `atlas-qcow2` stop in `zstd-sys`).

**Roadmap:** the Y4 entry is written (step 6).

**Not done, each with its owner (the one question Julian was asked, `e1214153321e36`, carries them)**
- The running-app screens in dark and light (step 4), including the classic-HFS sentence in a window.
- The website's API docs for the 14 new crates: `yarn docs:gen` stops on each README that has no `## Quick start` code example (the generator now skips the lane worktrees and lists `atlas-dsstore`); the site builds without the docs data of those crates.
- `cargo publish --dry-run` for 30 of 34 crates (their dependencies are not on crates.io yet).
- An outside reader of classic-HFS and plain-APFS file bytes: `hfsutils` has no Kali package, 7-Zip cannot open a classic HFS volume, the WSL kernel has no `hfs` module; `pyfsapfs` could read plain APFS but no test dumps a plain image with a file manifest.
- After "Publish": `create-github-repos.sh` (13 new crates), push the app and the website, `publish-all.sh` (rate limited), the tag and the GitHub release (the release workflow builds the installers), the website deploy.

**Open.**
- missing: the running-app screens of the changed screens in dark and light, and the new classic-HFS confirmation sentence seen in a window -> Julian e1214153321e36
- missing: the website's API docs for the 14 new crates (each needs a `## Quick start` example in its README) -> Julian e1214153321e36
- missing: an outside reader of classic-HFS and plain-APFS file bytes -> Julian e1214153321e36
- unverified: `cargo publish --dry-run` for 30 of the 34 crates (publish-all.sh is their first real check) -> Julian e1214153321e36
- missing: the publishing steps after "Publish" (repos, push, `publish-all.sh`, tag and release, website deploy) -> Julian e1214153321e36
- unverified: every `hand-check` row of the ledger and the Z rows that need hardware, a Mac, Linux or Julian's eyes in motion (all of `hand-check.md`, now including the classic HFS limit and the Apple build of the lib) -> hand-check

LANE-DONE (waits for Julian's answer to e1214153321e36; the answer comes to this session)

## Z3, session 3 (2026-12-14, pane y4-f): the website docs for the 14 crates, the running-app screens in dark and light, two wording fixes found by driving

Julian's answer to e1214153321e36 was "Drive the screens and write the docs first, then ask again". No subagent; nothing pushed or published; no trailer in any commit.

- **Docs.** 14 crates' READMEs had no `## Quick start` (`atlas-affs`, `-archive`, `-casefold`, `-corestorage`, `-cramfs`, `-dsstore`, `-ext`, `-f2fs`, `-littlefs`, `-optical`, `-picker`, `-qcow2`, `-squashfs`, `-veracrypt`): each has one now (most had the example already, under the intro; `atlas-archive` got a `cpio::list` example, `-optical` and `-veracrypt` replaced a `rust,ignore` snippet with a checked one). Verified as doctests: a scratch crate with `#[doc = include_str!(<each README>)]` and `cargo test --doc`: 14 compile or run, 1 ignored (picker's Tauri snippet that was ignored before). One commit per crate (`main`). `yarn docs:gen` wrote all 34 crates; `tsc -b`, 217 tests (two hard-coded "20 crates" counts now say 34) and `yarn build` (1232 pages) pass; website commit `c4d78ad`. The generated JSON of the ten relicensed crates carries the GPL text now, no "MIT".
- **Running-app screens** (debug build of `dev`, scratch profile `y4-z`, UI lock, by pid; posted input while Julian was at the PC, one real click and the folder walk while he was idle 30 s or more; shots in `X:\disk-atlas-testing\y4-z\shots\`). **Seen, dark and light:** SquashFS (list, Properties), cramfs (list), littlefs 2.1 (list), Amiga OFS (list), UDF 2.01 (list), exFAT (list and the Enable writing confirmation), classic HFS (the Enable writing confirmation with the new "Classic HFS has no journal..." paragraph), ext4 (list, folder preview, in dark), a qcow2 with an ext volume inside (listing, light), a folder list with the new extension rows (`.qcow2`, `.adf`, `.sqfs`, `.cramfs` and `.img` labelled Disk image, `.cab` Cabinet) and a `set.cab` opened by double-click (its six files listed, Quick Look of `a.txt` decoding "hello archive"). Seen in one theme only: ext4 (dark), the qcow2 listing (light), the `set.cab` listing (dark; its light shot was taken and not opened); Quick Look of `a.txt` was seen in both. **Not opened:** `littlefs-dark`, `qcow2b-dark`, `exfat-dark-1`, the first-run `cab-*` shots (debug open-image route, "Unknown", not how a person opens a cab) and the failed cut qcow2 `ext-in` (an image cut at its first write: it says "Unknown" for want of a valid volume, which is true).
- **Two defects found by driving, both fixed and seen fixed in the window:** (1) Properties' Permissions row "Names" said "Names belong to the **Mac** that wrote the disk." on a SquashFS (and every other Unix-owner volume): now "the system" (`state/facts.rs`, its test). (2) The exFAT and FAT confirmation wrapped a line between "Windows" and the apostrophe ("Windows / ' disk check"): the two sentences say "a Windows disk check" now (`state/sources/writing.rs`).
- **Gates:** `cargo fmt --all --check` clean; `cargo clippy -p disk-atlas --all-targets -D warnings` clean; the app's `permissions` and `writing` tests pass.
- **Not driven in a window** (each is on `hand-check.md`): Btrfs and F2FS images; Properties of links and of a hard-linked pair on ext; the SquashFS and cramfs pending-bar busy band and a second tab after Apply; qcow2's Enable writing note; extracting from an archive and search inside one; the dirty-volume refusal; the two `linux_owner.*` rows; X9's casefold name; U8; the UDF and FAT Delete dialogs; the BitLocker To Go copy; the compressed-DMG paragraph; the Columns keys; the duplicates review.
- **One more wording fix, not seen in a window:** an unrecognised volume said "Disk Atlas cannot read Unknown yet"; it says "Disk Atlas does not recognise this volume" now (`views/explorer.rs`; clippy and fmt clean, no test, the debug build was not rebuilt for it).

**The one question (asked 2026-12-14 16:02, `e12141602264eb`, not blocking):** Publish 26.1.0-a crates and the 26.1.0-beta release? It names what Julian accepts: the screens above that were not driven, no outside reader of classic-HFS and plain-APFS bytes, and `cargo publish --dry-run` for 4 of 34 crates only (`publish-all.sh` checks the rest as it goes).

**Open.**
- unverified: the screens listed under "Not driven in a window" and the "seen in one theme only" ones -> hand-check
- unverified: the new "does not recognise this volume" wording was not seen in a window -> hand-check
- missing: an outside reader of classic-HFS and plain-APFS file bytes (`hfsutils` has no Kali package, 7-Zip cannot open a classic HFS volume, the WSL kernel has no `hfs` module) -> Julian e12141602264eb
- unverified: `cargo publish --dry-run` for 30 of the 34 crates (their dependencies are not on crates.io yet; `publish-all.sh` verifies each as it goes) -> Julian e12141602264eb
- missing: the publishing steps after "Publish" (`create-github-repos.sh`, push the app and the website, `publish-all.sh`, the tag and the GitHub release, the website production deploy) -> Julian e12141602264eb
- unverified: every other `hand-check` row of the ledger (all of `hand-check.md`) -> hand-check

LANE-DONE (waits for Julian's answer to e12141602264eb; the answer comes to this session)
