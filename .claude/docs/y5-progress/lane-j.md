# Y5 lane J progress: layered volumes and image formats (bug hunt)

## J1 (2026-12-24, overnight)

**Checked against native tools, no difference found.**
- Reading: 48 images made by `qemu-img` 10 (qcow2 v2/v3, cluster sizes 512 to 2 MiB, extended L2, refcount 1/64, zlib and zstd compressed, snapshot, backing chains over qcow2 and raw, VHD fixed/dynamic, VHDX block sizes 1 to 256 MiB, all VMDK subformats, VDI) compared byte for byte, whole and at 3,000 unaligned reads each. External qcow2 data files and differencing VMDK are refused with the reason.
- Writing: 250 random writes into each of 22 qcow2 variants, a fixed VHD and a raw image; `qemu-img check` clean, `qemu-img compare` equal, backing files and the internal snapshot unchanged, VHD footer unchanged.
- Damaged input: 2,250 damaged copies of qcow2, VHD, VHDX, VMDK and VDI images: no panic, crash or hang.
- LUKS: `cryptsetup` volumes read equal to `dm-crypt` (LUKS1 xts/cbc-essiv/cbc-plain, payload offset; LUKS2 sector sizes 2k/4k, argon2i/id, large metadata, second key slot, wrong password refused).
- App (cloaked instance J1): two RAID 1 images carrying an LVM group list as the RAID set and the group on top of it by themselves.

**Fixed.**
- An unlocked LUKS, BitLocker or Core Storage volume holding a RAID, LVM or other set member said "data in a format that is not recognised"; it now names the set (`dev` `c4e505d7`).
- The status bar kept the previous folder's "N hidden" on a page that cannot be browsed.

Scripts: `X:\disk-atlas-testing\y5-j\tools\` (`mk-img.sh`, `mk-luks.sh`, `mk-stack.sh`, `wr.sh`, `mutate.py`, `j1_cmp.rs`).
Report for another lane: `X:\disk-atlas-testing\bugs\2026-12-24-sidebar-degraded-set-size-wraps.md`.

**Built after the hand-off (manager's "Fix now").**
- LVM and Linux RAID inside LUKS open (how Ubuntu and Debian encrypt a disk): after the password the set is listed with its volumes. Checked on a `cryptsetup` + LVM + ext4 image made in WSL (`tools\mk-lvm-in-luks.sh`), through the engine and through the app's own unlock code (file read back equal).
- LUKS with a 192-bit AES key (CBC and XTS) and the `sha384` and `ripemd160` hashes unlock (`atlas-luks` `5f79804`, with `LockedVolume::unlock_payload` in `atlas-fs-core` `7727600`); 20 `cryptsetup` volumes equal to `dm-crypt`. New dependency: `ripemd` 0.2 (RustCrypto, MIT or Apache-2.0) in `atlas-luks`.

- Writing to such a set (LVM or RAID inside LUKS): Enable writing asks for the password, and the set is put together again on the decrypted bytes of each image. Written through the app (ext4 and FAT volumes of an LVM group, ext4 on a RAID 1 of two LUKS images; a wrong password opens nothing), then checked in WSL (`tools\check-in-luks.sh`): `e2fsck` and `fsck.vfat` clean, the four files' SHA-256 as written, `mdadm --examine` checksums correct and both legs equal. The outside check found the first version cutting each member by the LUKS header's length; fixed.

**Open.**
- by design: a set inside LUKS is written on raw images only (nothing else was checked, and the view kept for reading afterwards cannot be opened again without the password); a Windows dynamic disk group inside LUKS stays read only, as none could be made to check it
- unverified: the unlock of such a volume in the running window (the test pipe cannot type a password) -> hand-check
- unverified: DMG, sparse image and sparse bundle writing had no outside tool here -> hand-check

Gates: the new tests pass (engine, app sets, `atlas-luks` with vectors); `cargo fmt --all --check` and clippy `-D warnings` for `disk-atlas-lib`, `disk-atlas` and `atlas-luks` (also `--lib` with no features) clean. (The `dev` commit `78500fa5` holds only this file's last lines: it was made in the main checkout by mistake; the fix is in the commit after it.)

NEXT: none, lane J done
LANE-DONE
