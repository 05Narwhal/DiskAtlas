# Lane B progress (Btrfs, SquashFS, cramfs, littlefs, AFFS)

## B0: measurements (2026-12-02)

Done: the measurements are in `design/y4-writers.md` "Changes during build" (the B0 lines). Rerun: `X:\disk-atlas-testing\y4-b\measure\` (`setup.sh`, `btrfs.sh`, `btrfs-prop.sh`, `squash-cramfs.sh` and `adf.sh` as root in WSL; `lfs.py` with `/root/y4b/venv/bin/python -I`). `summ.py <dump-tree file>` prints inode flags and extents. No Rust or crate change.

Tools (installed as root): littlefs-python 0.19.1 and amitools 0.10.0 (`xdftool`) in `/root/y4b/venv`; fstool 0.5.4 by `cargo install fstool` as julian (`/home/julian/.cargo/bin`; it replaced a copy already there). btrfs-progs, squashfs-tools, `mkfs.cramfs` and `fsck.cramfs` were present. For lane F's `check-linux.sh`: cramfs is `fsck.cramfs --extract=<dir>` (no `-x`).

For later units:
- B1: `atlas-btrfs` main has an uncommitted version bump to 26.0.3-a (`Cargo.toml`, `fuzz/Cargo.toml`) made by another session; a worktree cut from its HEAD gets 26.0.2-a while the app's `Cargo.toml` asks for 26.0.3-a. B1 carries the bump in its `y4-b` branch (leave the main checkout's files alone).
- B2: the block group tree is the mkfs default. B4: `btrfs-nofst` is the refusal input. B5: `-z` cramfs and zstd/lzma SquashFS outside checks as in the B0 lines. B6: DOS\6/\7 reference images exist; fstool refuses them.
- B7: read the B0 "Btrfs compression" line in "Changes during build". Children inherit the algorithm without the level. The kernel sets COMPRESS_ZSTD / COMPRESS_LZO as soon as the property is set, so the writer sets the bit in the same commit whenever it writes a `btrfs.compression=zstd` or `lzo` xattr (create-time inheritance and xattrs carried from another Btrfs source too), not only with the first compressed extent as §8.2 says.

**Open.**
- missing: check-linux.sh must call `fsck.cramfs --extract=<dir>` (plus `-b <size>` for a non-4096 block size), not `-x` as §3 says (measured B0) -> B5
