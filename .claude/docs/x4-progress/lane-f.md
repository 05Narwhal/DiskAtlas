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
