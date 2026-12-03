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
