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

**Open.**
- missing: LVM (or RAID) inside LUKS is not opened; it is how Ubuntu and Debian encrypt a disk -> Julian
- missing: LUKS with a 192-bit AES key, or the `sha384` or `ripemd160` hash, is refused (with the reason) -> Julian
- unverified: DMG, sparse image and sparse bundle writing had no outside tool here -> hand-check

Gates: the two new tests pass; `cargo fmt --all --check` and clippy `-D warnings` for `disk-atlas-lib` and `disk-atlas` clean. (The `dev` commit `78500fa5` holds only this file's last lines: it was made in the main checkout by mistake; the fix is in the commit after it.)

NEXT: none, lane J done
LANE-DONE
