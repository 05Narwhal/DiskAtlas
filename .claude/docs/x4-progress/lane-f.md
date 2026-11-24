# X4 lane F progress

## F1 (2026-11-21): real images. Done at engine level; in-app screenshots NOT taken

Scripts: `tools/test-images/make-linux-images.sh` and `make-vm-images.sh` (run in Kali WSL as root; output in `tools/test-images/out/`, git-ignored). They populate with the mkfs tools themselves, not a mount: the WSL kernel has no btrfs and refuses XFS v4. LUKS password: `atlas-test`. qemu-img came from Kali (`/usr/bin/qemu-img`), not the Android SDK copy.

Each image checked with `atlas_check --read-data` (`ATLAS_LUKS_PASSWORD=atlas-test` for LUKS): mounts, walks, reads all data, 0 errors.

| Image | Result |
|---|---|
| xfs-v4, xfs-v5 | opens, 7 entries, data read ok |
| btrfs-plain, btrfs-zstd, btrfs-zlib (`mkfs.btrfs --rootdir --compress`) | opens, data read ok (compression confirmed by free-space difference) |
| luks1-ext4, luks2-argon2id-ext4, luks2-argon2id-xfs | unlock and walk, data read ok (1.8 s, 4.2 s, 5.0 s unlock) |
| fat32 in VHD dynamic, VHD fixed, VHDX, VMDK monolithicSparse, VMDK streamOptimized | open, FAT32 walks, data read ok |
| fat32 in VDI | **was broken, fixed**: qemu-img writes header size 384, reader demanded 400 (`image/vdi.rs`, `MIN_HEADER_SIZE`, test `qemu_img_header_size_384_opens`). Opens after the fix. |

Not done: HFS+ inside the VM images (no `mkfs.hfsplus` in Kali; FAT32 only). Btrfs has one compression algorithm per image, not both in one.

### Left / asks
- **In-app check and screenshots not done.** Another lane's instance (`after.exe`, scratchpad of another session) holds the single-instance pipe `DiskAtlas-<user>` (no override), so two launches of the old main-checkout exe with `xfs-v5.img` and `luks2-argon2id-xfs.img` were forwarded into that window instead of a window of mine. This worktree's app was also not built (the lib build alone took 13 min). Do in-app opening when no other instance runs: build `cargo build -p disk-atlas`, open each image, screenshot the unlock prompt for LUKS.
- **Ask Julian:** run `tools\make-bitlocker-test-vhd.ps1` elevated once (F3 needs its VHD). Not yet done.
- Julian's items: 21 (LUKS) and 22 (VHD/VHDX/VMDK/VDI, XFS, Btrfs) engine-verified; 20 prep pending.

## F2 (2026-11-22): NTFS core reader. Done; checkpoint checks below

`crates/lib/src/fs/ntfs/` (boot, record, attr, runs, index, node, upcase, le, mod, test_volume, fuzz_seeds), `fuzz/fuzz_targets/ntfs_mount.rs` + `[[bin]]`, `pub mod ntfs;` in `fs/mod.rs`. Built by `opus-engineer` from public format docs; lead reviewed `runs`, `record`, `index` and the attribute-list code in `node` against rule 2: every disk value goes through checked/saturating arithmetic or the `le` accessors, run LCNs are range-checked against the volume, the index walk has a visited-VCN set, depth cap 32, block and entry caps, and `FileData::read_at` always makes progress. No `unsafe`.

Real images: `tools/test-images/make-ntfs-images.sh` (mkntfs + ntfs-3g mount; 4 KiB clusters, 512-byte clusters, 4Kn sectors; per-image `.sha256` manifests; out/ is git-ignored). All three mount (label AtlasTest), 21 of 21 manifest files hash correctly, `many/` lists 3000 entries, `MANY/F0100.TXT` found case-insensitively by B-tree descent, `sparse.bin` is 2100000 bytes with the marker at 1048576, the 250-char name lists. 15 NTFS unit tests pass.

Not done in F2 (F3 or later): LZNT1 (a compressed or EFS file fails `open` with `Unsupported`), named streams, reparse targets, hard links as links, the index `$BITMAP`, `Metadata.attributes`, **wiring into `probe.rs`** (`Content::Ntfs` still mounts to `None`), the app. `EntryFlags` has only HIDDEN, so system maps to it as in exFAT. Listings take size/mtime/hidden from the index entry (can lag the record, as on Windows); `metadata` reads the record.

Bounds the builder chose, none from the spec: cluster size <= 2 MiB, record size a power of two 512..64 KiB, fixup stride always 512, runs per attribute 2^20, attribute list 1 MiB / 65536 entries, 1024 extension records per file, index depth 32, 2^24 blocks and 2^26 entries per folder. A `$UpCase` of any size but 128 KiB selects a built-in fold; `lookup` falls back to a scan for a non-file-name collation.

Surprise: ntfs-3g allocates every file contiguously however it is written (it allocates from a last-position hint, not into holes), so no real image has a multi-run file. Multi-run is covered by the built volume (attribute list + extension record) and `sparse.bin` (3 runs). Truly fragmented real images need a Windows-made volume (F3's BitLocker VHD will have some).

Not run: the fuzz target (no fuzzing on Windows; it is read against `exfat_mount.rs`, not compiled). Run it on Linux: seeds with `DISK_ATLAS_FUZZ_SEEDS=$PWD/fuzz/seeds cargo test -p disk-atlas-lib --lib write_fuzz_seeds -- --ignored`, then `cargo +nightly fuzz run --fuzz-dir fuzz ntfs_mount ...`.

### Asks
- Lane S: none (no `unsafe`). F3 wires probing; lanes L/P untouched.
- Julian: still to run `tools\make-bitlocker-test-vhd.ps1` elevated (F3 needs it). Items: 5 (NTFS reader) engine-verified on real images; wiring and in-app view come in F3.

Checkpoint (2026-11-22): fmt, clippy --workspace -D warnings, cargo test --workspace all green (lib 1380 passed, app 1118). Rebased on dev (S1) and re-tested; dev fast-forwarded to 83d0f6c with `git fetch . x4-f-ntfs:dev` (the main checkout is on lumen-select, not dev). No screenshot: no UI in F2.

## F3 (2026-11-22): NTFS compression, streams, links, wiring. Engine done; BitLocker end to end and in-app view NOT done

Built: `ntfs/lznt1.rs` (decoder) and `ntfs/compressed.rs` (compression-unit reader over the run list; `opus-engineer`, lead reviewed against rule 2), `ntfs/reparse.rs` (symlink and junction targets, other reparse tags leave the file as it is), named `$DATA` streams as xattrs (`xattrs`, `read_xattr`, names compare with the volume's `$UpCase`; at most 128 streams, 1024 pieces), `Metadata.attributes` = stream count, hard links stay one node, a link (even to a folder) is a `Symlink` with `LINKS_TO_DIRECTORY` and is never followed. EFS still fails `open` with `Unsupported`. `probe.rs` mounts `Content::Ntfs`; a BitLocker volume unlocked in-house now goes through the NTFS reader. App: the "NTFS has no reader" texts are gone; an NTFS partition of a disk Windows has mounted is still read through the Windows volume (W1), the in-house reader serves images, unlocked containers and unmounted disks (`state/sources.rs::through_windows`, `components/sidebar.rs`).

Real data: `tools/test-images/make-ntfs-compressed.sh` (ntfs-3g `compression`) makes `ntfs-compressed.img`; `a_real_compressed_image_matches_its_manifest` hashes all 5 files correctly (text.txt 2000000 bytes in 249856 on disk, mixed.bin 800000 in 241664, random.bin stored raw, small.txt resident-sized). The agent's own encoder was therefore not the only check on the decoder.

Checkpoint: fmt, clippy --workspace --all-targets --all-features -D warnings, cargo test --workspace all green (lib 1388 passed, app 1123). Two app live-watch tests failed once under load and passed alone and on rerun. Fuzz not run (Windows); `ntfs_mount` seeds could include a compressed file, not done.

### Left / asks
- **BitLocker end to end still not run (2026-11-22, later).** No `bl-xts.vhd`, `bl-cbc.vhd` or `recovery-*.txt` exists: `X:\da_bitlocker` (the script default) is absent, and a search of the repo, X:\, C:\Users\Julian and the drive roots found none. Julian: tell me the folder if `-OutDir` was changed; otherwise re-run `tools\make-bitlocker-test-vhd.ps1` elevated and check it prints "made ...". Then `ATLAS_BITLOCKER_SECRET=atlas-test atlas_check <vhd> --read-data`. The unit test still expects the probe to reach the NTFS reader on the fixture.
- **In-app screenshots taken (dark)** with this worktree's debug build, no other instance running: `shots/ntfs-4k-open-dark.png` (ntfs-4k.img: AtlasTest, NTFS, read-only, 6 items, sizes right) and `shots/ntfs-compressed-dark.png` (ntfs-compressed.img: AtlasZ, `cz/` lists 4 files, mixed.bin previewed, so LZNT1 decodes in the app). Shots are untracked, as in the other lanes. How to open an image: right-click, "Open in Disk Atlas" (Enter opens Quick Look, double-click only selects, a path argument opens its folder). `shot.ps1` fails under pwsh (Add-Type): use powershell.exe and target by `-ProcId`.
- **Seen, not fixed:** the NTFS listing shows a "Resource fork" column (Mac-only; NTFS has none). A "Volume (NTFS)" entry (888 MB, 0 items, 3 hidden, probably a Windows recovery partition) appears under This computer. Both for lane L or a later pass.
- Not done: index `$BITMAP`, WOF/cloud placeholder content, EFS, NTFS writing.

### BitLocker check, retried (2026-11-22, later still)
Still no `bl-xts.vhd` / `bl-cbc.vhd`: `X:\da_bitlocker` absent, no VHD attached (`Get-Volume` shows only C:, X: and one 931 MB NTFS partition), a recursive search of X:\ and C:\Users\Julian found nothing. Julian's message did not name a folder. `atlas_check` NOT run on either VHD. Lane F has no unit after F3 in `x4-lanes.md`.

### BitLocker end to end, run (2026-11-24)
Julian ran `tools\make-bitlocker-test-vhd.ps1`: `X:\da_bitlocker\bl-xts.vhd` (XtsAes128) and `bl-cbc.vhd` (Aes128), password `atlas-test`. `ATLAS_BITLOCKER_SECRET=atlas-test atlas_check <vhd> --read-data`:

| Image | Unlock | NTFS mount | Walk | Data read | Errors |
|---|---|---|---|---|---|
| bl-xts.vhd | ok | ok, 5.7 ms, label ATLASBL | 14 entries (5 folders, 9 files) | 265.0 KiB, 24.1 MB/s | 0 |
| bl-cbc.vhd | ok | ok, 4.9 ms, label ATLASBL | 10 entries (1 folder, 9 files) | 265.0 KiB, 26.1 MB/s | 0 |

Contents match what Windows wrote: `hello.txt` is 19 bytes (`hello from <name>` + CRLF), plus `System Volume Information` with its `FVE2.*` files and `WPSettings.dat`; the xts image also has the recovery-rotation folders. Both ciphers unlock and the in-house NTFS reader walks and reads a Windows-made volume through the BitLocker layer. The NTFS reader needed no fix.

Fix: `atlas_check` did not list `Content::Ntfs` as readable, so it stopped at "NTFS (no reader yet, not walked)". Added; also `ATLAS_CHECK_LIST=1` prints each walked path. The trailing "BitLocker (no reader yet, not walked)" line for the container itself is cosmetic.

Not covered: only `hello.txt` is a real file, so no multi-run, compressed or large Windows-made file was read; recovery-password unlock was not tried; in-app view of these VHDs not screenshotted. Julian's X4 hand-check item for the BitLocker image can drop the "no real image" caveat.
