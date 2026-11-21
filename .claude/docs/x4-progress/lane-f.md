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
