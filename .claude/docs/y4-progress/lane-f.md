# Y4 lane F: FAT, exFAT, platforms, Apple images, burning

Worktree `.worktrees/y4-f`, branch `y4-f-fat`.

## F0: WSL tools, the outside checkers, Windows' check, the reference VHDs (2026-12-02)

Done; facts under `design/y4-writers.md` "Changes during build" (the F0 lines).

- `tools/y4/setup-wsl.sh` (run once as root; installed): every tool of writers §3. `python3-littlefs` is `/opt/y4-venv` (littlefs-python, amitools); fstool is `/home/julian/.cargo/bin/fstool`.
- `tools/y4/check-linux.sh <format> <image> [--expect f.json] [--replay] [--partition N] [--sector-size N] [--block-size N]`: call it as `wsl -d kali-linux -u root --exec bash <repo>/tools/y4/check-linux.sh …`. Exit 0 / 1 / 2. `check-linux-selftest.sh`: 14 formats, own-maker image CLEAN and damaged FAILED. Handles write-once UDF and lane B's cramfs findings (`--extract`, `-b`, `-z` images by kernel mount): **B5 need not redo it**.
- `tools/y4/check-win.ps1` (queue `X:\disk-atlas-testing\y4-queue\`, contract in its header), `tools/y4/make-ref.ps1`, `tools/y4/wrap-vhd.py` (raw file system image → queue VHD, and back). Proven both ways: wrapped `mkfs` images CLEAN, damaged and wrong-expectation copies FAILED.
- References in `X:\disk-atlas-testing\y4-bases\`, all nine CLEAN in check-win: `ref-fat12`, `ref-fat16`, `ref-fat32`, `ref-fat32-small-clusters`, `ref-fat32-4kn` (`.vhdx`, and its raw disk `.img` for Linux), `ref-exfat-4k`, `ref-exfat-128k`, `ref-udf201`, `ref-udf250`. On the Linux side: exFAT and UDF CLEAN; FAT12 and FAT16 CLEAN with the label finding Julian accepted (e12022124016be); the three FAT32 ones fail only on Windows' stale FSInfo, which F2's writer corrects.
- Questions: e12022124016be (how to judge `fsck.fat` on Windows volumes): **Accept the label finding**.
- Advisor: 1 (approach: small partitions, event providers, shortName, admin scripts must be on dev first); 2 (run the Linux checker on the Windows references, 4 KiB sectors, carry the code page to F2); 3 (the `fsck.fat` findings are a stop-and-ask: ask, do not loosen).

- **X7's `set_len` request (answered, 2026-12-12):** lane X7 built `BlockTarget::set_len` in `atlas-fs-core` `main` (6bf65dd) while this session was writing the same thing, so F5 dropped its copy. F5 added on top (`atlas-fs-core` `main` 5dbc478, `y4-f` = `main`; both clippy gates and `cargo fmt --check` clean, `--lib` 58 passed): `MemTarget::set_len` reserves before it resizes, so a length that cannot be allocated (`u64::MAX`) is an error, not an abort, with a test. Workspace clippy clean after it.

**Open.**
- unverified: Windows stored the alias bytes of `Ünïcode name ✓.txt` as DC / CF (this PC: OEMCP 437), not CP437's values for Ü / Ï; F2 settles the OEM code page from the references before writing names, and asks Julian (`-Kind decide`) if it contradicts writers §4.1 -> F2
- unverified: Windows leaves FAT32's FSInfo free count and next-free stale, so the untouched FAT32 references fail `check-linux.sh` on that one line; F2 shows an image it wrote on such a reference passes -> F2
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4

## F1: shared pieces (2026-12-03)

Done (two sessions: the first crashed after the engine half, this one finished the app half). Facts under `design/y4-writers.md` "Changes during build" (the F1 line).

- `atlas-fs-core` (Libraries\Rust, `main` = `d73325c`, branch `y4-f` fast-forwarded; no trailer): `set_mode`, `set_owner`, `check` / `CheckReport`, `NewFile::unix` (`UnixMeta`), `WriteSupport::unix`, and the `testkit` feature (`CutDevice`, `run_crash_cuts`, `ops::standard()`). 62 tests with the feature, clippy clean with and without features.
- App: `fs/writable.rs` is the `WRITERS` table (HFS, HFS+, HFSX, NTFS, APFS moved in, behaviour unchanged, a test dispatches every row). `fs/bin.rs` `trash_dir_in(fs, &BinContext)` has every Y4 format's rule (writers §2.3); new `fs/bin_linux.rs` (freedesktop records, restore, empty); `bin_windows.rs` shares the `$I`/`$R` code with FAT, exFAT and UDF. The rules match the readers' real format strings (FAT12/16/32, exFAT, ext, XFS, Btrfs, UDF; checked in each crate).
- Release-bar helper proven on HFS+: every standard operation cut at up to 64 points, reopened, own `check` and read-back (`fs/testkit_tests.rs`).
- Gates: `cargo test -p disk-atlas-lib --lib` 693 passed, workspace clippy `-D warnings` clean, `cargo check --workspace` clean. Not run here: the fuzz targets (F1 adds no raw-byte parser except the trashinfo date, bounded to four-digit fields; `bin_y4_tests` feed it bad records).
- Advisor: 1 (the crashed session's moment 1 is not in the transcript; this session: moment 3 only: check the readers' real format strings, no trailer on the two earlier commits, run both clippy gates, say how F1 reaches `dev`). All four done.
- For the other lanes: rebase on `dev` for F1; `atlas-fs-core` is the `main` checkout (the workspace `Cargo.toml` path), no sibling worktree.

**Open.**
- unverified: Windows stored the alias bytes of `Ünïcode name ✓.txt` as DC / CF (this PC: OEMCP 437), not CP437's values for Ü / Ï; F2 settles the OEM code page from the references before writing names, and asks Julian (`-Kind decide`) if it contradicts writers §4.1 -> F2
- unverified: Windows leaves FAT32's FSInfo free count and next-free stale, so the untouched FAT32 references fail `check-linux.sh` on that one line; F2 shows an image it wrote on such a reference passes -> F2
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4
- missing: the app wires `BinContext` (the owner setting "Owner for new files on Linux formats", the user's SID, the host) into the delete path; F1 defaults it (1000:1000, no SID) -> F4
- unverified: the Linux freedesktop and shared-format bins are proven on a fake volume, not on a real ext, XFS or FAT writer; each writer lane's bin test on its own images proves them -> F2

## F2: FAT12/16/32 writer, part 1 (2026-12-03)

Part 1 of F2: **not done**. The writer exists and passes the first outside checks; the release bar is not met (below). Facts under `design/y4-writers.md` "Changes during build" (the F2 lines).

- `atlas-fat` (Libraries\Rust\atlas-fat, branch `y4-f` in the sibling worktree `atlas-fat-y4f`, commit 36ec2f2 on top of main's f0c2b8e, **not yet fast-forwarded into `main`**: 109 no-features clippy findings are open; no trailer): `table.rs` is mutable (RwLock, `apply` returns the changed FAT spans, `free_runs`, `count_free_scan`), `boot.rs` gains `fats`, `fat_len`, `fs_info_sector`, `ext_flags`, `fs_version`, and `write/` has `names.rs` (validation, 8.3 aliases, long entries), `dirs.rs` (a folder in memory with a name and alias index), `mod.rs` (`mount_writable`, `FatWrite`: create folder / file, overwrite, rename, move, remove, `check_name`, `set_attributes`, `set_times`, `close` with FSInfo and the clean marks), `tests.rs`.
- Tests: 31 pass (`cargo test --lib`): names against F0's measured Windows aliases, every operation read back and remounted, 300 names in one folder, and the standard non-heavy operations cut at every point in `CutMode::Fail` on FAT12, FAT16 and FAT32.
- Outside: `tools/y4/f2-make.sh` makes blank `mkfs.fat` images (FAT12 8 MiB, FAT16 64 MiB, FAT32 128 MiB); the ignored test `outside_images` writes a tree of every kind of name and operation onto them (217 entries, a 3 MiB and a 200 000-byte file, a 200-file folder, renames, a folder move, overwrites grow and shrink, removes); `check-linux.sh fat --expect` is **CLEAN on all three** (`fsck.fat -n`, a kernel mount that reads every file, 213 files with sizes and SHA-256 equal) in `X:\disk-atlas-testing\y4-f\f2\`.
- Question: e1203123316258 (OEM code page of the 8.3 alias): **CP437 like the spec and Linux** (Ü becomes 9A, no match becomes `_`). Built: `names::oem_byte` is the one function.
- Advisor: 1 (approach: ask the OEM question, the FSInfo and bin carried items, the missing FAT replay in `check-linux.sh`, commit the dirty `atlas-fat` Cargo.toml first, the FAT traps), 2 (mid-unit review: do not fast-forward, the cut judge and the replay are the gaps below). Moment 3 is still owed, at the end of F2, with `check()`, all cut modes and both checkers.
- Lead decision (not in §4.1): `mount_writable` **refuses a volume that is marked not cleanly unmounted** (FAT16/32 FAT[1] clean bit clear, or the boot sector state byte bit 0), as HFS does ("run Windows' disk check first"). A card pulled without eject stays read-only until a check runs. F4 words its confirmation for it.

**Next session, in this order:** (1) the 109 no-features clippy findings, with checked arithmetic on everything derived from disk (no blanket allow over `write/`); (2) `check()`: chains, sizes, cross-links, FAT copies, `.` and `..`, long-name checksums, FSInfo, dirty marks; (3) cuts in `DropSilently` and `TearSector` too, a judge with `exact = true` that accepts before, after, or (rename, move) both names, and each volume's real cluster size (FAT12's builder clusters are 1 KiB; `ops::standard(512)` was used); the heavy operations (`create-large` on a 128 MiB+ FAT16/32, `many-files`); (4) the FAT replay in `check-linux.sh` (`fsck.fat -a` on the copy, then `-n`; measure what `-a` does with lost clusters and with a duplicate pair: truncating one of the pair is data loss and a stop-and-ask); (5) the Windows references: the `outside_images` steps on copies of `ref-fat32*` (never the originals), then queue images for `check-win` (its `format` string must equal what `expect_json` writes: `fat12` / `fat16` / `fat32`); (6) fuzz target `fat_write`, 10 minutes in WSL; (7) moment 3, fast-forward `atlas-fat` into `main`, then the app-side bin test; (8) time `create-large` (the per-byte BTreeMap in `FatTable::apply` is the likely slow path, rule 5 and 11).

**Open.**
- missing: F2 is not done: no `check()`, the cut judge is weak (`CutMode::Fail` only, `exact = false`, the wrong block size on FAT12), the heavy operations are not run, `check-linux.sh` has no FAT replay, `tools/y4/` has no Windows-reference run, no `fat_write` fuzz target, 109 no-features clippy findings, `atlas-fat` `y4-f` not in `main` -> F2
- unverified: Windows leaves FAT32's FSInfo free count and next-free stale, so the untouched FAT32 references fail `check-linux.sh` on that one line; F2 shows an image it wrote on such a reference (a copy, through the partition slice; the 4Kn one from its raw `.img` with `--sector-size 4096`, and that `fs_info_offset` finds all three signatures there) passes -> F2
- unverified: the Linux freedesktop and shared-format bins are proven on a fake volume, not on a real FAT writer: an app-side test mounts `atlas_fat::write` and runs `trash_dir_in` for each `BinHost` (move to bin, restore, empty), then re-reads with the reader; it needs `atlas-fat` on `main` -> F2
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4
- missing: the app wires `BinContext` (the owner setting "Owner for new files on Linux formats", the user's SID, the host) into the delete path; F1 defaults it (1000:1000, no SID) -> F4
- unverified: a FAT volume marked not cleanly unmounted is refused for writing (lead decision above); F4's confirmation text and "run Windows' disk check first" message cover it -> F4

## F2: FAT12/16/32 writer, part 2 and hand-off (2026-12-03)

Done. Facts under `design/y4-writers.md` "Changes during build" (the F2 "part 2" line and the replay line). The session after part 1 ended without a hand-off; this one checked what it left (all committed, both trees clean) and wrote this entry.

- `atlas-fat` (Libraries/Rust/atlas-fat): **`main` = 7cf5fe8 = branch `y4-f`** (fast-forwarded; no trailer; both clippy gates clean, `cargo test --lib` 35 passed, 5 ignored outside-checker tests). `write::check` (Leftover vs Damage), cuts in all three `CutMode`s with an exact judge on FAT12/16/32, `create-large` and `many-files` on FAT16/32 (FAT12 cannot hold them: it gets 300 files), attributes and times, bulk FAT reads (10 000 small files 5.9 s to 0.38 s), fuzz target `fat_write` (601 s, 15 683 runs, no finding).
- Outside: `fsck.fat -n` + kernel read-back (213 files, sizes and SHA-256 equal) on `mkfs.fat` 12/16/32 and on copies of the five Windows references (stale FSInfo put right, 4 KiB sectors included); `fsck.fat -a` then `-n` clean on 18 cut images; `check-linux.sh fat --replay`. Windows `check-win`: **CLEAN** on `f2-mkfs-fat12/16/32` and `f2-ref-fat12`, `-fat16`, `-fat32`, `-fat32-small-clusters` (`X:/disk-atlas-testing/y4-queue/summary.md`, 2026-12-03 15:43 and 15:44).
- App: `fs/bin_fat_tests.rs` mounts `atlas_fat::write` and runs `trash_dir_in` for each `BinHost` (move to bin, restore, empty), re-read with the reader: passes. Workspace clippy `--all-targets --all-features -D warnings` clean (only a future-incompat note about `proc-macro-error2`).
- Question: e12031514389ed (a rename cut between the new and the old entries): **keep new-entries-first**; the repair keeps the item under one name.
- Closed carried items: the OEM code page (e1203123316258: CP437, `names::oem_byte`) and the stale FAT32 FSInfo (an image written on each of the five Windows FAT references, the 4 KiB one included, passes `fsck.fat -n` and the read-back; the count is put right at close).
- Windows' check of the cuts (2026-12-03 17:48 and 17:49, after Julian restarted the admin runner that died at 17:07, e1203174047821): **all 18 replayed crash-cut images are CLEAN in `check-win`** (`f2-cut-fat*`, `dirty: false`, the untouched files equal; among them the new-entries-first rename and move cuts `rename-longer` and `move-across-folders`), and **`f2-ref-fat32-4kn` is CLEAN**: a scratch copy of `ref-fat32-4kn.vhdx` carrying the bytes atlas-fat wrote (`X:/disk-atlas-testing/y4-f/write-4kn.ps1`; its first run failed on a lost backslash in the raw-disk path, fixed and rerun; the check that ran in between saw the unwritten copy and FAILED with 213 failures, as it should). With the seven images of the earlier run, every FAT image F2 wrote is CLEAN in Windows. The `f2-mkfs-*` expectations do not ask `MiXed.Txt`'s short name (Windows reports the alias on these volumes and the long name on its own: the same name; measured); `check-win.ps1` itself is unchanged since F0. `chkdsk /f` on a cut image was not run (the images are checked read-only after the Linux replay).
- Advisor: 2 (earlier session), moment 3 (this session).

**Open.**
- unverified: the Linux freedesktop bin (move to bin, restore, empty) is proven on a real FAT writer (`fs/bin_fat_tests.rs`) but not on a real ext writer; an app-side test like it on `atlas-ext`'s writer, read back with its reader; the writer lane E builds ext on its own branch and the test needs it on `dev` -> Z
- unverified: the Linux freedesktop bin is not yet proven on a real XFS writer; an app-side test like `fs/bin_fat_tests.rs` on `atlas-xfs`'s writer; lane X owns the writer, not on `dev` yet -> Z
- unverified: the Linux freedesktop bin is not yet proven on a real Btrfs writer; an app-side test like `fs/bin_fat_tests.rs` on `atlas-btrfs`'s writer; lane B owns the writer, not on `dev` yet -> Z
- unverified: the shared-format bin (the `$I`/`$R` records) is not yet proven on a real UDF writer; an app-side test like `fs/bin_fat_tests.rs` on `atlas-udf`'s writer; lane X owns the writer, not on `dev` yet -> Z
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4
- missing: the app wires `BinContext` (the owner setting "Owner for new files on Linux formats", the user's SID, the host) into the delete path; F1 defaults it (1000:1000, no SID) -> F4
- unverified: a FAT volume marked not cleanly unmounted is refused for writing (lead decision); F4's confirmation text and "run Windows' disk check first" message cover it -> F4

## F3: exFAT writer and hand-off (2026-12-06)

Done. Facts under `design/y4-writers.md` "Changes during build" (the F3 lines, 2026-12-04/05 and 2026-12-06). The session before this one ended without a hand-off; it had committed everything (crate and app) and left Windows' `chkdsk /f` replay half run, which this session finished.

- `atlas-exfat` (Libraries/Rust/atlas-exfat): **`main` = `y4-f` = 9f6f89a** (fast-forwarded; no trailer; both clippy gates clean, `cargo fmt --check` clean, `cargo test --lib` 52 passed, 6 ignored outside/heavy tests). Writer: bitmap allocator, FAT chains and `NoFatChain` runs, entry sets with checksum and hash, folder growth, up-case folding, `VolumeDirty` and `PercentInUse`, times and attributes, crash order bitmap/FAT, data, entry set; TexFAT, a dirty volume and a medium failure are refused. A changed set whose primary is the last slot of a sector is rewritten as a new set and the old marked deleted (Julian, e1205152729968: build the relocation). Fuzz `exfat_write` 601 s, 330 482 runs after the relocation, no finding.
- Release bar: every operation kind cut at every point in all three `CutMode`s on 4 KiB and 32 KiB clusters with an exact judge; outside, `fsck.exfat -n` + kernel read-back (313 files, size and SHA-256) CLEAN on `mkfs.exfat` 4/32/128 KiB and on copies of both Windows references, **run again after the relocation code**; `fsck.exfat -y` then `-n` clean on 10 cut images. Windows `check-win` CLEAN on those five (`f3b-*`), on the earlier five, on every file of both Windows references overwritten (`f3c-reloc-*`, the relocation on Windows' own layout, read back equal in Linux too), and, after `chkdsk /f /x` alone on the raw cut, on the `create-one-byte` cuts and on the three straddle cuts that list a name twice (`f3c-raw-*-fixed`): Windows' replay for a lost cluster is `chkdsk /f` (a plain chkdsk calls it corruption; `fsck.exfat` does not) and it keeps both files of a duplicate (new content under the name, the old empty one as `<name>-1`).
- App: `fs/bin_exfat_tests.rs` mounts `atlas_exfat::write` and runs `trash_dir_in` for each `BinHost`: passes now that `atlas-exfat` `main` has the writer. Workspace clippy `--all-targets --all-features -D warnings` clean.
- Admin runner: three of my `chkdsk /f` scripts hung on a console prompt (the first blocked the runner 90 min until its timeout). I removed the three stale copies of my own jobs from `y4-rundmin\jobs` so they would not hang it again; `win-chkdsk-fix3.ps1` (`/f /x`, stdin from a file, 180 s limit) works. Lanes that run `chkdsk /f` should copy it. The two old scripts (`win-chkdsk-fix.ps1`, `win-chkdsk-fix2.ps1`) are now one-line no-ops (originals as `.old`), because a manager restart re-queues old admin events and each would have held the runner for 90 minutes.
- Advisor: moment 3 (this session, with the cut, outside and check-win results); the earlier session's calls are not recorded.

**Open.**
- unverified: the Linux freedesktop bin (move to bin, restore, empty) is proven on a real FAT writer and the exFAT writer's shared-format bin on `fs/bin_exfat_tests.rs`, not on a real ext writer; an app-side test like it on `atlas-ext`'s writer; the writer lane E builds ext on its own branch and the test needs it on `dev` -> Z
- unverified: the Linux freedesktop bin is not yet proven on a real XFS writer; an app-side test like `fs/bin_fat_tests.rs` on `atlas-xfs`'s writer; lane X owns the writer, not on `dev` yet -> Z
- unverified: the Linux freedesktop bin is not yet proven on a real Btrfs writer; an app-side test like `fs/bin_fat_tests.rs` on `atlas-btrfs`'s writer; lane B owns the writer, not on `dev` yet -> Z
- unverified: the shared-format bin (the `$I`/`$R` records) is not yet proven on a real UDF writer; an app-side test like `fs/bin_fat_tests.rs` on `atlas-udf`'s writer; lane X owns the writer, not on `dev` yet -> Z
- unverified: `check-win.ps1`'s BitLocker unlock (`password` in expect.json) is written but not driven -> F4
- missing: the app wires `BinContext` (the owner setting "Owner for new files on Linux formats", the user's SID, the host) into the delete path; F1 defaults it (1000:1000, no SID) -> F4
- unverified: a FAT volume marked not cleanly unmounted is refused for writing (lead decision); F4's confirmation text and "run Windows' disk check first" message cover it -> F4
- missing: exFAT refusals the app must say in words: TexFAT (two FATs), a volume marked dirty or with a medium failure ("run Windows' disk check first"), and growing a folder whose own entry has its primary in the last slot of a sector ("copy it to a new folder"); the engine returns the errors, the app shows no text yet -> F4

## F4: FAT and exFAT in the app, BitLocker To Go (2026-12-11), PARTLY DONE, hand-off at the usage limit

The session before this one ended without a hand-off; it left the app work uncommitted (all built, now committed). Facts under `design/y4-writers.md` "Changes during build" (the two F4 lines, 2026-12-11).

- App (commits on `y4-f-fat`, last 6816ee5 plus the one that holds the crash-cut test): FAT and exFAT rows in `writable.rs`; `VolumeKind` replaces the per-format booleans of `Preflight` (B3's Btrfs lines are on it, closing that carried item); the FAT/exFAT confirmation text; refusals read first by `read_check` in the engines' own words; idle close and dirty-again for FAT and exFAT; `BinContext` wired (SID, Linux ids, two `linux_owner.*` Settings rows, set at enable and before each delete); a copy from Windows keeps read-only/hidden/system on FAT and exFAT; BitLocker To Go writing (NTFS, FAT, exFAT inside BitLocker, `mount_bitlocker_writable_as`, the inner format kept at unlock). Workspace clippy `--all-targets --all-features -D warnings` clean, `cargo fmt --check` clean, `cargo test -p disk-atlas` 1456 passed.
- Crates, all fast-forwarded into `main` with no trailer (both clippy gates clean, `--lib` tests pass): `atlas-bitlocker` (reads a To Go header whose bytes per sector are 0; `fuzz/` target `bitlocker_unlock`, 2 440 232 runs in 601 s, no finding; the uncommitted version bump that sat in its `main` was identical to my commit and is committed there), `atlas-fat` and `atlas-exfat` (`WriteOptions::under_bitlocker`, `WriteOptions` is no longer `Copy`; `fat_write` and `exfat_write` fuzz targets still build in WSL).
- Windows: four BitLocker To Go bases (`togo-fat32`, `togo-exfat`, and `-xts` of each; password `ToGo-Test-2026`, recovery passwords beside them) made by `tools/y4/make-bitlocker-togo.ps1` (the admin runner runs the copy under `X:\disk-atlas-testing\y4-f\`, because the manager looks for `tools/` in its own checkout); `check-win` unlocked each with the password and is CLEAN on the bases and on the four written copies `f4-written-*` (`dirty: false`). The carried "check-win's BitLocker unlock is not driven" item is closed.
- Advisor: two calls (before the approach, before the crate fast-forward).

**Open.**
- (resolved after the hand-off) crash cuts of a write through `BitLockerTarget`: `a_write_into_a_bitlocker_to_go_volume_survives_a_cut_anywhere` PASSED (release build, 19 s, exFAT in all three cut modes and FAT32 in `Fail`: no damage, hello.txt unchanged, cut.bin whole or absent); Windows has not replayed those cut images
- unverified: the To Go release bar's "fuzz target ran 10 minutes" is met for the reader (`bitlocker_unlock`) and the writers (F2/F3); nothing fuzzes a write through `BitLockerTarget` -> F4
- unverified: the screens were not looked at in the running app (the FAT/exFAT confirmation, a refused dirty stick, the two new Settings > Disks rows, dark and light) -> F4
- unverified: the `MSWIN4.1` To Go header (metadata GUID at 424) was not produced by Windows 11; only a synthetic volume opens -> Z
- unverified: `bdetogo.raw` (dfvfs, Vista-style, elephant diffuser) stays refused as "not supported" -> Z
- missing: the copy path does not carry `UnixMeta` into the Linux writers, so the two `linux_owner.*` rows name the trash folder only; each Linux writer lane (E5, X3, B3) adds the carry with its row -> Z
- unverified: the app's unplugged-stick path (idle close, then pull) on a real removable FAT stick -> Z (hand-check)
- unverified: exFAT's "grow a folder whose own entry has its primary in the last slot of a sector" message reaches the operation's failure text in the window -> Z
- unverified: the freedesktop bin on real ext, XFS and Btrfs writers and the shared-format bin on a real UDF writer -> Z (carried from F2)
- unverified: `state/settings.rs` and `state/portable.rs` (lane U's files) got two Int rows and `set_bin_context`; U should restyle the rows if the Disks page changes -> U

```
NEXT: F4 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F4 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Requests from lane X (X4, 2026-12-11)

- `state/sources/writing.rs`: `write_offer` and `write_target` now return `None` for a disk with `optical` set (a disc is written only by Burn, never by Enable writing; otherwise any UDF disc in a real drive would get the writer row of X4). F8: route Burn around that guard, do not remove it; it has no test yet (F8 writes one with the Burn path).
- Driving the app on a UDF image (X4, Windows): Delete to the bin says "this volume has no Recycle Bin yet, and your Windows account is not known" (`BinContext::default()` has no SID, the app never builds a `BinContext`); Shift+Delete works. That is F4's carried item "the app wires `BinContext` into the delete path", now seen in the running app for UDF (it hits FAT and exFAT the same way).
  - **Answer (F4, 2026-12-11):** F4 is now on `dev` on top of X4. The `BinContext` (the signed-in account's SID, the Linux ids from Settings) is set on every writable volume when writing is turned on and again before each delete (`writing.rs` `bin_context`, `explorer.rs`), so it covers UDF as well as FAT and exFAT. Not yet driven in the running app (Z, below). The optical guard is kept; F8 routes Burn around it.

## F4: finish (2026-12-11), resumed after the hand-off at the usage limit

Done. The session before this one left everything committed. This one closed F4's two open items, handled what the fuzz target found, and put F4 on `dev` (rebased on X4 and later work). Facts under `design/y4-writers.md` "Changes during build" (the F4 line on writing through BitLocker fuzzed).

- `atlas-bitlocker` (`main` = `y4-f` = a97c074, no trailer; both clippy gates clean, `cargo fmt --check` clean, `cargo test --lib` 49 passed). New fuzz target `bitlocker_write` (body in `write_fuzz.rs` behind the `fuzzing` feature): a write script before the volume; each write is checked through the target and, at the end, by a fresh reader over the medium. A plain test checks that every seed gets past the unlock and that its writes land. It found two engine bugs, both fixed with regression tests. (1) A header that names no relocated sectors put the volume's first sector on BitLocker's own boot sector, so the first write ended the volume; `write_check` now refuses it. (2) A header that does not say its sector size had its kept ranges and write check taken from the 512-byte parse, an eighth of the header copy when the size is 4096; `unlock_target_with_ranges` now uses the header resolved at unlock, and so does the app's `unlock_bitlocker_writable`. Final run: **680 624 runs in 601 s, no finding**. `/fuzz/Cargo.lock` is ignored, as in `atlas-fat`.
- App and lib (`y4-f-fat`, fast-forwarded into `dev`). Rebased on X4: UDF is `VolumeKind::Udf` (`udf_repair` stays a field), the writer rows hold UDF and FAT12/16/32 and exFAT, and the menu test names ISO 9660 as a format with no writer. The To Go cut test writes six cut images into the Windows queue when `Y4_F4_CUT_QUEUE` is set. Workspace clippy `--all-targets --all-features -D warnings` clean, `cargo fmt --all --check` clean, `cargo test -p disk-atlas` 1459 passed, `-p disk-atlas-lib` 738 passed. On the final crate, every ignored BitLocker test on Windows-made volumes passed: `windows_bitlocker_to_go_layout` on all four `togo-*` bases (same ranges as before: 512-byte sectors) and the To Go cut test (exFAT in three modes, FAT32 in `Fail`).
- Windows (`check-win`, event e1211151007b8a, the images were made before the two fixes, which change only layouts Windows never makes): CLEAN on `f4-cut-togo-exfat-drop-6`, `-exfat-fail-6`, `-exfat-tear-6` and `-fat32-fail-3`. FAILED on `f4-cut-togo-exfat-fail-3`: "corruption in the volume bitmap", the lost-cluster case of F3, where Windows' replay is `chkdsk /f`. `f4-cut-togo-fat32-fail-6` had no report when this entry was written.
- Carried items closed. `check-win`'s BitLocker unlock: driven (previous F4 session, and again here). `BinContext` wired: previous F4 session; covers UDF now that F4 is on X4. A FAT volume not removed cleanly is refused with "run Windows' disk check on it first". exFAT refusals in the engine's words, shown by the app's `read_check`: TexFAT ("this volume is TexFAT (two FATs), which is not written"), dirty or medium failure ("run Windows' disk check on it first"), and the straddling folder entry ("copy it to a new folder instead"). The Btrfs lines of `writing.rs`: on `VolumeKind` (B3's, carried by the earlier F4 commit), on `dev` now. The fuzz target for writes through `BitLockerTarget`: above.
- Advisor: two calls (after the reading; moment 3 before the crate fast-forward, which caught that the app gates ran against the crate's old `main`, and the unsaid-sector-size ranges).

**Open.**
- unverified: `f4-cut-togo-exfat-fail-3` fails Windows' plain check on lost clusters (F3's documented case). The replay is `chkdsk /f /x` on the unlocked volume, then `check-win` again: `win-chkdsk-fix3.ps1` does not unlock BitLocker, so the script needs `Unlock-BitLocker` with the password from expect.json first. Also read `f4-cut-togo-fat32-fail-6`'s report (e1211151007b8a) -> F5
- unverified: the screens in the running app, dark and light. Recipe: a scratch profile (`DISK_ATLAS_INSTANCE`, APPDATA/LOCALAPPDATA under `X:\disk-atlas-testing\profiles\`), Experimental on, a scratch FAT32 and exFAT image (one clean, one with the dirty bit set), Enable writing (the FAT/exFAT confirmation), the refusal of the dirty one, the two `linux_owner.*` rows in Settings > Disks, and a BitLocker To Go copy from `X:\disk-atlas-testing\y4-bases` unlocked and written -> Z
- unverified: Delete to the bin on UDF, FAT and exFAT in the running app now that `BinContext` is wired (lane X saw the old message before F4 reached `dev`) -> Z
- unverified: the `MSWIN4.1` To Go header (metadata GUID at 424) was not produced by Windows 11; only a synthetic volume opens -> Z
- unverified: `bdetogo.raw` (dfvfs, Vista-style, elephant diffuser) stays refused as "not supported" -> Z
- unverified: the copy path does not carry `UnixMeta` into the Linux writers, so the two `linux_owner.*` rows name the trash folder only; each Linux writer lane (E5, X3, B3) adds the carry with its row -> Z
- unverified: the app's unplugged-stick path (idle close, then pull) on a real removable FAT stick -> hand-check
- unverified: exFAT's "grow a folder whose own entry has its primary in the last slot of a sector" message reaches the operation's failure text in the window -> Z
- unverified: the freedesktop bin on real ext, XFS and Btrfs writers and the shared-format bin on a real UDF writer -> Z

The note for lane U (the two `linux_owner.*` rows and `set_bin_context` in its files) is in `lane-u.md` "From lane F", not an open item: nothing is left undone there.

```
NEXT: F5 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F5)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F5: Linux and macOS disks (2026-12-11), PARTLY DONE, hand-off at the usage limit

Built, not yet driven. Uncommitted work is committed on `y4-f-fat` (not on `dev` yet).

- Guard (`io/device/write_guard.rs`): data partitions (GPT basic data and Linux data, MBR 01/04/06/07/0B/0C/0E/83) are accepted when the content probe names a format with a writer row (`fs::writable::has_writer`) or BitLocker; NTFS/BitLocker by OEM id as before; APFS only in its own type; ESP, MSR, swap and the rest are never written. A bare disk is accepted whole with an HFS signature or a writable volume (superfloppy FAT/exFAT, UDF). The head read is `PROBE_BYTES`. 20 guard tests pass, including a superfloppy FAT32 boot sector, which `atlas_partition::read` does not take for an MBR.
- Linux `list()` (`sysfs.rs` pure part + `linux.rs`): `/sys/block`, loop devices with a backing file (not snaps), no ram/zram/dm/md/nbd, optical for `sr*` or SCSI type 5, `/dev/disk/by-id` as the new `DeviceInfo::stable_path`. Hot-plug uses the app's existing poll of `list()` instead of inotify (sysfs sends no inotify events). macOS `list()` from `diskutil list -plist physical` + `info -plist` (`mounts.rs` `plist_value`, `macos_device_info`).
- Opens are `posix::Access::{Read, ReadAsked, Write}`: a background read never raises polkit or `authopen` (the startup scan used to ask once per disk); Enable writing's guard read and the write open may ask. udisks unmount with no system bus says "unmount it first".
- Drive test `io/device/drive_tests.rs` (ignored; loop device under `/var/tmp/y4-f5`, or a disk with the test GPT GUID), `tools/y4/f5-drive.sh` (20 cases: HFS, HFS+, HFSX, NTFS, APFS, FAT12/16/32 GPT/MBR/bare, exFAT GPT/bare, ext2/3/4 GPT/MBR, XFS, Btrfs, UDF GPT/bare; mounted-refusal on ext4), `tools/y4/f5-vhd.sh` + `tools/y4/wsl-mount.ps1` (the `wsl --mount --bare` VHD). WSL build shell: `X:/disk-atlas-testing/y4-f/f5-linux-build.sh` (workspace shell `/home/julian/y4f5-ws` with an `X:` link), macOS type-check `f5-macos-check.sh` (stand-in C compiler).
- Windows: `cargo test -p disk-atlas-lib --lib` 750 passed; lib clippy (with and without features) clean; workspace clippy `--all-targets --all-features` reported **1 warning** (not read yet).
- Admin job e1211155950168 (To Go `chkdsk /f /x` replay on an unlocked copy + check-win on every `f4-cut-togo-*`): queued, result not read.
- Advisor: one call (after the reading).

**Open.**
- missing: read and fix the 1 workspace clippy warning; `cargo fmt --check`; commit-time advisor call (moment 3) for the guard -> F5
- missing: run `f5-linux-build.sh` (test binary, `clippy --no-deps`), then `f5-drive.sh` as root on all 20 cases, `f5-vhd.sh make` + `wsl-mount.ps1` (copy it under `X:\disk-atlas-testing\y4-f\` for the admin runner, binary path argument), `f5-macos-check.sh` -> F5
- missing: design "Changes during build" F5 lines; rebase and fast-forward onto `dev` -> F5
- unverified: `f4-cut-togo-exfat-fail-3` after `chkdsk /f /x` and `f4-cut-togo-fat32-fail-6`: read the reports of e1211155950168 (`X:\disk-atlas-testing\y4-f\win\chkdsk-fix5.log`, the queue's `.result.json`) -> F5
- unverified: WSLg screenshot of the Disks section listing loop devices (needs a Linux app build) -> F5
- unverified: macOS listing, unmount and `authopen` not driven (no Mac) -> hand-check
- unverified: udisks2 unmount/remount and polkit prompts (WSL has no systemd or system bus) -> hand-check
- unverified: the WSL toolchain (nightly 1.102) clippy flags `atlas-hfsplus` `write.rs:2491` (needless borrow) -> F5

- from C5 (2026-12-12): `atlas-fat` refuses a `mkfs.fat -F 32` volume with only 12,288 clusters (4096-byte sectors, `y4-c\images\luks\l2-xts512-4k.img`: "FAT boot sector: root entries 0"): it takes the cluster count as FAT16 as the specification says, while Linux mounts it. Not C5's crate; lane F decides whether a FAT32 boot sector (`BPB_RootEntCnt` 0, `BPB_FATSz32` set) is read as FAT32 whatever the count.

```
NEXT: F5 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F5 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

- **Request from X7 (2026-12-11), `atlas-fs-core`:** a way for a writer to set a target's length: `BlockTarget::set_len(&self, len: u64) -> Result<()>` with a default `Err(Unsupported)`, implemented by `FileTarget` (the file's `set_len`) and `MemTarget` (grow with zeros or cut), and `Slice` refusing. X7's VAT writer appends to a write-once image and must leave it ending exactly at its new VAT (`udfinfo` and the kernel look for the VAT in the last sector: X0's "cut to vatblock+1"). Until it lands X7 writes VAT images through its own file target in `atlas-udf`'s tests. Lane X can make the small rebased commit itself with advisor moment 3 if lane F prefers.

## Shape of X7's append plan, for F7 and F8 (X7, 2026-12-12; built in `atlas-udf` `write::plan`, this is the contract)

A write-once disc (and a blank one) is written from a **change list** by one value, `AppendPlan`, which an image and a drive both consume; there is no second code path. F7 streams it to the drive, X7's tests write it to an image at the same offsets.

```rust
pub struct AppendPlan {
    pub sector_size: u32,
    /// The disc's next writable address the plan was built for; items start here and are contiguous.
    pub first_sector: u64,
    /// One past the last sector written. The VAT's ICB is sector `end_sector - 1`:
    /// pass `end_sector - 1` to `mount_recorded` to open the disc afterwards.
    pub end_sector: u64,
    /// From this sector on, the items are the commit (the VAT and its ICB). Everything before it
    /// must be on the disc (SYNCHRONIZE CACHE) before it is written; a cut before it leaves the disc as it was.
    pub commit_sector: u64,
    pub items: Vec<PlanItem>,          // ascending, contiguous, whole sectors
}
pub enum PlanItem {
    Bytes { sector: u64, data: Vec<u8> },                                          // descriptors, folder data, padding
    Source { sector: u64, source: Arc<dyn BlockSource>, offset: u64, len: u64 },   // file data, read once; the last sector is zero-padded
}
impl AppendPlan {
    pub fn sectors(&self) -> u64;
    /// Chunks of at most `max_sectors`, in order; each source range is read once; a chunk never crosses `commit_sector`.
    /// `Chunk { sector: u64, data: &[u8] (whole sectors), commit: bool }`: flush (SYNCHRONIZE CACHE) before the first chunk with `commit` set.
    pub fn stream(&self, max_sectors: u32, sink: &mut dyn FnMut(Chunk<'_>) -> Result<()>) -> Result<()>;
    /// An image: the same chunks through `BlockTarget::write_at` at `sector * sector_size`, a flush before `commit_sector`.
    pub fn write_to(&self, target: &dyn BlockTarget) -> Result<()>;
}
// Building one (the change list is recorded on this value, nothing is written until `plan`):
pub fn mount_append(source: Arc<dyn BlockSource>, last_recorded: u64, next_writable: u64, end: u64) -> Result<UdfAppend>; // BUILT (X7 session 2): `next_writable` must be above `last_recorded`; `end` = the disc's last usable sector + 1; both VAT forms (2.00+, and 1.50: plain entries of file type 0; session 6)
// BUILT (X7 session 7): a blank disc. `NewVolume { media: BlankMedia (CdR | DvdR | BdR), label, sectors (the track's usable sectors), write_unit: Option<u32>, min_end, time, set_id }`;
pub fn new_volume(spec: &NewVolume) -> Result<BlankVolume>;  // `BlankVolume { plan (sector 0 .. the first VAT, the VAT as the last sector of a write unit; commit = that sector), write_unit, partition_start, sectors }`
impl BlankVolume { pub fn open(&self) -> Result<UdfAppend>; }   // the new volume opened for changes as if the plan was on the disc, the write unit set
impl AppendPlan { pub fn then(self, next: AppendPlan) -> Result<AppendPlan>; }   // a first burn = `blank.plan.clone().then(blank.open()?.. changes ..plan()?)`: one stream from sector 0, committed where `next` commits
pub fn is_unfinished_disc(&Error) -> bool;   // a disc whose volume is laid out but has no VAT yet (a first burn cut before it): `mount_recorded` answers Error::Unsupported(UNFINISHED_DISC); a VAT that exists but is not whole stays Corrupt
impl UdfAppend {
    // BUILT: create_dir(parent: NodeId, name, &NewTimes) -> NodeId; create_file(parent, name, Arc<dyn BlockSource>, len, &NewTimes) -> NodeId; volume() -> &Udf (the disc as it is)
    // BUILT (X7 session 4), all by name or node of the disc as it is, and all on the same change list as the creates:
    //   remove(parent: NodeId, name: &str) -> Result<()>            // a file, or an empty folder; a file with other names keeps them
    //   overwrite(node: NodeId, Arc<dyn BlockSource>, len, &NewTimes) -> Result<()>   // a file only (IsADirectory otherwise)
    //   rename(old_parent, old_name, new_parent, new_name) -> Result<()>   // also a move; a file with several names is refused
    // A node made by this list can be overwritten, renamed (by name), removed; a node removed by the list is NotFound afterwards.
    // A refusal (NotFound, AlreadyExists, NotEmpty, IsADirectory, a folder into itself) leaves the list as it was.
    // `volume()` is the disc, not the list: look names up there, not for what the list made (use the NodeIds the creates returned).
    // BUILT (X7 session 7): the write unit. `mount_append(..)?.with_write_unit(sectors)` (default 1, an image; the builder lane F landed on `atlas-udf` `main` at the same time, kept): the plan is padded with zeros so that **`commit_sector` (the flush point) and `end_sector` are both multiples of it** and the VAT is the unit's last sector: a drive pads a partly written unit when it is flushed and then writes only at its next unit, so F7 flushes at `commit_sector` as the contract says and it is on a boundary (a blank volume's plan too: `commit_sector` is the unit holding the file set descriptor, the root and the VAT). A CD-R's first track is at least 300 sectors (`BlankMedia::min_track()`, applied by `new_volume`). F7: CD-R 1, DVD-R / DVD+R 16, BD-R 32 (`BlankMedia::write_unit()`, = atlas-optical's `Media::blocking()`); the next plan starts at the previous `end_sector`.
    pub fn with_write_unit(self, sectors: u32) -> Self;
    pub fn plan(self) -> Result<AppendPlan>;
}
```

A change list is one plan; a single operation is a plan of one. `plan` fails (nothing written) with `Error::NoSpace { needed, free, what }` (bytes) when the plan does not fit before `end`. **Status: the VAT row of the release bar is NOT passing yet** (X7's Open block lists what is missing); F8 can code against the shape above, which only grows (overwrite, rename, remove, `new_volume`). The plan never reads the disc beyond `last_recorded` and never writes below `first_sector`. For a sparable (CD-RW, DVD-RW) or any rewritable disc there is no plan: `mount_writable` writes in place (whole packets for sparable media), and F7 hands it a `BlockTarget` over the drive.

## F5: Linux and macOS disks, finish (2026-12-12), resumed after the hand-off at the usage limit

Done apart from the Open block. The earlier session's guard, Linux and macOS listing and drive tests are on `dev`; this one ran them, found and fixed four things, and closed F4's To Go replay. Facts under `design/y4-writers.md` "Changes during build" (the F5 block, 2026-12-12).

- **Driven in WSL (kali, loop devices, `tools/y4/f5-drive.sh` as root): all 20 cases pass** on the final tree: HFS, HFS+, HFSX, NTFS, APFS, FAT12/16/32 (GPT, MBR, bare), exFAT (GPT, bare), ext2/3/4 (GPT, MBR), XFS, Btrfs, UDF (GPT, bare). Each: listed, guarded, opened `O_EXCL`, probed, written (folder, two files, overwrite, rename/move, create and remove), the writer's own check where it has one (HFS family, NTFS and APFS writers answer `Unsupported`; their outside checkers stand in: `fsck.hfsplus`, `ntfsfix`, `apfsck`), a fresh mount for the read-back, `check-linux.sh` on the image. An ext4 volume mounted by the host is refused. **APFS has no outside file comparison on Linux** (`check-linux` has no `--expect` for it): its line is `apfsck` plus our own read-back, weaker than the other 19.
- **Found and fixed:** (1) the device target refused every write that was not sector-aligned, so HFS+ (a 4032-byte piece at 4096) could not save on a real Linux disk: `posix::Writable::write_at` now widens to whole sectors with the helper's `write_aligned` under one lock (Windows unchanged). (2) `sgdisk -q` does not exist and the script hid it (no partition table). (3) `mkfs.hfsplus -s` needs one `fsck.hfsplus -fy` first (the x9 note). (4) `apfsck -c` flags the stale block 0 of Y3 A3 on every written container; **Julian answered (e12121645157a5): keep block 0 stale and accept that one line**; `check-linux.sh` runs `-w` silent and `-cw` allowed that line only. Also Linux clippy (`sort_by_key`, the test's `eprintln!`), `check-win`'s chkdsk (input from a file, 4-minute limit: one waited 23 minutes), and the CRLF the script edits wrote.
- **F4's carried To Go replay:** `chkdsk /f /x` on an unlocked copy of `f4-cut-togo-exfat-fail-3` repairs it ("corruption in the volume bitmap", then a plain chkdsk finds nothing) and `check-win` on the copy `f4-cut-togo-exfat-fail-3-fixed` is **CLEAN**. The other five To Go cuts are CLEAN. `f4-cut-togo-fat32-fail-6` (plain chkdsk: lost chains, exit 3) is repaired the same way: `chkdsk /f /x` recovers the 5 clusters as one file, a plain chkdsk finds nothing, `check-win` on `f4-cut-togo-fat32-fail-6-fixed` is **CLEAN**. All six To Go cuts are clean after their documented replay.
- **Driven on a real SCSI disk** (`tools/y4/f5-vhd.sh` + `wsl-mount.ps1` through the admin runner, `wsl --mount --bare` of a 256 MiB fixed VHD with GPT: FAT32 and ext4): the drive test passes on `/dev/sde` for both partitions and `check-linux.sh` is CLEAN on each. The script now finds the disk by the GPT header's disk GUID (WSL has no udev, `lsblk` PTUUID is empty) and waits up to 20 s for it.
- **macOS:** `cargo check -p disk-atlas-lib --no-default-features --target {x86_64,aarch64}-apple-darwin` passes in WSL (stand-in C compiler; no SDK; the `rar` feature's CMake build is left out). Nothing macOS ran.
- **Gates (rebased on `dev` 42e29e1, rerun after the rebase):** workspace clippy `--all-targets --all-features -D warnings` clean, `cargo fmt --all --check` clean, `-p disk-atlas-lib --lib` 757 passed, Linux (WSL) clippy `-p disk-atlas-lib --all-targets --no-deps` clean. `atlas-hfsplus` `main` 1b63f7d (a needless borrow the newer clippy flags; both its gates clean): not lane F's crate, named here for its owner.
- Advisor: four calls over the unit (two in the first resumed session: after the reading, and before the fast-forward, which caught the APFS gate needing Julian, the over-wide `Unsupported` arm, the hanging chkdsk and the CRLF; two in this one: after the reading, and before the fast-forward, which caught the unchecked sibling crate worktrees, the stray conflict-marker risk and X7's unanswered request). The five `atlas-*-y4f` worktrees (`atlas-apfs`, `-bitlocker`, `-exfat`, `-fat`, `-fs-core`) are clean and level with their `main` (`atlas-apfs-y4f` is 6 behind, nothing ahead).

**Open.**
- unverified: the Disks section on Linux (loop devices and the VHD disk listed, the Enable writing confirmation) was not looked at in a running window: no Linux GPUI build under WSLg was made -> Z
- unverified: macOS `list()` (`diskutil` plists), unmount and `authopen` were type-checked for both Apple targets in WSL but never ran (no Mac) -> hand-check
- unverified: udisks2 unmount and remount and the polkit prompt (WSL has no systemd or system bus; only the "unmount it first" refusal ran) -> hand-check
- unverified: the guard's partition-type choices on a real USB stick (none at hand; the VHD stands in as a SCSI disk) -> hand-check
- unverified: APFS on Linux has no outside file comparison (`apfsck` and our own read-back only); block 0 stays stale on purpose (Julian e12121645157a5) -> hand-check

```
NEXT: F6 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F6)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F6: compressed DMGs, sparse images and sparse bundles (2026-12-12), DONE

Resumed after a session that ended without a hand-off: its `UdifWriter` (committed in `atlas-dmg-y4f`) was kept and finished; its sparse writer had never been written (`sparseimage.rs` declared a `mod write;` over an empty folder), so both sparse writers are new here. Facts, measurements and the choices are under `design/y4-crypto-images.md` "Changes during build" (the F6 block, 2026-12-12). Julian's answer to e1212190312eef: **single header only**, so a sparse image whose disk needs more than 1008 bands is refused for writing, with a message that says why.

- **`atlas-dmg`** `UdifWriter` (compressed zlib / bzip2 / LZFSE / LZMA chunks, CRC-32 checksums, signature dropped, MD5 refused): changed units are stored again after the old data, behind a copy of the old trailer, the new trailer last. `is_udif` and the cut-off save (valid trailer, then zeros). 84 tests, clippy with and without features clean on Windows and Linux.
- **`atlas-sparsebundle`** `SparseImageTarget` (band in place; a new band is data first, table entry second; zeros allocate nothing; a full table reuses a free entry after zeroing and flushing it) and `SparseBundleTarget` (band files in place, a missing one created as long as the band; `flush` reaches bands that left the handle cache). An empty bundle `token` is no longer "encrypted". The reader accepts stray bytes after the last mapped slot up to the span of the first header. 53 tests.
- **App**: `image_format_writable`, `image_write_check`, `open_image_writable` take the three formats (a bundle through its folder); a UDIF that `UdifTarget` refuses goes to `UdifWriter`; `image_write_note` and `Preflight::image_note` add how a DMG is saved to the confirmation; a cut-off DMG save is found on the write path only (`image::detect` stays cheap).
- **Release bar.** Crash cuts: UDIF (every point of a save), sparse image (four writes, three modes); bundle by hand-built cut states only. Outside checks: 9 DMGs written with 6 saves each, `fstool verify` VALID and `fstool convert` equal to our read-back on all nine, `7z t` Everything is Ok on the two GPT ones (the others fail on the originals too); `fstool convert` of a written sparse image and a written bundle equal to the expected disk (two samples each, one with new bands). Our check of the inner file system: an HFS+ volume written through a zlib DMG, a sparse image and a bundle, found again by a fresh mount. Fuzz, 600 s each in WSL, no artifact: `sparseimage_write` 164,217 runs, `udif_write` 302,476.
- **Gates (rebased on `dev` 15119f8, the crates' `main` paths):** workspace clippy `--all-targets --all-features -D warnings` clean (its one warning is the `proc-macro-error2` future-incompat note), `-p disk-atlas-lib --lib` clippy clean, `cargo fmt --all --check` clean, `-p disk-atlas-lib --lib` 760 passed, the app test by name passed; both new crates clippy-clean and tested on Linux (WSL), 53 and 83 tests.
- Advisor: two calls this session (after the reading; at the commit), which found the evicted-band flush, the stray-band refusal after a power cut, the `detect` cost on raw images, the fuzz target that rarely wrote, and the 7z control.

**Open.**
- unverified: `hdiutil verify` and attaching on a Mac for a saved compressed DMG, a written sparse image and a written bundle (no Mac) -> hand-check
- unverified: the compressed-DMG confirmation paragraph and an image written in a running window were not looked at (the text is tested, the window is not) -> Z
- unverified: the sparse bundle has no `CutDevice` coverage (its medium is a folder of files): only the hand-built states a cut can leave are tested -> Z
- unverified: the Apple targets were not type-checked with the new crates (`sync_dir` is Unix code, compiled and clippy-clean on Linux) -> Z

```
NEXT: F7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F7)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F7: `atlas-optical` (2026-12-13), PARTLY DONE: slice 1 of 3, hand-off before the transports

The unit is larger than one session (the advisor planned it in three slices, each committed). Done: **slice 1**. The crate is `atlas-optical` (new repo at `Libraries\Rust\atlas-optical`, branch `y4-f` in the sibling worktree `atlas-optical-y4f`, fast-forwarded into `main` at `85ded12`; version `26.1.0-a`, GPL-3.0-or-later, README with a feature table, CHANGELOG, no app dependency, no `unsafe` yet). Decisions and the one assumption that must be checked are under `design/y4-writers.md` "Changes during build" (the F7 block).

- `mmc`: every command block the design lists (INQUIRY, TUR, REQUEST SENSE, READ CAPACITY, READ (10), WRITE (10), SYNCHRONIZE CACHE, GET CONFIGURATION, GET EVENT STATUS NOTIFICATION, READ DISC and TRACK INFORMATION, MODE SENSE and SELECT (write parameters page), RESERVE TRACK, CLOSE TRACK SESSION, SET CD SPEED, SET STREAMING, PREVENT ALLOW, START STOP UNIT) and the hostile parsers for the answers; `sense` (fixed and descriptor formats); `media` (nine kinds with their write model and unit size); `Drive` (`state()` with `label()` "Blank DVD+R" / "DVD+R, 1.2 GB free, appendable", `can_write()`, `read`, `write`, `sync`, `close`, `prevent_removal`, `eject`, `source()` as a `BlockSource`; bounded busy polls).
- **Emulated drive** (`testkit`): DVD+R, DVD+RW, DVD-RW, DVD-RAM and BD-RE, as a `Transport`; write cache, cuts with three fates, finalize, tray lock, no-disc, a drive that cannot write. CD-R, CD-RW, DVD-R and BD-R are **refused** until slice 2 models them (the advisor: an emulator that does not model each media's rules makes every test pass and the real disc come out wrong).
- Tests: 10 unit (command layouts, a ROM drive that lists write profiles is not a burner, lying lengths, every prefix and byte flip of valid answers) and 10 on the emulator (state labels, next-address and unit-padding rules, finalize, tray lock, BD-RE alignment, `DriveSource` for any byte range, **a cut before every command of a three-chunk burn (7 commands) with each of three fates, 24 runs, the disc always on a unit boundary and still writable** (these check the emulator's own padding model, not a drive)). `cargo clippy --all-targets --features testkit,fuzzing -D warnings` and `--lib` clean, `cargo fmt` clean. The `mmc_parse` fuzz target is written (`fuzz/`), **not run** (Linux nightly, slice 3).
- Advisor: two calls this session (after the reading; at the commit). The first set the slices, the emulator-as-`Transport` rule, the burner-from-write-features rule, the padding trap, and the non-admin listing and measurement plan below. The second found the lane-X request in the wrong file, the cut-run count, and the emulator's READ DISC INFORMATION session fields (fixed: an empty last session counts, the last-session status has its own codes), and listed the items below.

### F7's question on the plan (for lane X and F8)

`AppendPlan::stream` flushes (SYNCHRONIZE CACHE) before `commit_sector`. On DVD±R and BD-R the drive pads the last write unit when it flushes (MMC-6 as read, not measured), so a flush at an unaligned `commit_sector` moves the next writable address, and the VAT items land at the padded address, not the planned one. Needed from lane X before F8's end-to-end burn can pass: the plan's `commit_sector` and `end_sector` aligned to the media's write unit (a `mount_append` input `unit: u32`: 1 for CD, 16 for DVD, 32 for BD; the plan pads with zeros before the VAT), **or** F8's burner skips the mid-plan flush on sequential media. F7 recommends the first: the padding costs at most one unit and the commit order stays checkable. Also open for X: whether the last recorded address (which `mount_recorded` wants as the VAT ICB's sector) is the padded end on a real drive.

### Left for the next sessions of F7

0. From the commit-time review: `WriteParams::select_data` sets Track Mode 1 (audio with pre-emphasis); a CD data track is 4 or 5 (derive it from the write type in slice 2; harmless on DVD and BD). A cut mid-unit (`Survive::Prefix`) must leave a DVD ECC block or BD cluster unreadable (a medium error), not half old and half new: decide per media and model it, so the "opens at its last whole VAT" bar tests a state a real disc can be in.

1. **Slice 2** (the media rules, then the burn): CD-R (link blocks, TAO gaps, reserved tracks, session lead-in and lead-out sizes), CD-RW (32-block packets), DVD-R (incremental, RESERVE TRACK), BD-R (SRM, 32-block clusters) in the emulator; `DriveTarget: BlockTarget` for overwrite media (whole 32-block packets for CD-RW sparable); the burn session that streams an `AppendPlan` (lock the tray, SET CD SPEED / SET STREAMING to the highest speed, write parameters, write in `max_transfer` chunks, flush before the commit chunk, close, unlock), its cut tests on every media, a dev-dependency test with `atlas-udf` once `new_volume` exists.
2. **Slice 3** (platforms): `transport/windows.rs` (SPTD on `\\.\CdRomN`; adapter alignment mask and `MaximumTransferLength` from `StorageAdapterProperty` feed `max_transfer`), `transport/linux.rs` (`SG_IO` on `/dev/sr*`), `transport/macos.rs` (IOKit SCSI task interface: **if it stays a stub, the Open block must say so**), each `unsafe` block with a SAFETY comment and advisor moment 3; read-only measurements (INQUIRY, GET CONFIGURATION, READ CAPACITY) on a mounted ISO's virtual `\\.\CdRomN` as non-admin and through the admin runner (answers "needs administrator?"), and over `SG_IO` on the `wsl --mount --bare` VHD's `/dev/sdX`; the burner flag on `DeviceInfo` (`windows.rs`, `sysfs.rs`, `mounts.rs`; a path that needs no admin, cached per device and media change) and the crate in the workspace and app `Cargo.toml`; the 10-minute fuzz run in WSL.

**Open.**
- unverified: no real or virtual optical drive was reached: the transports are not written, the sense codes and the "sync pads the unit, the padded end is the last recorded address" rule are from MMC-6 as read, not measured -> F7
- missing: slice 2 of F7: the CD-R, CD-RW, DVD-R and BD-R rules in the emulator, `DriveTarget`, the burn session streaming an `AppendPlan`, the cut tests on every media -> F7
- missing: slice 3 of F7: the Windows, Linux and macOS transports, the burner flag in the device listing (`DeviceInfo` in `windows.rs`, `sysfs.rs`, `mounts.rs`), the crate in the workspace and app `Cargo.toml`, the read-only measurements -> F7
- missing: F8 (the burn in the app) is not started and waits for X7 and B5 -> F8
- unverified: the `mmc_parse` fuzz target was not run -> F7
- missing: `new_volume` and the unit-aligned plan in `atlas-udf` (see "F7's question on the plan") -> X7
- unverified: the emulator's answers were checked against my reading of MMC-6 and the advisor's, not a real drive; a cut mid-unit leaves a mix of old and new blocks, which a real DVD or BD would not read -> F7

```
NEXT: F7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F7: `atlas-optical`, slice 2 part 1 (2026-12-13), PARTLY DONE: the burn session, the cut table, the unit-aligned plan

Done (no trailer in any commit; `atlas-optical` `main` and `y4-f` at `e2a529d`; `atlas-udf` `main` and `y4-f` at `5d8893f`, branch `y4-f` in the new sibling worktree `atlas-udf-y4f`; lane X's `y4-x` is at `1c0df60` and must rebase onto `main`, noted in `lane-x.md`):

- **`burn(drive, BurnOptions, produce)`** (`src/burn.rs`), plan-agnostic: `produce` gets the most blocks per chunk and a sink taking `(first block, whole blocks, commit)`, the shape of `atlas-udf`'s `Chunk`, so `atlas-optical` has no `atlas-udf` dependency. Order: lock the tray (`TrayLock`, unlocked on every exit), SET CD SPEED to the maximum (a refusal is ignored), write parameters (`write_params_for`: burn-free on, multi-session 3, write type per media, fixed packet for CD-RW), chunks in `max_transfer`, **before the first commit chunk SYNCHRONIZE CACHE and a re-read of the next writable address: a different address is `Error::Misaligned` and nothing of the commit is written** (the open question to lane X is now a clear failure, not a misplaced VAT), then sync, CLOSE TRACK, and the session only for "Finish disc". Write-once streams must be contiguous from the next writable address; overwrite media start and end on a write unit.
- Item 0 of slice 1: **Track Mode derived from the write type** (4 for track at once, 5 for packet and incremental; no longer 1). **WRITE (12) is not added**: WRITE (10) moves up to 65535 blocks, and `max_transfer` bounds every command far below that; a drive that wants (12) for a 32-bit count has no use here.
- **A cut mid-unit** leaves the unit **half old, half new = unreadable** on the emulated drive (MEDIUM ERROR 3/11/00 on a read that touches it; a whole rewrite mends it; on write-once media it still uses up the space). The slice 1 cut test that read through such units is replaced by the table below.
- Tests (`tests/burn.rs`, 7; with the 10 unit and 9 emulator tests all pass; clippy `--all-targets --features testkit,fuzzing` and `--lib` clean): a burn on **DVD+R, DVD+RW, DVD-RW, DVD-RAM and BD-RE** reads back and frees the tray; a commit the flush would move is refused with the numbers; a failed write frees the tray on every media; a gap, an off-unit write and a burn past the end are refused; **a cut before every command (18 per burn) with four fates (none, all, 3 blocks, a unit and 5 blocks) on each of the five media: never the commit readable without its earlier chunks, the next address on a unit boundary, the disc still writable**.
- **The unit-aligned plan, in `atlas-udf` (lane X's crate, done here on Julian's "Fix now" for the open item)**: `UdfAppend::with_write_unit(16 | 32)` (default 1, the old plan unchanged): zeros before the commit so it starts on a unit, the VAT table always in blocks of its own (never embedded), zeros between the table and the VAT entry so the entry is the last sector of a unit, so `commit_sector % unit == 0` and `end_sector % unit == 0`, at most two units of zeros. Test `a_unit_aligned_plan_commits_on_a_unit_and_ends_on_one` (all 8 write-once images, units 16 and 32, both VAT forms): the plan writes, `mount_recorded(end - 1)` opens it and finds every file. Clippy `--all-features` and `--lib` clean. Our check (`check_append`) passes on every aligned image; the full `atlas-udf` `--lib` run after the change: 72 passed, 8 ignored (the ignores were there before), clippy `--all-features` and `--lib` clean.

`new_volume` (blank discs) is lane X's and is built (`y4-x` `1c0df60`, not yet on `main`); Julian (e12131405075ac): "Leave new_volume to X7". It is no item of F7's. When it is on `main`, F7's end-to-end burn test takes it with `with_write_unit` (see the first `unverified` line).

**Open.**
- missing: the CD-R, CD-RW, DVD-R and BD-R rules in the emulated drive (link blocks, TAO gaps, reserved tracks, 32-block packets, SRM): `EmulatedDrive::new` still refuses them, so the burn is tested on five media of nine -> F7
- missing: `DriveTarget: BlockTarget` for overwrite media (read-modify-write of whole units, `set_len` refuses; tests with an unaligned write and a cut between the read and the write) -> F7
- missing: slice 3 of F7: the Windows, Linux and macOS transports, the burner flag in the device listing (`DeviceInfo` in `windows.rs`, `sysfs.rs`, `mounts.rs`), the crate in the workspace and app `Cargo.toml`, the read-only measurements, the 10-minute `mmc_parse` fuzz run -> F7
- missing: F8 (the burn in the app) is not started and waits for X7 and B5 -> F8
- unverified: `udfinfo` and a kernel mount on an aligned plan were not run (the aligned image passes our check only; the real case needs a blank-disc image from X7's `new_volume`, which lane X built on `y4-x` at `1c0df60`) -> F7
- unverified: after the flush the padded end is the drive's last recorded address, and whether Linux and Windows open a VAT that is the last sector of the padded end (the plan now ends on the unit, so no padding is left to find): MMC-6 as read, not measured on a drive or a kernel; check with `lin-cuts.sh` style images and the WSL kernel once `new_volume` exists -> F7
- unverified: no real drive was reached (this PC has none); the emulated rules are from MMC-6 as read, including the new "half a unit is unreadable" rule -> F7

- (from B6, 2026-12-13) FAT was greyed out in the running window: Enable writing on a FAT12/16 image said "Disk Atlas writes ... volumes only", because the sidebar named the volume "FAT" (the probe cannot tell the variants) and the writer rows are FAT12, FAT16 and FAT32. B6 fixed it for every content with variants in one place: `Content::mounted_format_name` (probe.rs) takes the mounted volume's own name for FAT and Amiga, `mount_volume` (sources.rs) calls it, test `the_sidebar_name_of_a_mounted_volume_is_a_writer_row` (FAT12, 16, 32 included). The FAT row has not been driven past the greyed item (confirmation, a write): Z should drive it. The offer now also reaches FAT system partitions (an EFI System Partition) and real FAT sticks: `writing.rs` carries `system` into the target but refuses none, so F should confirm that is intended.
```
NEXT: F7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F7: `atlas-optical`, slice 2 part 2 and the Windows transport (2026-12-13), PARTLY DONE: the emulated media, DriveTarget, the end-to-end burn and its cuts, the Windows transport

Done (no trailer in any commit; `atlas-optical` `main` and `y4-f` at the head of this session; `atlas-udf` `main` and `y4-f` one commit on top of `139f6e0`; the notes are in `design/y4-writers.md` "Changes during build", the F7 blocks of 2026-12-13). **New dependencies** (rule 7, both MIT OR Apache-2.0, in the tree already): `windows-sys` 0.61 for the Windows transport (target `cfg(windows)`), `sha2` 0.11 as a dev-dependency of `atlas-optical` (the burn test's `expect.json`); `atlas-udf` and the `atlas-fs-core` testkit are path dev-dependencies.

- **The emulated drive models all nine media** (`EmulatedDrive::new` refuses none): CD-R (150-block pre-gap after a closed track, 11 400 / 6 900 blocks after the first / later session; the gap reads as a medium error), CD-RW (32-block packets, formatted), DVD-R (RESERVE TRACK before the first write, 5/63/00 past it, a short track padded), BD-R (DVD+R with 32-block clusters). Write features per media in GET CONFIGURATION, so `can_write()` holds. `set_flush_gap` makes every flush add blocks. **These rules were written from recall, not checked against the MMC-6 draft.**
- **`burn`** reserves a DVD-R track from `BurnOptions::expected_blocks` (refused without it). Tests (`tests/burn.rs` 10, `tests/emulated.rs` 15): a burn and a cut before every command with four fates on all nine media, a second CD-R burn that ignores the pre-gap is refused with the drive's number, a flush that adds blocks is found on every sequential media (the burn stops, but by then every data chunk is flushed: a first burn is left unfinished, an append has used its space), a read-only drive of each media refuses, DVD-R reservation rules, CD-R session gaps.
- **`Drive::target()` -> `DriveTarget: BlockTarget`** for overwrite media: whole units, a part-written unit read first, whole units straight from the caller's buffer; a write-once disc and a read-only drive refused; `set_len` refuses. Tests: unaligned writes on five media against a byte model; a cut between the read and the write leaves the unit as it was.
- **End to end with lane X's `new_volume`** (`tests/udf_burn.rs`): a new volume with files, then an appended session of folders and files, burned on CD-R, DVD-R, DVD+R, BD-R, read back through the drive, `check_append` clean, files equal. The 8 recorded images (`X:\disk-atlas-testing\y4-f\f7\`, each with an `expect.json`) through `tools/y4/check-linux.sh udf`: kernel mount (`lastblock`) and every file read back, **CLEAN on 8 of 8**.
- **UDF-level cuts** (the design's "a cut at every step leaves a disc our reader opens at its last whole VAT, or reports an unfinished disc"): power cut before every command of the first burn (38 to 41 commands) and of an appended session (20 to 24), four fates each, on the four write-once media. Appended session: the first volume always opens with the old tree, or the new session is whole (never a partial tree), `check_append` clean each time; the reader finds its way back across medium-error blocks (the CD-R pre-gap, half-written units). First burn: blank, no volume yet (before the anchor at 256), an empty new volume, an unfinished disc, or the whole tree; never part of the files. **Found and fixed in `atlas-udf`** (lane X's crate, one commit, lib tests 83 passed, clippy clean both ways): a disc cut after its volume structures and before any partition block was recorded was reported as "partition start past volume size" (corrupt), now `UNFINISHED_DISC` as the design wants. What the app should say for "no volume yet" (a disc with some blocks and no anchor) is for F8: an incomplete burn.
- **The Windows transport** (`transport::windows::WindowsTransport`, SPTD; each `unsafe` has a SAFETY comment; the advisor's review found a pointer taken from a shared borrow for the buffer the drive fills, fixed: it comes from `&mut`) and `examples/probe.rs` (read-only commands). **Measured at Medium Mandatory Level (not elevated) on a mounted ISO's virtual DVD-ROM**: a read-only handle opens but every pass-through call is refused (ERROR_ACCESS_DENIED); a handle with write access works without administrator rights: INQUIRY, TUR, GET CONFIGURATION (profile 0x0010), READ CAPACITY (last block 174, the ISO's 175 extents) answer correctly.
- Clippy `--all-targets --features testkit,fuzzing` and `--lib` clean, fmt clean; the crate's tests pass (10 + 10 + 15 + 3; the cut tests take about a minute each in debug).
- Advisor: two calls (the order of work, then the review that corrected this entry). Julian was not asked: nothing in the emulator could show a mid-track flush that adds blocks, because it was written not to; that is the open `unverified` item below, not an answered question.

**Open.**
- missing: slice 3 of F7, what is left: the **Linux `SG_IO` transport** (`transport/linux.rs`; measure over `SG_IO` on the `wsl --mount --bare` VHD's `/dev/sdX` with INQUIRY and READ CAPACITY), the **macOS transport** (IOKit SCSI task interface; if it stays a stub, F8's Open block must say so), the **burner flag** on `DeviceInfo` (`windows.rs`, `sysfs.rs`, `mounts.rs`; a path that needs no admin and is cached per device and media change; the listing must **not** open every optical drive with write access (rule 1, `write_guard`): first check whether `IOCTL_CDROM_GET_CONFIGURATION` works on a GENERIC_READ handle and use that for the flag, with SPTD and write access only at Burn), `atlas-optical` in the workspace and app `Cargo.toml`, and the 10-minute `mmc_parse` fuzz run in WSL -> F7
- missing: UDF over `DriveTarget` on rewritable media (CD-RW, DVD+RW, BD-RE with `mount_writable`, one of each operation kind) has not been run -> F7
- missing: the appended session of the end-to-end burn only creates files and folders; overwrite, rename and remove through a burn are not run (they are in `atlas-udf`'s own tests on images) -> F7
- missing: an aligned-buffer path on Windows (the transport copies every transfer whose buffer is not 4096-aligned; measure before claiming a speed, rule 5) -> F7
- missing: a failed DVD-R burn leaves its track reserved; the next burn would be refused (5/2C/00) until the track is closed; `burn` does not close a reservation it made when it fails -> F7
- missing: F8 (the burn in the app) is not started; it waits for X7 and B5 -> F8
- unverified: no real burner was reached: every media rule of the emulator (CD-R gaps 150 / 11 400 / 6 900, the DVD-R reservation and the sense codes 5/2C/00 and 5/63/00, 32-block CD-RW packets, BD-R's 32-block cluster, the pad-on-flush rule, "half a unit is unreadable") is from recall or MMC-6 as read earlier, **not checked against the draft this session** and not from a drive; the kernel mount ran on images the emulator produced -> F7
- unverified: that a **mid-track flush adds no link, run-in or run-out blocks** on CD-R (TAO) and DVD-R (incremental) is an assumption the emulator was written with; if a real drive adds them, `burn` stops before the commit with `Misaligned` and the disc is left unfinished or an append's space is used; if the draft or a drive says so, the plan or the burn order must change (lane X's plan, `ask.ps1 -Kind decide`) -> F7
- unverified: **Windows opening these VAT discs**: the 8 images renamed `.iso` and mounted with `Mount-DiskImage` came up with file system "Unknown" (no drive contents), not diagnosed: no control (an `mkudffs` VAT image) was mounted the same way, so it may be Windows's UDF driver and not our images; check with the reference fixtures before any claim; check-win's VHD queue does not suit 2048-byte-sector discs -> F7
- unverified: whether a **physical** burner is refused to a plain user (a write-access handle was enough on the virtual DVD-ROM) -> F7
- unverified: border zones of DVDÂ±R and BD-R sessions (a closed session moves the next address on a real disc; the emulator adds none), CD-RW FORMAT UNIT, defect management and sparing -> F7
- unverified: the `mmc_parse` fuzz target was not run -> F7

```
NEXT: F7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
## F7: `atlas-optical`, slice 3 (2026-12-13), DONE as far as this PC goes: the Linux transport, the macOS stub, the burner flag checked, the checks run

Resumed after a crash: the burner flag (`964e4cb`, app repo) and `10e398f` (`atlas-optical`: a failed or cut DVD-R burn leaves no reservation, tests of every operation kind through a burn and on rewritable discs) were committed without an entry; both are accounted for here. No trailer in any commit. `atlas-optical` `main` and `y4-f` at `c158e37`; `atlas-udf` unchanged (`04bfa7d` is on its `main`). New dependency (rule 7): `libc` 0.2 for `atlas-optical`'s Linux transport only (MIT OR Apache-2.0, in the app's tree already).

- **`transport::linux::LinuxTransport`** (`SG_IO`, sg v3 header; each `unsafe` has a SAFETY comment; the `ioctl` request is cast `as _` so musl builds). **Measured in WSL** with `examples/probe` (now also Linux) on the two Hyper-V SCSI disks, read-only commands only: as root INQUIRY, TUR and READ CAPACITY answer (722.9 MB = `lsblk`), GET CONFIGURATION is refused with 5/20/00 and arrives as a parsed `Error::Check`; as a plain user the open is refused by the node's own permission. Clippy (`--all-targets --features testkit,fuzzing` and `--lib`) clean on Linux and Windows.
- **macOS: a stub** (`MacTransport::open` is `Unsupported`; `cargo check --target x86_64-apple-darwin` passes). The listing's `burner` is `false` on macOS.
- **Burner flag** (`964e4cb`) checked: read-only open of the drive, GET CONFIGURATION through `IOCTL_CDROM_GET_CONFIGURATION` answers on a read handle (virtual DVD-ROM: `Some(false)`, 6.7 ms first listing, 0.4 ms cached), the Linux table parser's hostile-text tests pass in WSL, the workspace has `atlas-optical` (reached through `disk-atlas-lib`; `Cargo.lock` now has the Linux `libc` line).
- **Checks that were open and now ran**: `mmc_parse` fuzz 10 minutes, 35.5 M runs, no finding; UDF over `DriveTarget` on CD-RW, DVD-RW, DVD+RW and BD-RE (every operation kind, then all in one session; the 4 dumps through `udfinfo` and the kernel mount: CLEAN 4 of 4); the burn images of CD-R, DVD-R, DVD+R and BD-R (first, appended session, and the overwrite, rename and remove session) CLEAN 12 of 12 through `check-linux.sh udf`; the crate's own tests pass (10 + 11 + 15 + 4 on Windows, the two rewritable ones with the fixtures). A failed or cut DVD-R burn no longer leaves its track reserved (`10e398f`).
- **Windows opening our VAT discs, control** (`Mount-DiskImage`): the 8 images and an `mkudffs --media-type=cdr --vat --closed` image all come up with no file system; an `mkudffs` non-VAT image with a file mounts as UDF. So the test does not tell good VAT images from bad ones; not a finding about our images, and not an answer either.
- **Windows aligned buffer, measured and fixed** (after Julian's "Fix now"): on a mounted ISO's virtual DVD-ROM an unaligned buffer (the transport's bounce copy, which also allocated and zeroed a buffer per command) cost 46 µs more per 64 KB read and 110 µs more per 512 KB (`examples/align_bench`, 2000 reads each); the transport now keeps the bounce buffer between commands: 12 µs and 26 µs more, the bytes equal. A real drive takes at least 0.9 ms per 64 KB command (72 MB/s, a 16x Blu-ray), so the copy is at most about 1.3%; no aligned path was added. `atlas-optical` `main` at `692c3d1`.
- **The emulator's rules read against the open MMC-3 r10g draft** (design note (7)): the mid-track flush assumption is contradicted for CD-R and DVD-R (section 5.38), a CD pre-gap read should be 5/63/00; the MMC-6 draft was not fetched (guest form with personal details).
- Advisor: three calls (the order of work, the review at the commit, and the list of checks above). Julian was asked about the flush twice (first answer: keep the flush and refuse a moved address; asked again with the draft's text).

**Open.**
- missing: the burn's mid-plan flush on CD-R and DVD-R: MMC-3 r10g 5.38 (read this session) says SYNCHRONIZE CACHE during a write there forces an under-run (track-at-once pads or ends the track, DVD-R incremental links), so the flush before the commit would probably break a real CD-R or DVD-R burn; Julian's first answer (e12131902136d5, keep the flush and refuse) predates this, and he is asked again (e12131910424bf, recommended: skip the flush on CD-R and DVD-R only); on that answer: no flush before the commit on those media, the address checked after the whole stream, the emulator models the under-run, the cut and end-to-end tests rerun -> F7
- unverified: no real burner was reached (this PC has none): the emulator's rules are from recall and an open MMC-3 draft (above; MMC-6 needs T10's guest form with a name and an email, not filled in without Julian), not from a drive: the CD-R gaps (150 / 11 400 / 6 900, Orange Book timings), the DVD-R reservation and its sense codes (5/2C/00 and 5/63/00 exist in MMC-3), 32-block CD-RW packets and BD-R clusters, the pad-on-flush rule, "half a unit is unreadable", the padded end as the last recorded address; **the draft says a CD pre-gap read is 5/63/00, the emulator answers a medium error (3/11/00): not changed, the effect on `atlas-udf`'s hop-over reader is untested**; border zones of DVD±R and BD-R sessions, CD-RW FORMAT UNIT, defect management and sparing are not modelled -> F7
- unverified: whether Windows (or Linux) opens a **burned** VAT disc; the image-file test does not discriminate (above) -> F7
- unverified: whether a physical burner is refused to a plain user (Windows: a write-access handle was enough on the virtual DVD-ROM; Linux: the `cdrom` group decides, unmeasured) -> F7
- missing: the macOS transport (IOKit's SCSI task interface; needs a Mac): F8's burn sheet must say discs cannot be burned on macOS -> F8
- missing: F8 (the burn in the app, the "incomplete burn" message for a disc with some blocks and no anchor) is not started; it waits for X7 and B5 -> F8
- missing: `disk-atlas-lib` cannot be built in WSL (the workspace names its path dependencies with `X:/` paths), so Linux-only lib code (here the `/proc/sys/dev/cdrom/info` parser) is checked by extracting it into a scratch crate; the workspace would need relative paths -> Z

```
NEXT: F7 (Julian's answer on the CD-R and DVD-R flush, e12131910424bf, is applied there; the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F7: `atlas-optical`, the flush decided, the lib in WSL (2026-12-13), DONE as far as this PC goes (Julian's "Fix now" on the Open items)

No trailer in any commit. `atlas-optical` `main` and `y4-f` at `cc3f9f9`.

- **The mid-plan flush, decided by Julian (e12131910424bf, "Skip the flush on CD-R and DVD-R only") and built.** MMC-3 r10g 5.38 (the open mirror; the MMC-6 draft is behind a guest form with a name and an email, not filled in) says a SYNCHRONIZE CACHE during a write on CD-R and DVD-R forces an under-run. `burn` now writes CD-R and DVD-R as one stream, flushes once at the end and checks the next writable address then (a padded last unit is fine, anything else is `Misaligned` after the commit was written); DVD+R and BD-R keep the flush and the check before the commit. The emulator models the under-run (5/21/00 on the next write until the track is closed or the drive is power-cycled). Tests: the burn tests and the cut-before-every-command test on the nine media, the new under-run test, the UDF end-to-end tests (4), the 12 burn images through `udfinfo` and the kernel mount: all pass, CLEAN 12 of 12; clippy clean both ways.
- **`tools/y4/wsl-cargo.sh`**: the app's workspace builds in WSL now (the `X:/` path dependencies resolve through a copy of the tree and an `X:` symlink; the Windows git lists the files because a worktree's `.git` names an `X:/` path): `bash tools/y4/wsl-cargo.sh test -p disk-atlas-lib --lib cdrom` builds `disk-atlas-lib` and runs the Linux table parser's two tests in place (both pass). The first run ended on an unresolved `lzokay_native` in `atlas-btrfs` (not looked into; the second run built it).
- Earlier this session, unchanged: the Linux and macOS transports, the aligned-buffer fix, the checks (fuzz, rewritable UDF, burn images).

**Open.**
- unverified: no real burner was reached (this PC has none): the emulator's rules are from recall and an open MMC-3 draft, not from a drive: the CD-R gaps (150 / 11 400 / 6 900, Orange Book timings), the DVD-R reservation and its sense codes, 32-block CD-RW packets and BD-R clusters, the pad-on-flush rule, "half a unit is unreadable", the padded end as the last recorded address, **the under-run on a flush (MMC-3 5.38) and that one flush at the end of a CD-R or DVD-R write is harmless before CLOSE TRACK**; the draft says a CD pre-gap read is 5/63/00, the emulator answers a medium error (3/11/00): not changed, the effect on `atlas-udf`'s hop-over reader is untested; border zones of DVD±R and BD-R sessions, CD-RW FORMAT UNIT, defect management and sparing are not modelled -> F7
- unverified: whether Windows (or Linux) opens a **burned** VAT disc; `Mount-DiskImage` of an image does not discriminate (the `mkudffs` VAT control fails the same way) -> F7
- unverified: whether a physical burner is refused to a plain user (Windows: a write-access handle was enough on the virtual DVD-ROM; Linux: the `cdrom` group decides, unmeasured) -> F7
- missing: the macOS transport (IOKit's SCSI task interface; needs a Mac): F8's burn sheet must say discs cannot be burned on macOS -> F8
- missing: F8 (the burn in the app, the "incomplete burn" message for a disc with some blocks and no anchor) is not started; it waits for X7 and B5 -> F8

```
NEXT: F8 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F8)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F7: the CD pre-gap read, the hardware-bound items asked (2026-12-13), DONE as far as this PC goes

No trailer in any commit. `atlas-optical` `main` and `y4-f` at `1720231`.

- **Fixed: a read that meets a CD pre-gap or lead area now answers ILLEGAL REQUEST / 5/63/00** (MMC-3, the CD part of READ), not a medium error; flush gaps and half-written units stay medium errors. The emulator test asserts it; the burn tests (12), the emulator tests (15) and the UDF end-to-end tests (4, including the cuts on CD-R) pass, so `atlas-udf`'s reader copes with the other code; clippy clean.
- **What is left needs a physical burner.** Julian answered (e12131927219e2): "Hand them to the first real drive", so they are no longer F7's; nothing in them can be checked on this PC, and a wrong rule fails safe (the burn refuses a moved address, the cut tests keep the disc readable).

**Open.**
- unverified: no real burner was reached (this PC has none): the emulator's rules are from recall and an open MMC-3 draft, not from a drive: the CD-R gaps (150 / 11 400 / 6 900, Orange Book timings), the DVD-R reservation and its sense codes, 32-block CD-RW packets and BD-R clusters, the pad-on-flush rule, "half a unit is unreadable", the padded end as the last recorded address, the under-run on a flush and that one flush at the end of a CD-R or DVD-R write is harmless before CLOSE TRACK; border zones of DVD±R and BD-R sessions, CD-RW FORMAT UNIT, defect management and sparing are not modelled (Julian, e12131927219e2: "Hand them to the first real drive", the first session that has a physical burner takes it) -> Z
- unverified: whether Windows (or Linux) opens a **burned** VAT disc; `Mount-DiskImage` of an image does not discriminate (the `mkudffs` VAT control fails the same way) (Julian, e12131927219e2: "Hand them to the first real drive", the first session that has a physical burner takes it) -> Z
- unverified: whether a physical burner is refused to a plain user (Windows: a write-access handle was enough on the virtual DVD-ROM; Linux: the `cdrom` group decides, unmeasured) (Julian, e12131927219e2: "Hand them to the first real drive", the first session that has a physical burner takes it) -> Z
- missing: the macOS transport (IOKit's SCSI task interface; needs a Mac): F8's burn sheet must say discs cannot be burned on macOS -> F8
- missing: F8 (the burn in the app, the "incomplete burn" message for a disc with some blocks and no anchor) is not started; it waits for X7 and B5 -> F8

```
NEXT: F8 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F8)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## F8: the burn in the app, slice 1 (2026-12-13), PARTLY DONE: the change list on a disc, Burn in the pending bar, the guard as a tested rule

Resumed after a crash: the previous session left `fs/disc.rs`, `fs/disc_tests.rs` and the `RebuildFormat::Udf` wiring uncommitted; they are kept and committed (`58a9c58`, rebased onto `dev` with X5 and B7 first). No trailer in any commit. `atlas-udf` `main` at `5bac2c9` (lane X's crate, fast-forwarded from the sibling worktree `atlas-udf-y4f`). **Advisor: two calls (after the reading; at the first commit, which counts as moment 3 for this slice; its answer ordered the fixes below).** The app and the lib compile; clippy (`--workspace --all-targets --all-features -D warnings` and `-p disk-atlas-lib --lib` with no features) is clean.

- **The engine half (`fs/disc.rs`, from the crashed session, now tested)**: `prepare` reads the drive (reads only), replays the `ChangeList` onto the disc's UDF volume (`UdfAppend` for write-once discs, `mount_writable` over `DriveTarget` for rewritable ones), builds the plan; `BurnJob::run` streams it through `atlas-optical::burn`; `verify` reads every written file back and compares it with its source; `open_drive` opens a burner **with write access, called only by Burn**. Fixed this session: a typed `atlas_udf::is_no_anchor` (new in `atlas-udf`, test, CHANGELOG line) replaces matching on the error text; the "cut off" message now says "or damaged"; a test shows a full BD-R's blank volume lays out under 2048 sectors in memory (`blank_base` is not a 25 GB `Vec`).
- **Outside checker through THIS chain** (the change list replayed, not `atlas-optical`'s own plans): 12 burn images (blank CD-R, DVD-R, DVD+R, BD-R: first burn with files and folders; appended session with create, overwrite, rename, move and remove; a third session removing a folder) and 4 rewritable ones (CD-RW, DVD-RW, DVD+RW, BD-RE: every operation kind through `DriveTarget`), with an `expect.json` each, in `X:\disk-atlas-testing\y4-f\f8\`: **`tools/y4/check-linux.sh udf` CLEAN 16 of 16** (`udfinfo`, kernel mount, every file's size and SHA-256). The cut test through the app's chain passes (never part of a tree, the next burn still works).
- **The app**: `Disk.burner` (from the device listing). **The optical guard is a rule now** (`disc_offer`, table test): a disc is offered Enable writing only in a burner on a UDF volume; a non-burner drive, macOS ("Discs cannot be burned on macOS yet"), an ISO 9660 disc and an unreadable one say why; `write_target` stays `None` for any optical disk (a disc has no device path to open for writing), and the test says `write_offer` is not the path. Enable writing mounts B5's `PendingFs` with `RebuildFormat::Udf` over the disc's read mount (nothing reaches the drive); the confirmation says "nothing reaches the drive until you press Burn" and that write-once space is used for good. The pending bar says **Burn** on a disc (`BurnView`, `Phase`): the question (what is written, the disc stays open by default, every file is read back), then a bar with "Reading the disc…", "Burning… 41%", "Verifying… 12%", a determinate band and **Cancel** (stops between chunks; a write-once disc keeps what was written). After a finished write the list is discarded and the disc is read again **whatever the read-back does** (a cancelled or failed Verify is its own notice, "the files were not checked", and never leaves a burn that already happened armed); the reopen reads the disc's new extent (last LBA + 1) so an appended session's VAT is found; a write that fails after it started marks the disc **stale**: another Burn is refused until writing is turned off and on again (the list was made against the old tree). Turning writing off with changes pending is refused with a notice.
- Tests: `disc_offer` table, the confirmation text, the burn question, the notice for every outcome (`outcome_text`), the shared progress numbers; 8 lib tests in `fs/disc_tests.rs` (7 with `--include-ignored`: the rewritable one needs `ATLAS_OPTICAL_UDF_FIXTURES`; `ATLAS_DISC_DUMP=<dir>` writes the images).
- **Not done, deliberately: Julian was not asked anything.** Nothing contradicts the design.

**Open.**
- missing: **a blank disc cannot be reached in the app**: it lists as a whole-disk row (`SourceKind::WholeDisk`, availability from `prepare`), `write_offer` only looks at a volume, so Enable writing is never offered on it; `disc::blank_base` is built and tested but nothing calls it. Also the disc rows ("Blank DVD+R", "DVD+R, 1.2 GB free, appendable"). Decision needed first: F7 measured that a read-only handle on Windows refuses pass-through, so disc status and free space need either a write-access `Drive` opened at the Enable-writing click (read commands only until Burn) or the IOCTL path the burner flag uses; record the choice under "Changes during build" -> F8
- missing: **no options UI**: Finish disc (so it can never be turned on) and Verify are fields of `DiscState` with no control; speed, time left and eject-when-done are not shown; the design's burn *sheet* is a bar here (progress and Cancel in the pending bar), a departure to show Julian and lane U (the line in `lane-u.md`) -> F8
- missing: a source that **changed** after it was recorded (size or time) is not listed before the burn, and there is no "skip this file" choice (§10 rule); only a missing source is listed, because `Change::AddFile` records no size (a recorded length in `rebuild.rs` is B's shared type: ask or do it as a small rebased commit) -> F8
- missing: **no host dismount or lock** before the first write (§10 "exclusive access": Windows lock and dismount the disc's volume, Linux udisks2 unmount through `mounted_volumes` and `unmount`, macOS not at all); the code path does not exist yet; it does nothing on an emulated drive but must exist before a real burn -> F8
- missing: the in-place (rewritable) path ignores `cancel` and reports progress only at the end (no progress or time left for CD-RW, DVD+RW, DVD-RW, BD-RE) -> F8
- missing: **the emulated burner in the running app** (slice 3): a cargo feature (not default) that lists an emulated drive backed by an image under `X:\disk-atlas-testing\y4-f\f8\`, with the disc read mount, the reopen and `open_drive` all going through one function the setting swaps; dark and light screenshots of Enable writing, the bar, the question, the progress and the notices; driven on a blank, an appendable and a rewritable disc -> F8
- unverified: while driving, confirm Delete on a disc's pending view records `Remove` and not a move into a bin folder (`finish_enable` sets a bin context; a bin folder burned on a write-once disc wastes space for good) -> F8
- unverified: the reopened disc really shows the new files after an appended session in the app (the extent is read from `capacity()`; no app-level test reaches it; the emulated-drive run in slice 3 shows it) -> F8
- unverified: `write_target` returning `None` for an optical disk has no test of its own (the `disc_offer` test covers the offer, not the target) -> F8
- unverified: a VAT whose tag checksum or identifier bytes are damaged cannot be told from a sector that was never written: the disc reads as unfinished, not damaged; and a torn VAT sector in a first burn reads as damage, not unfinished (the cut judge is whole sectors); the app words `Incomplete` as "cut off or damaged" and no more -> X7
- missing: the macOS transport (IOKit's SCSI task interface; needs a Mac): the burn is refused there with its own sentence (`disc_offer`, tested); the Burn sheet needs nothing more -> F8 (done: the sentence); the transport itself -> Z
- unverified: no real burner was reached (this PC has none); every media rule is the emulator's (see F7's Open block) -> Z

```
NEXT: F8 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane F -Unit F8 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
