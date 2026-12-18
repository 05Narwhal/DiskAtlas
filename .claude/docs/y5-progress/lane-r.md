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

## R2: WIM and Android sparse images (2026-12-15)

**State found.** The previous session of R2 had finished the `atlas-simg` crate (committed in its repo, with a fuzz target and capabilities) and left the app side uncommitted: the dependency, `ImageFormat::AndroidSparse`, the sniff and a test pasted inside the qcow2 test (so it did not compile). I moved the test out, ran it, and committed that as `bea46c7`. Nothing of WIM existed.

**Built.**
- **Android sparse (`atlas-simg`, `MIT OR Apache-2.0`, in `Libraries\Rust\atlas-simg`, already on its `main`)**: a block source over raw, fill, don't-care and CRC chunks; the app sniffs the magic (`image::detect`) and opens it like any image, so the filesystem inside (ext4 `system.img`, `super.img`) opens through the usual probe. Test `android_sparse_is_sniffed_and_opens_as_the_expanded_disk` (lib), and the crate's own tests (checked against `simg2img` by the previous session).
- **`atlas-wim` (new, `MIT OR Apache-2.0`, `Libraries\Rust\atlas-wim`, `main`, hooks path set, nothing published)**: header, resource table, XML image names, image metadata (security data, dentries, alternate-stream entries: the first unnamed stream holds the hash), reparse points as symlinks with their target (printed name first), stored / XPRESS-Huffman / LZX chunks of any size the format allows, 4-byte and 8-byte chunk tables, files streamed chunk by chunk into a `Write`. Hard links and duplicates share one resource. More than one image: each is a folder `N - name`; one image: its tree at the top. Version 0x0E00 (what wimlib writes for LZMS) is accepted; solid resources and LZMS are refused with a clear error. `#![forbid(unsafe_code)]`, the hostile-byte lints clean for the library with and without features, a fuzz target in `fuzz/` (not run: Linux or macOS only), README, capabilities (`tests/capabilities.rs`).
- **App**: `ArchiveFormat::Wim` in `archive/mod.rs` (detect by magic, `wim.rs` lists and opens through the extraction cache with progress and cancel as for CAB), `.wim` in the kind table and the format names, `atlas-simg` and `atlas-wim` in the capability list (the two "planned" rows removed), `docs/capabilities.md` regenerated.

**Verified.**
- `atlas-wim`: `cargo test` (small committed fixtures made by wimlib, XPRESS and LZX: tree, link target, empty folder, text over one chunk, SHA-1 of an incompressible file; header bit flips, cuts every 37 bytes and a flip every 7th byte of the data: no panic) and the bigger set (`X:\disk-atlas-testing\y5-r\wim\out`, `ATLAS_WIM_FIXTURES`: none, XPRESS, LZX, XPRESS with 4 KiB chunks, LZX with 64 KiB chunks, two images, a 700 KB text file, a 300 KB random file, a symlink) with every file compared byte for byte with its source. Clippy `-D warnings` all targets all features and `--lib` no features: clean.
- App: `cargo test -p disk-atlas-lib --lib wim` and `image::`: 20 pass (WIM opens as a folder and reads its files; damaged WIMs, cut and bit-flipped, are errors). `cargo fmt --all --check` clean; clippy of `disk-atlas-lib --lib --all-features` clean.
- Not done: no screenshot (no UI was added: a WIM and a sparse image open through the existing archive and image paths); no speed claim made.

**LZMS: not built, and why.** I wrote a decoder (range coder with the 64-bit probability history, the backward Huffman stream, adaptive Huffman codes rebuilt every 1024/512 symbols with a length-limited builder, the slot tables read out of `libwim.so` as data, LZ and delta matches, a lagging recent-offset queue). It decodes a 20 000-byte test file correctly for the first 8 940 bytes (eight Huffman rebuilds, every probability clamp) and a metadata resource up to the 56th item, then misreads the Huffman bit stream at one literal: our canonical code does not contain the code the bits need. The rebuild schedule (1024, tested at 1000 to 2048), the tie order (symbol ascending, leaf before merged node), the clamp (63) and the initial history were each shown right by the failures their alternatives cause, so what is left is a detail I could not find without more reference. Per the rules a half-right decoder is worse than none, so the shipped `lzms.rs` refuses the chunk with "LZMS-compressed WIM resources are not supported yet". The work in progress is `X:\disk-atlas-testing\y5-r\wim\lzms-wip.rs` with the example `chunk-example.rs`; the oracle is a `wimcapture --compress=LZMS` file of random bytes over a 40-letter alphabet (`dsrc\a40.bin`, `dout\data.wim`). Also needed afterwards: LZMS output goes through an x86 filter (not written), and a SHA-1 check of each LZMS resource should stay on until it has run against real executables.

**Changes during build.**
- A new crate `atlas-wim` instead of a module: rule 10. Capability ids: `wim` (kind Archive) and `simg`; the planned rows `wim` and `android-sparse` were dropped.
- WIM images are folders `N - name` only when there is more than one.
- `fs/capabilities.rs`: `crates` array 30 to 32. `docs/capabilities.md` was regenerated and also picked up lane A's "Verify after write" rows from the shared `atlas-fs-core`; whoever merges last regenerates it (`DISK_ATLAS_UPDATE_CAPABILITIES=1 cargo test -p disk-atlas-lib --lib the_capability_page`).

**Advisor.** Not called (R2 is not an A unit; no writer).

**Fixed after the hand-off (same day).** Split sets now open directly: `archive/split.rs` (`is_split_first`, `open_set`, `set_name`) lays the volumes end to end as one `BlockSource` (no joined copy), and `open_archive_file` in the app uses it when a `.001` has a `.002` beside it; the archive shows under its name without the number. Test: the split-writer test now also opens every set (zip, 7z, tar flavours, encrypted) through it and checks the tree; `cargo test -p disk-atlas-lib --lib writer_split` 2 pass, clippy `-D warnings` of `disk-atlas` all targets clean, `disk-atlas-lib` clean apart from lane A's line below. `state/transfers.rs`: `dev` is an ancestor of this branch and the hunk is committed, so the rebase is whoever merges second.

**Open.**
- unverified: LZMS decoding (and solid `.esd` resources) -> R3 or Z, only if Julian wants it; start from `X:\disk-atlas-testing\y5-r\wim\lzms-wip.rs`; needs the missing detail in the literal code, the x86 filter, solid resource headers
- unverified: tar.xz memory and speed on a large tree (no benchmark run; no speed claim made) -> Z if wanted
- unverified: `state/transfers.rs` hunk (R1's `split`, five lines) against lane Q's uncommitted changes -> whoever merges second rebases
- unverified: WIM on a real Windows `install.wim` (made by DISM; only wimlib-made files were read) -> hand-check by Julian, or Z with a captured image via the admin runner
- unverified: Android sparse image of a real `system.img` (only generated images) -> hand-check
- unverified: split-set reading in the running app (engine-tested only, no screenshot) -> hand-check
- unverified: `cargo clippy -p disk-atlas-lib --all-targets` has one `collapsible_if` in `fs/capabilities.rs:264` and `every_proof_points_at_something_that_exists` fails on an `hfs` proof -> lane A (not mine)
- unverified: the fuzz target of `atlas-wim` was not run (Linux or macOS, nightly) -> Z

## R3: EROFS (2026-12-15)

**State found.** The previous session of R3 left `atlas-erofs` written but uncommitted (no commit in its repo, no README, not hooked into the app). I added README, CHANGELOG, capability proofs, committed it to `main` (`a750828`, `MIT OR Apache-2.0`, hooks path set, nothing published) and hooked it in.

**Built.**
- **`atlas-erofs`** (`Libraries\Rust\atlas-erofs`): compact and extended inodes, 1 KiB and 4 KiB blocks, plain / inline / chunked / fragment / deduplicated data, compressed clusters (LZ4 legacy and current, LZMA, DEFLATE, Zstandard), xattrs, hard links, symlinks, special files. A feature it cannot read (metadata compression, `incompat 0x180`) is refused by name. `#![forbid(unsafe_code)]`, the hostile-byte lints, a fuzz target in `fuzz/` (not run).
- **App**: `Content::Erofs` in `fs/probe.rs` (magic `0xE0F5E1E2` at byte 1024), mounted through `fs::erofs`; `.erofs` in the kind table; `atlas-erofs` in the capability list (the "planned" row removed, `crates` 32 to 33), `docs/capabilities.md` regenerated.

**Verified.**
- Crate: `cargo test` (every layout and compressor read back byte for byte, xattrs, cut and bit-flipped images, an oversized cluster is an error): pass. Clippy `-D warnings` all targets and `--lib` with no features: clean.
- Differential in WSL, images made by `mkfs.erofs`: our manifest (path, kind, mode, owner, size, SHA-256 or link target) equals the one taken from the Linux kernel's `mount -t erofs` for lz4, lz4legacy, plain, chunk, frag and extended (418 entries each, SAME). Our manifest equals the source tree's for 19 images (all of the above plus b1024, compact, dedupe, deflate, dirz, lz4big, lz4hc, lzma, lzmabig, tail, uuid, zstd). The kernel in WSL refuses LZMA, DEFLATE and Zstandard images, so those are checked against the source tree only.
- App: `cargo test -p disk-atlas-lib --lib` erofs, probe, capabilities: pass except the `hfs` proof below; `cargo fmt --all --check` clean; `cargo check -p disk-atlas` clean. No UI was added, so no screenshot. No speed claim.

**Changes during build.** `diff.sh` hashed a fifo and hung: fixed to list non-regular files without reading them. Kernel mounts from `/mnt/x` hang in WSL: the images are copied to `/tmp` first.

**Advisor.** Not called (R3 is not an A unit).

**Fixed after the hand-off (same day, on Julian's "fix now").**
- `fsck.erofs` (WSL, root): rc 0 on nine images (lz4, lz4legacy, lzma, deflate, zstd, plain, chunk, frag, extended); `fsck.erofs --extract` of lzma, deflate, zstd, lz4 and frag equals the source tree (`diff -rq`, fifo and symlink lines excluded). Our reader had already matched the source tree on all of them, so the native tool and ours agree, including the three compressors the kernel in WSL refuses.
- Fuzzing, which had not been run: `atlas-erofs` had no fuzz crate (an empty folder), so I wrote `fuzz/Cargo.toml` and `fuzz/fuzz_targets/erofs.rs` (mount, walk, read the start of every file). **It found a real bug in the first run**: a packed inode whose fragments pointed at the packed inode recursed until the stack overflowed. Fixed (`is_packed`: the packed inode's own data may not use fragments), regression test `a_packed_inode_that_points_into_itself_is_an_error` with the crash file as a 33 KB fixture. After the fix: `atlas-erofs` 65 198 runs in 301 s, `atlas-wim` 101 272 runs in 241 s (WSL, nightly, seeded with the fixtures), no crash. Crate commit `ef57377`.

**Open.**
- missing: metadata compression and the 48-bit layout (`incompat 0x180`; `mkfs.erofs -m`, `-E 48bit`, `dot-omitted`, Linux 6.15 and 6.17) are refused by name, not read: they need the metabox inode and 48-bit addressing, and the only documentation available here is the man page, which does not give the on-disk layout (clean room: no source) -> Z, only if Julian wants it and a layout document is found
- missing: LZMS decoding (and solid `.esd` resources) of `atlas-wim`: the previous attempt stopped at one literal's Huffman code and a half-right decoder is worse than none -> Z, only if Julian wants it; start from `X:\disk-atlas-testing\y5-r\wim\lzms-wip.rs`
- missing: tar.xz memory and speed on a large tree: no benchmark exists for the writer and no speed claim is made -> Z if wanted
- unverified: WIM on a real DISM-made `install.wim` and an EROFS or Android sparse image of a real `system.img` (only generated files; needs an image only Julian has) -> hand-check
- unverified: split-set reading in the running app (engine-tested only, no screenshot) -> hand-check
- unverified: `state/transfers.rs` hunk (R1's `split`, five lines) against lane Q's uncommitted changes -> whoever merges second rebases
- unverified: `cargo clippy -p disk-atlas-lib --all-targets` one `collapsible_if` in `fs/capabilities.rs` and `every_proof_points_at_something_that_exists` fails on an `hfs` proof -> lane A (not mine)

**Hand-off.**

```
NEXT: Z (lane R is done)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

**From A6 (2026-12-16):** `ArchiveFs::open` on a link now returns the stored target path (the rule of `FileSystem::open`), so a link no longer fails with `Unsupported` (`archive/mod.rs`, tests in `archive/tests.rs`). Open for R if it reopens: archives report owner 0 where nothing is stored, and `tar.rs` lists a tar hard link as `Symlink`, so it opens as its path text.

**Stop for tooling restart (2026-12-18).** The manager asked for a stop. No work was in progress: the worktree was clean at commit `400ac402`, and nothing was half-written. Lane R is still done as described above; the only thing left is the Open list. No new work was started and the app was not opened.
