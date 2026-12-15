# Y5 lane R progress

## A1 gap list for lane R (generated from the capability descriptions, 2026-12-15)

**Tier 3 missing feature or limit**

- Archives (ZIP, TAR, 7z, RAR), write side, Create: partial (creation exists in part (crates/lib/src/archive/write.rs): lane R finds out what, then builds ZIP, 7z and TAR)

## R1: creating archives (2026-12-15)

**What the writer made before R1** (`crates/lib/src/archive/write.rs`, the "Compress…" sheet `components/compress_sheet.rs`, the job in `state/transfers.rs`): ZIP (deflate or stored, AES-256 per entry), 7z (LZMA2 or Copy, non-solid, AES-256 with an encrypted header), tar.gz and tar.zst, levels 0 to 9, a password for zip and 7z, progress and cancel, written to a `.partial` file next to the destination and published by hard link without ever replacing a file. It streams source to archive (no staging of the sources) and the job already ran in the transfers queue and bottom bar.

**Built.**
- `WriteFormat::Tar` and `WriteFormat::TarXz`. tar.xz uses `lzma_rust2::XzWriterMt` (the crate was already a dependency; only its `encoder` feature was added in the root `Cargo.toml`, with a comment): blocks of three dictionaries (1 to 64 MiB), at most 4 worker threads, so the memory held is bounded by workers x block. Level 0 to 9 is the xz preset. Plain tar ignores the level (the sheet hides the row). The password refusal covers every tar format.
- **Split volumes** (`CreateOptions::split`, `CreateResult::volumes`, `MIN_SPLIT` 64 KiB, `MAX_VOLUMES` 9999): any format is cut into `name.ext.001`, `.002`, … (7-Zip's convention; `cat` or `copy /b` joins them). Zip and 7z seek back to patch their headers, so the output is a seekable `Volumes` writer that maps an offset to (volume, offset) and keeps one volume open: nothing is written twice and no unsplit copy exists. An archive that fits in one volume is published as a plain `name.ext`. Publishing a set is all or nothing: every name must be free, the volumes are hard-linked (or renamed on volumes without hard links, and renamed back if a later one clashes), and the next free `name (2).ext.001` is tried on a clash. Cancel or error removes every temp volume.
- App: format chips zip, 7z, tar, tar.gz, tar.xz, tar.zst; a Split row (Off, 100 MB, 700 MB, 1 GB, 4 GB = FAT32's largest file) with a one-line hint once a size is chosen; the sheet is 480 px wide (was 400) to hold six chips; the Level row is hidden for plain tar. The finished notice says "Created name.7z.001 and 2 more volumes." `state/transfers.rs` (Q's file) got one small hunk: `Work::Compress` carries `split` (five lines plus the notice text).
- Reader fix found by the new tests: a `.tar.xz` or `.tar.zst` whose first file is incompressible has its first 512 decoded bytes beyond the 64 KiB detection head (LZMA2 stores incompressible data in 64 KiB chunks), so it showed as a single file. `archive::detect` now also trusts a `.tar.xz`, `.txz` or `.tar.zst` name when nothing decoded.

**Verified.**
- Engine tests (`cargo test -p disk-atlas-lib --lib archive`, 37 pass): every format and level round-trips through our reader (tar and tar.xz added), tar formats refuse a password, split sets for zip, zip+password, 7z, 7z+password, tar, tar.gz, tar.xz at 700 KiB and zip and 7z at 64 KiB (about 80 volumes, so header patches land in old volumes) join into an archive our reader reads, volume sizes exact, no unsplit file left; a set that fits is a plain file; a size under the minimum is a limit error; a taken `.002` moves the whole set to `(2)`; cancel mid-split leaves nothing.
- Outside checkers (WSL, `X:\disk-atlas-testing\y5-r\r1-check.sh` on the output of the ignored test `write_for_outside_check`): `7z t` (zip, 7z, split `.001` sets, `-phunter2` for the encrypted ones), `unzip -t`, `tar -tf`, `-tzf`, `-tJf`, `--zstd -tf`, `xz -t`, `cat split.* | tar -t…` for four tar flavours: all 19 pass; the big file extracted from `plain.7z`, `plain.tar.xz`, the encrypted split 7z and the split zip has the same SHA-256.
- Gates: `cargo fmt --all --check`; clippy `-D warnings` for `disk-atlas-lib` (all targets, all features, and `--lib` with no features) and `disk-atlas` (all targets); the six `compress` tests of the app.
- UI by screenshot of the running window (by pid, scratch profile `y5-r`, PrintWindow), see "Screenshots" below.
- No speed claim is made.

**Screenshots** (running window by pid, scratch profile `X:\disk-atlas-testing\profiles\y5-r`, PrintWindow, input posted to the window; files in `X:\disk-atlas-testing\y5-r\shots\`): `sheet-dark-zip.png`-style dark shots (`now.png` zip, `sheet-dark-7z-split.png`, `sheet-dark-tar-split.png`: six format chips fit the 480 px card, Level hidden for tar, Password hidden for tar, the split hint shown once a size is chosen), light shots `sheet-light-zip.png` and `sheet-light-tarxz-split.png`, and a real job: a 250 MB folder as 7z with 100 MB volumes made `Big.7z.001` (100 MB), `.002` (100 MB), `.003` (50 MB) and the bar notice "Created Big.7z.001 and 2 more volumes." (`job-done.png`); `7z t Big.7z.001` in WSL says "Everything is Ok". A tar.xz made from the sheet passes `xz -t` and `tar -tJf`. Not captured: the mid-job bottom bar frame (the 250 MB store-level job finished before the capture).

**Changes during build.**
- Split convention: raw `.001` volumes for every format (not zip's own `.z01` set): Windows Explorer cannot open a split zip, 7-Zip can, and one convention keeps the code to one writer. Documented in the sheet's hint.
- Sizes are binary (700 MB = 700 MiB, a CD); "4 GB" is 4 GiB minus one byte.
- 7z stays non-solid (unchanged): ratio is lower than 7-Zip's solid default, memory stays bounded.

**Advisor.** Moment 1 (approach: check `atlas-archive` holds no writer, so the code stays in `archive/write.rs`; a seekable splitter instead of split-after-write; tar.xz through the existing crate's encoder; Q's file as one small hunk).

**For R2.** New crates `atlas-wim` and `atlas-simg` go in `Libraries\Rust` with sibling worktrees `atlas-<crate>-y5r` on branch `y5-r`; `MIT OR Apache-2.0`. The reader side to hook into: `crates/lib/src/archive/mod.rs` (`detect`, `ArchiveFs::open`) for WIM as an archive-like tree; Android sparse as a block source (`io/image/`). Work in `.worktrees/y5-r`; build with `CARGO_BUILD_JOBS=3`. `lzma-rust2` 0.25 is in the workspace with `encoder` now (XPRESS/LZX/LZMS decoders for WIM are not in it).

**Open.**
- unverified: our own reader does not open a split set (`.001`): a split archive is read by joining it first (the test does) or by 7-Zip -> R1 follow-up, only if Julian wants it
- unverified: the 4 GB (FAT32) volume size against a real FAT32 stick (no device testing in Y5) -> hand-check
- unverified: tar.xz memory and speed on a large tree (no benchmark run; no speed claim made) -> Z if wanted
- unverified: `state/transfers.rs` hunk rebased on lane Q's uncommitted changes (Q has the file modified in its worktree) -> whoever merges second rebases; the hunk is five lines
