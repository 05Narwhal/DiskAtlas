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

## F5 part 2 (2026-11-20): unlock UI and BitLocker engine done, branch x3-f-formats. F5 code-complete; BitLocker UNVERIFIED on a real image.
Julian's answer: the BitLocker VHDs did not exist yet (folder in the prompt was a placeholder); he chose "build without images". So the reader below was written from the public libbde/MS description and tested only against a synthetic volume built in the tests.

Done:
- **App unlock UI** (lead, inline): `Availability::Locked`; `Sources` keeps the `Arc<dyn LockedVolume>` per source (`locked`), `ask_unlock(id)`, `submit_volume_password` (key derivation on the background executor, `unlock_request` generation), `finish_unlock` (swaps fs, label, trash; emits `Changed` + `Replaced{old:[id],new:Some(id)}`); wrong password asks again, other errors are a footer notice. `password_ask()` now returns `PasswordQuestion {name, wrong, volume, hint, trying}`; the archive `PasswordStrip` serves volumes too ("<name> is encrypted.", button "Unlock", hint, "Unlocking <name>…" with a breathing pulse, still when reduced motion). Sidebar row shows "Unlock…" at the right and a click also asks; the explorer's locked state has the message and an "Unlock…" button (keyboard focusable); opening an encrypted image asks at once (`SourcesEvent::Selected`). `Navigation::replace_root` puts the unlocked root in the old one's place (same NodeId made `navigate` a no-op). Properties says "encrypted, not unlocked".
  Verified by screenshot, dark and light, on real cryptsetup fixtures (LUKS1 xts): ask, "Wrong password. Try again.", unlock, files listed (`hello.txt`, `sub`). Not seen on screen: the "Unlocking…" pulse (PBKDF2 is too fast; Argon2 fixture is small) and the hint (LUKS has none).
- **BitLocker engine** (opus-engineer, lead-reviewed by the report and tests, not line by line): `crypt/bitlocker.rs`, `ccm.rs` (in-house RFC 3610 AES-CCM), test builders `bitlocker_image.rs`, 34 tests in `bitlocker_tests.rs`, `Content::BitLocker` (probe before NTFS/FAT), `SectorCipher::cbc_eboiv`, fuzz target `bitlocker_mount` + seeds (not compiled or run: Windows), `atlas_check` env `ATLAS_BITLOCKER_SECRET`. Password (0x2000) and recovery (0x0800) protectors; AES-CBC-128/256 and XTS-128/256 (0x8002..0x8005); partial encryption; header relocation; To Go GUID at 160 or 424. Unsupported with plain messages: elephant diffuser (0x8000/0x8001), Vista, TPM/startup-key/clear-key only. No new deps. Bad recovery digits return `WrongPassword`.
- `through_windows` (app): a BitLocker partition that our reader can unlock keeps its "Unlock…" row even when Windows sees it locked; when Windows has it unlocked, the Windows volume wins and the unlock row goes.
- Checkpoint: fmt, clippy --workspace --all-targets --all-features -D warnings clean, `cargo test --workspace` all pass (lib 1332, app 1083).
- Unlocked BitLocker volume inside is NTFS, which has no reader here, so a successful unlock currently ends in the error "unlocked volume holds NTFS, which has no reader". `BitLocker::unlock_source` exists for a later NTFS reader. So today BitLocker in the app can verify the password and fails after; it only becomes useful with the NTFS reader (not planned in X3). Consider hiding the Unlock row for BitLocker until then, or surfacing "password accepted, NTFS cannot be read here yet" — decision for Julian/lead.

To verify on Julian's images (`tools/make-bitlocker-test-vhd.ps1`, `bl-xts.vhd` XtsAes128, `bl-cbc.vhd` Aes128, password `atlas-test`): `ATLAS_BITLOCKER_SECRET=atlas-test cargo run -p disk-atlas-lib --example atlas_check -- <vhd>`. Probe says BitLocker and one Locked volume; unlock is not WrongPassword and takes under 1 s; decrypted first 8 KiB is an NTFS boot sector (`NTFS    ` at 3, 55 AA at 510). Doubts, all marked UNVERIFIED in the code: block header layout; entry layouts; stretch counter and initial hash; CBC IV = AES-ECB(FVEK, byte offset); XTS tweak units on 4096-byte sectors (biggest); relocated-header IV uses its stored disk position (if only the first 8 KiB is wrong, suspect that). The recovery password conversion also needs a real recovery password.
Note for lane S (key handling review, no `unsafe`): add `bitlocker.rs`, `ccm.rs` to the F5 part 1 ask (`luks.rs`, `kdf.rs`, `source.rs`). Root `Cargo.toml` `sha2-next` lacks the `zeroize` feature, so SHA-256 state in the stretch is not wiped (also true of the LUKS PBKDF2 path); enabling it fixes both.
Julian's items: 31 (more formats), the LUKS/BitLocker part. His check: LUKS image from a Linux install (open it, "Unlock…", type the password, browse); the two BitLocker VHDs via atlas_check as above.
dev fast-forward pending: branch still holds F1 `unsafe` (volumes.rs) awaiting lane S's review (the lanes file says every `unsafe` waits for S before the fast-forward). Not merged.
Lane F is finished with F1 to F5 apart from those checks.

## F leftovers (2026-11-20)
- Lane S accepted F1's `unsafe` (lane-s.md, session 3). Rebased on dev (already up to date) and fast-forwarded `dev` to 2b4fad1. **Merged.** F5's key-handling review (luks.rs, kdf.rs, source.rs, bitlocker.rs, ccm.rs) is still open on lane S's side; no `unsafe`, so it did not block the merge.
- BitLocker VHDs: not found (`X:\da_bitlocker` absent). `atlas_check` check still waiting for Julian to run `tools/make-bitlocker-test-vhd.ps1` elevated.

## F5 key-handling review: luks.rs, kdf.rs, source.rs (2026-11-21, lane S follow-up; bitlocker.rs and ccm.rs not covered)
Checked against rule 2. Clean: every header length, offset and count is range-checked before use (V1 `luks.rs` read_v1; V2 `read_v2_at`, `parse_v2`, `parse_segment`); checked arithmetic throughout; loops bounded (8 V1 slots, 32 V2 members, 4000 stripes, 10 header offsets, 4 MiB JSON); no `unsafe`, no `unwrap`/`expect` outside tests; `Luks` holds no password or key; passwords, area keys, key material and the Argon2 work memory are `Zeroizing` or wiped; nothing is logged or stored. A wrong password is `Error::WrongPassword` through `ct_eq`; the only variation by slot is the header-determined "too expensive" error, not a password oracle.

Real bugs, fixed (uncommitted):
- `luks.rs` try_v2_slot: PBKDF2 cost counted `iterations` only, not output blocks, and the digest length was capped at 1024 bytes (`MAX_BLOB`). A hostile digest of 1024 bytes with sha1 made the digest check 52x the budgeted work (about 8 slots x 20M x 52 before the total budget stopped it). Fix: `Budget::take` now weights by `out_len / hash_len` for every PBKDF2 (V1 slot, V1 check, V2 area key, V2 digest), and `parse_v2` refuses a digest over `MAX_KEY_BYTES` (128).
- `luks.rs` Argon2: no total across keyslots (was noted "minor" in F5 part 1). 32 slots x 2 GiB x 100 passes would run for an hour. Fix: `Limits::argon2_total` (default 16 passes over 2 GiB, in KiB x passes), spent per slot by `Budget::take_argon2`.
Tests added (`tests.rs`): `argon2_work_is_capped_over_a_whole_unlock`, `luks2_digest_longer_than_a_key_is_refused`; the fuzz-style limits struct gained the new field.

Not fixed, minor: `kdf.rs` `Hash::digest` leaves the `finalize()` output and SHA/HMAC state unwiped (`sha2-next` has no `zeroize` feature; already noted in F5 part 2); `source.rs:91` the `Sha256::digest(key)` temporary in ESSIV; `Limits` defaults still allow about 160M weighted PBKDF2 iterations, tens of seconds on a hostile header, by design. The UI's `&str` password copy is outside this review.
Checks: `cargo test -p disk-atlas-lib crypt` 69 passed; clippy -D warnings clean; fmt run. Not committed.

## F5 key-handling review: bitlocker.rs, ccm.rs (2026-11-21)
Checked against rule 2. `bitlocker.rs` clean: every header, entry and key-structure length is range-checked, entry/property/stretch counts are bounded (MAX_ENTRIES, MAX_PROPERTIES, MAX_STRETCHES, MAX_WRAPPED), secrets and keys are `Zeroizing`, `BitLocker` holds no key, a wrong secret is one error. `ccm.rs`: message and tag lengths are capped, checked arithmetic, tag compared with `ct_eq`.
Fixed: `ccm.rs` left stack residue that gives plaintext when combined with the on-disk ciphertext (keystream blocks, CBC-MAC running value, tag mask, expected tag, padded plaintext block); these are now `Zeroizing`. Root `Cargo.toml`: `sha2-next` has the `zeroize` feature, so hasher state is wiped on drop.
Not fixed, minor: the `finalize()` output and the `*last` copy in `stretch()` are not wiped.
Checks: `cargo test -p disk-atlas-lib crypt` 69 passed; clippy -D warnings clean; fmt run.
