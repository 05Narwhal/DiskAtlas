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

## B1: the Btrfs tree writer (2026-12-02)

Done. `atlas-btrfs` main `d441ba1` (on top of `09289d4`, the 26.0.3-a bump; the main checkout's identical uncommitted bump was replaced by that commit); worktree `Libraries\Rust\atlas-btrfs-y4b`, branch `y4-b`. Facts and decisions: the B1 lines of `design/y4-writers.md` "Changes during build".

- Reader: xxhash64, sha256 and blake2b blocks and superblocks are verified (a behaviour change: a mismatch is now an error). New dependencies of `atlas-btrfs` (rule 7): `sha2` 0.11 and `blake2` 0.11, RustCrypto, MIT OR Apache-2.0, maintained; xxhash64 is in-house (`csum.rs`).
- Writer (not public yet): `write::txn::Txn` (`insert`, `update`, `delete`, `get`, `seek_ge`/`seek_le`, `write_out`, `take_events`), `write::check::tree`. F1 was not on `dev`; B1 uses no F1 API.
- Gates: `atlas-btrfs` 25 tests (3 ignored: fuzz seeds and the two image tests), clippy `-D warnings` with and without all features, fmt; app `cargo check --workspace` and `cargo test -p disk-atlas-lib btrfs` against the new crate. No fuzz run (B3 adds `btrfs_write`).
- Outside checks: kernel read-only mounts, `dump-tree`, both DUP copies, and `btrfs check` after a rebuilt extent tree (`X:\disk-atlas-testing\y4-b\b1\`).

For B2:
- `Txn` owns the `Allocator` (`txn.alloc`). `tree_block(tree)` must never return a committed block, one retired in this transaction included; a block both taken and given up in it (`Dropped` with this generation) may be reused. SYSTEM chunk for tree 3, METADATA for the rest, node-aligned, never the 64 KiB at a superblock copy (the transaction refuses these).
- Events are in order; applying them changes the extent tree through the same `Txn`, which makes more events: drain until none.
- `Txn::new` refuses a chunk map it cannot write (RAID1 profiles, overlapping stripes). The block group tree is on by default (B0).
- `chunk::Copies` gives both stripes and the type bits; `ChunkMap::ranges()` is test-only so far.

For B3:
- `write_out` writes only the new blocks. The caller flushes, then writes the superblocks. The transaction does not refuse a non-empty log tree: that is B3's.
- `Trees` keeps its node cache across transactions; `write_out` forgets the addresses it writes.

For B5: B0's carried `fsck.cramfs --extract` item is already done: F0 put it in `tools/y4/check-linux.sh` (`672af00`, on `dev`).

Resume check (2026-12-03): nothing uncommitted in either worktree; the B1 commits are on `dev` and atlas-btrfs `main` (`d441ba1`); atlas-btrfs tests and clippy and the app's btrfs tests pass after the rebase on F1 (F1 is on `dev` now; B3 can use `run_crash_cuts`).

**Open.**
- unverified: `btrfs check --readonly` without a rebuild on images the writer changed (the extent tree does not know the new blocks yet; `^no-holes` has no rebuilt run either) -> B2
- unverified: tree blocks copied into SYSTEM chunks (the chunk tree) only on synthetic volumes -> B2
- unverified: crash cuts through F1's `run_crash_cuts` (F1 not on `dev`; B1 proves that no write touches the committed volume) -> B3
- unverified: no fuzz run of the changed reader (all checksum kinds, both DUP stripes) or of the tree writer -> B3
