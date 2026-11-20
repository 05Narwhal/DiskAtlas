# Lane F progress (X3)

## F1 (2026-11-20) — done in code, branch x3-f-formats
Done:
- `crates/lib/src/io/device/volumes.rs`: `volumes()`, `volume_for_extent()`, `unlock_bitlocker()`, `VolumeEntry`, `BitLockerState` (opus-engineer, lead-reviewed). Tests pass.
- `fs/native.rs`: letterless readable volumes in This computer, opened through `\?\Volume{GUID}\`.
- `app/state/sources.rs` `through_windows`: an NTFS/BitLocker partition on a physical disk is matched to its Windows volume by extent and opened as a host folder; a locked one shows "Locked by BitLocker. Unlock it in Windows, then reopen this disk."
- Sidebar text for NTFS elsewhere: "NTFS is read through Windows; not available here yet."
- Checkpoint: fmt, clippy -D warnings (0 errors), workspace tests pass. Fast-forward to dev attempted (see git log).

Left / not done:
- An "Unlock…" button calling `unlock_bitlocker` (only the text hint exists; letterless locked volumes cannot be unlocked that way).
- No light/dark screenshots and no real-hardware check (extent and BitLocker fields, letterless volumes, partition rows opened through GUID path). Recovery/EFI partitions with a filesystem and no letter will also show; filter if Julian dislikes it.

Asks for lane S (unsafe review), all in `volumes.rs`: FindFirstVolumeW/FindNextVolumeW/FindVolumeClose, GetDriveTypeW, GetVolumePathNamesForVolumeNameW, GetVolumeInformationW, ShellExecuteW. Known weakness: any ACCESS_DENIED from GetVolumeInformationW reads as Locked; `Unlocked` is never returned (needs COM). Per rules, dev fast-forward should wait for S's review of this `unsafe`: NOT merged to dev.

Julian's items: 30 (NTFS), mostly; needs his hardware.

## F2 (2026-11-20) — done, branch x3-f-formats
Done (built by opus-engineer, lead-reviewed; no `unsafe`):
- `crates/lib/src/image/`: `vhd.rs` (fixed, dynamic, differencing; parent via W2ru/W2ku/name), `vdi.rs` (fixed, dynamic), `vhdx.rs` (fixed, dynamic, differencing with sector bitmap; log never replayed), `vmdk.rs` (monolithic sparse incl. stream-optimized zlib, descriptor + FLAT/VMFS/SPARSE/ZERO extents, embedded descriptor). Each has `open(path)` and `XSource::new(..)` for fuzzing, hostile-input tests, a fuzz target in `fuzz/fuzz_targets/` (not run: Windows) and a `[[bin]]` entry.
- `image/mod.rs`: `ImageFormat::{Vhd, Vdi, Vhdx, Vmdk}`, `sniff` by content (VHD "conectix" head or tail, VDI text + 0xBEDA107F, "vhdxfile", "KDMV", "COWD" -> Unsupported, text descriptor under 1 MiB), `open` arms. `vdi` added to the app's extension→kind table (`format.rs`).
- Checkpoint: fmt, clippy --workspace -D warnings clean, `cargo test --workspace` 2338 passed. No UI changed, so no screenshots.

Unsupported / left: differencing VDI; VMDK parents (`parentFileNameHint`), SeSparse, COWD, vsanSparse; VHD "Mac " locators; VHDX parent GUID not compared; VHDX/VHD/VMDK unchecked against real files (only own fixtures).
Risk to check on real images (Julian's hardware): VHDX sector-bitmap bit order (LSB first assumed), the VMDK stream-optimized path, a Windows-made dynamic VHD and a VirtualBox VDI. GUIDs in vhdx.rs were checked by the lead against MS-VHDX.
Seeds for the new fuzz targets were not written (the targets still run from empty corpora).

dev fast-forward pending: the branch also holds F1's `unsafe` (volumes.rs), which waits for lane S's review. F2 itself adds no `unsafe`. No asks for lane S from F2.

Julian's items: 31 (more formats), the virtual-disk part. Check: open a .vhd/.vhdx/.vmdk/.vdi in the app, partitions list, a folder opens.

## F3 (2026-11-20) — done, branch x3-f-formats
Done (opus-engineer, lead-reviewed; no `unsafe`): read-only XFS reader in `crates/lib/src/fs/xfs/` (`mod.rs`, `inode.rs`, `dir.rs`, `sb.rs`, `crc.rs`, `bytes.rs`), `Content::Xfs` in `probe.rs` (magic "XFSB"), `atlas_check` knows it, fuzz target `xfs_mount` (not run: Windows) with seeds in `fuzz_seeds.rs`.
- v4 and v5, CRC checks on inodes, bmbt, directory and symlink blocks; short, block, leaf and node directories; extent and btree forks; unwritten and holes read as zeros; >4 GiB sparse; bigtime, NREXT64 decoded; local and remote symlinks.
- Fixtures: four real mkfs.xfs images (v4/v5, main/tiny) packed with zstd in `xfs/fixtures/` (rebuild: `make_fixtures.sh` under WSL). 9 xfs tests pass, 25 probe tests pass, clippy -D warnings clean on `disk-atlas-lib`.
- Lead review against rule 2: all loops capped (dir blocks, bmbt blocks with visited set, extents, symlink hops/components), no unwrap/indexing on disk values.
Unsupported: realtime files, xattrs, log replay, hash-index lookup (lookups scan), link count not in `Metadata` (only `Xfs::link_count`). A bad superblock CRC only sets a flag.
Not done here: workspace-wide fmt/clippy/test (F3 is not a checkpoint). v4 `unwritten.bin` fixture is a hole, not unwritten extents (built with `mkfs -p`).
Risk for Julian's hardware: a real XFS disk or image (e.g. from a Linux install) — open it, list a folder, read a file.
Julian's items: 31 (more formats), the XFS part. Fast-forward to dev still pending (F1 `unsafe` awaits lane S).
Next in lane: F4 Btrfs.

## F4 (2026-11-20) — done, checkpoint passed, branch x3-f-formats
Done (opus-engineer, lead-reviewed against rule 2; no `unsafe`): read-only single-device Btrfs reader in `crates/lib/src/fs/btrfs/` (`mod`, `sb`, `chunk`, `tree`, `inode`, `extent`, `lzo`, `bytes`, `crc`), `Content::Btrfs` in `probe.rs` (magic at 0x10040), `atlas_check` knows it, fuzz target `btrfs_mount` (not run: Windows) with seeds.
- crc32c verified on superblock and every tree block; other checksum types (xxhash64, sha256, blake2b) mount unverified (`Btrfs::checksums_verified()`). Superblock falls back to the 64 MiB and 256 GiB copies.
- Inline, regular, prealloc and hole extents; zlib, zstd and in-house bounded LZO1X. Subvolumes show as folders; the default subvolume is honoured. Symlinks, hard links, 250-entry folder, 5 GiB sparse file.
- Fixtures: real images from btrfs-progs 7.3 on WSL (kali-linux, `apt install btrfs-progs`, `modprobe btrfs`): `main.pack.zst` 29 KB (crc32c, 16 KiB nodes, zstd/zlib/lzo/plain), `tiny.pack.zst` 4 KB (xxhash64, 4 KiB nodes, no-holes). Rebuild: `fixtures/make_fixtures.sh`.
- Tests: 17 btrfs tests (real-image, hand-built hostile volumes, 640 random-damage cases), probe tests 26.
- Checkpoint: fmt, clippy --workspace --all-targets --all-features -D warnings clean, `cargo test --workspace` 2364 passed. No UI changed, so no screenshots.
Unsupported: multi-device, RAID0/5/6/10 (clear error), encryption, send streams, qgroups, xattrs, free-space tree (no allocation map), log replay, zoned, extent tree v2, data checksum verification.
`PROBE_BYTES` went from 64 KiB to 64 KiB + 4096 (the Btrfs magic is at byte 65600); every probe reads 4 KiB more.
Risk for Julian's hardware: a real Btrfs disk or image (Linux install, Fedora/openSUSE default) — open it, list a folder, read a compressed file. Multi-device or RAID volumes will say Unsupported.
Julian's items: 31 (more formats), the Btrfs part.

dev fast-forward pending: the branch still holds F1's `unsafe` (`volumes.rs`), which waits for lane S's review. F4 itself adds no `unsafe`.
Next in lane: F5 (LUKS and BitLocker unlock). Per the lanes file, ask Julian for a LUKS and a BitLocker test image first (or build them in WSL/a VM if he has none and says so).

## F5 part 1 (2026-11-20): LUKS engine done, branch x3-f-formats. F5 is NOT finished.
Julian's answer on test images: LUKS fixtures built by us in WSL; BitLocker images from Julian. Script for him: `tools/make-bitlocker-test-vhd.ps1` (run elevated; makes `bl-xts.vhd` XtsAes128 and `bl-cbc.vhd` Aes128, password `atlas-test`, recovery passwords in text files). **Waiting for Julian to run it and give the folder** (default `X:\da_bitlocker`).

Done (opus-engineer, lead-reviewed against rule 2; no `unsafe`): `crates/lib/src/crypt/` (`xts.rs`, `kdf.rs`, `luks.rs`, `source.rs`, `tests.rs`, fixtures). LUKS1 and LUKS2 (header fallback to secondaries, JSON area, pbkdf2/argon2i/argon2id keyslots, AF merge, digest check), ciphers aes-xts-plain64/plain, aes-cbc-plain64/plain/essiv:sha256, hashes sha1/256/512. `Content::Luks` in probe; `mount` returns a `Container` with one `Locked` volume (header problems show as `Failed` at mount). `LuksLocked::unlock_source(password)` gives the decrypted `BlockSource`; `LockedVolume::unlock` probes and mounts the inside. Four real cryptsetup 2.7.5 fixtures (xts sha256, cbc-essiv sha1, luks2 pbkdf2, luks2 argon2id with 4096-byte sectors) unlock and read hello.txt. 31 crypt tests, 27 probe tests, lib clippy clean, `cargo check -p disk-atlas` clean. Fuzz target `luks_mount` with seeds (not run: Windows). `atlas_check` unlocks LUKS when `ATLAS_LUKS_PASSWORD` is set.
Deps added: argon2 0.6.0 (+blake2 0.11, password-hash 0.6, phc 0.6); aes 0.9.4, pbkdf2 0.13, hmac 0.13, sha1 0.11, sha2 0.11 (`sha2-next` in lib; already in lock), zeroize. XTS and CBC written in-house.
Caps: PBKDF2 20M iterations per slot (160M total), Argon2 2 GiB / time 100 / 64 lanes (an over-cost slot is skipped, then "key derivation too expensive"). Argon2 total across slots is not capped (minor).
Reviewed: AF merge matches cryptsetup; passwords/keys `Zeroizing`; no Debug on key types; constant-time digest compare. Minor: ESSIV stack temp not wiped. The IV steps by sector_size/512 (real image showed it).
Fixtures are 747 KB (over the 200 KB target; AF key material is random).
Ask for lane S (key handling review, no `unsafe`): `crypt/luks.rs`, `crypt/kdf.rs`, `crypt/source.rs`.

Left for F5 part 2 (next session, Sonnet / high):
1. **App unlock UI.** `container_volumes` in `crates/app/src/state/sources.rs` (~line 1000) still turns `VolumeState::Locked` into "Disk Atlas cannot unlock it yet" (this also covers APFS FileVault). Needs: an `Availability::Locked` state that keeps the `Arc<dyn LockedVolume>`, a sidebar "Unlock…" row, and a password ask reusing the archive `PasswordStrip` (`components/archive_password.rs`, `password_asks` in Sources) generalised to volumes; unlock on a background executor, then replace the volume with the mounted one; wrong password asks again; hint shown. Animated, dark and light screenshots.
2. **BitLocker reader** (`crypt/bitlocker.rs`): FVE metadata (three copies), VMK from password (SHA-256 x2 then 0x100000-round chain hash, AES-CCM unwrap) and from the 48-digit recovery password, FVEK, AES-CBC and AES-XTS 128/256 (with and without the Win7 elephant diffuser: Unsupported is fine for the diffuser), sector decryption through `Decrypted`-style source, hidden-sector redirect for the first sectors; probe `-FVE-FS-` at offset 3; tests against Julian's two VHDs (our VHD reader opens them) plus hostile tests and a fuzz target. Needs `ccm` or in-house AES-CCM (check licence/freshness).
3. Julian's check-list: LUKS image from a Linux install; BitLocker VHDs.
Julian's items: 31 (more formats), the LUKS/BitLocker part.
dev fast-forward pending: branch still holds F1 `unsafe` awaiting lane S.
