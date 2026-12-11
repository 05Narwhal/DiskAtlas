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

## B2: Btrfs space: extent tree, back-references, free space tree, chunks (2026-12-03)

Done. `atlas-btrfs` branch `y4-b` (worktree `Libraries\Rust\atlas-btrfs-y4b`) fast-forwarded into `main`; facts and measurements: the B2 lines of `design/y4-writers.md` "Changes during build". Work is in `src/write/`: `space.rs` (the allocator `Space` and `settle`), `roots.rs` (trees by id, root items), `dataref.rs` (data extent items and inline references), `check::space` (the oracle: extent items against the trees' blocks, block group `used` against extent sizes, the free space tree against the gaps, `bytes_used`), and the chunk overlay in `txn.rs`. `Superblock` now carries `incompat` and `compat_ro`.

- Proof (no rebuild of anything): `btrfs check --readonly --check-data-csum` passes on engine-edited default, xxhash, sha256, blake2, `^no-holes`, `-m dup -d dup` and `^block-group-tree` images after 1 to 6 chained transactions; after an edit that makes new metadata chunks (the chunk tree copied inside a SYSTEM chunk, device and dev-extent items, DUP stripes); on a fragmented image whose metadata group was stored as bitmaps. The kernel then mounts every edited image read-write, reads all files, writes and deletes 60 files, and `btrfs check` is clean. Both carried B1 items are closed.
- Gates: `atlas-btrfs` `cargo test` (29 pass, 5 ignored: the image tests), clippy `-D warnings` with `--lib --tests --all-features` and clippy `--lib` with no features, fmt; app `cargo check --workspace` and `cargo test -p disk-atlas-lib btrfs`.
- Unit tests: free-space range arithmetic (merge, split, overlap refused), the bitmap-to-extent rewrite, data reference ordering, and a kernel-image round trip of 40 reflinked data extents (ignored test, `DISK_ATLAS_BTRFS_REFLINK`).
- Crash cuts: B2 has no commit path (nothing writes a superblock outside the test helper), so there is nothing to cut here; the crash-cut tests and the fuzz run are B3's (Open).
- Not public yet: no `Btrfs` write API. B3 builds the transaction commit on `Txn` + `Space` + `Roots`; the test-only superblock patch in `write/tests.rs` (`b2_edit_an_image`) shows the fields (`0x48` generation, `0x50` root, `0x58` chunk root, `0x78` bytes used, `0xA4` chunk root generation = the chunk root block's own, `0xC6`/`0xC7` levels, `0xD9` device item bytes used).

for B3:
- Call order: edit trees through `Txn` with `Roots::tree_mut(id)`; allocate data with `txn.alloc_data(len)`; `add_data_ref` / `drop_data_ref` and `release_data(at, len, fresh)`; `settle(&mut txn, &mut roots)` last (it also writes the root items and loops until stable); then `check::space(&txn, &trees, &roots, Some(txn.alloc.bytes_used()))` is the pre-write check. After settle: `txn.write_out`, flush, then the superblocks from `roots.get(1)`, `roots.get(3)`, `txn.alloc.bytes_used()`, `txn.alloc.device_used()`.
- `settle` does not touch the csum tree, the file extent items, or the data bytes: those are B3's. Data written to a new chunk maps through `txn.copies(logical, len)` (chunks made in this transaction are in the overlay, not in `trees.chunks()`).
- Data: `Txn<Space>::alloc_data` (not `txn.alloc.alloc_data`) so a data chunk made for it maps through `txn.copies` at once. Inline data references are stored by descending hash (`DataRef::hash`), checked against 40 kernel-made reflinked extents. Root items of snapshots keep their key offset (`Roots`).
- A new SYSTEM chunk is refused (`sys_chunk_array` would change): `NoSpace "the system block group is full"`.

**Open.**
- unverified: crash cuts and the 10-minute fuzz of the reader and writers (`btrfs_write` target) -> B3
- unverified: data extent items and their references checked by `btrfs check` (needs the file extent items that make an extent reachable; B2 proves them with the oracle and the reflink round trip only) -> B3
- missing: the superblock writer and the commit (`Btrfs` write API, log tree must be empty) -> B3
- unverified: the refusal of an older volume (no skinny metadata; Julian e120312344482d: "Refuse writing", message "writing an older Btrfs volume (without skinny metadata): write it on Linux") is coded in `Space::load` but has no test image -> B4
- unverified: refusal of a volume with the free space cache v1 (`btrfs-nofst.img.zst`) is coded in `Space::load` but has no test -> B4
- unverified: shared tree blocks, keyed and shared data back-references are refused with `unsupported` (no tests with a snapshot image) -> B4

## B3: Btrfs commit, operations, check, app row, fuzz (2026-12-03) - NOT STARTED (usage limit)

No code written; both worktrees clean. Reading done, for the next session:
- Trait to implement: `atlas_fs_core::fs::FileSystemWrite` (`atlas-fs-core/src/fs.rs` ~1148; `write_support`, `create_dir[_as]`, `create_file[_with]`, `overwrite`, `rename`, `remove`, `check_name`, `link`/`remove_name`, `create_link`, `set_times`, `set_mode`, `set_owner`, `write_xattr`/`remove_xattr`, `check`, `close`). The mounted volume's `FileSystem::writer()` returns it. `WriteSupport.unix` is allowed for Btrfs.
- Write target: `BlockTarget` (`write_at`, `flush`). App row: one `WriterRow` in `crates/lib/src/fs/writable.rs` (`WRITERS`, `open_writable: fn(Arc<dyn BlockTarget>, i32)`), a probe line, then `state/sources/writing.rs` lines (F4 on `dev`?).
- Crate side: `atlas-btrfs` has only a read-only `mount` (`lib.rs`, `Inner`/`Trees`). B3 needs a `mount_writable` (new `Btrfs` write API in `src/write/`), built on `Txn` + `Space` + `Roots` as the "for B3" lines above say, then: superblock writer (all copies, after flush), log tree must be empty, inode/dir item/ref/csum/file-extent writers, `check()` from `check::space` plus `check::tree`, `btrfs_write` fuzz target, `run_crash_cuts` from `atlas-fs-core` testkit.

**Open.** (all carried again, owner B3 unless noted)
- unverified: crash cuts through F1's `run_crash_cuts` -> B3
- unverified: no fuzz run of the changed reader (all checksum kinds, both DUP stripes) or of the tree writer -> B3
- unverified: crash cuts and the 10-minute fuzz of the reader and writers (`btrfs_write` target) -> B3
- unverified: data extent items and references checked by `btrfs check` (needs file extent items) -> B3
- missing: the superblock writer and the commit (`Btrfs` write API, log tree must be empty) -> B3
- missing: the whole of B3 (operations, `check()`, app row, `btrfs_write` target) -> B3 (rerun the unit)
- unverified: older-volume refusal, free-space-cache-v1 refusal and shared-block refusals have no test image -> B4

NEXT: B3 (relaunch)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B3 (rerun): Btrfs commit, operations, check, app row, fuzz (2026-12-03)

Done. Engine in `atlas-btrfs` `main` (10131a0; worktree `Libraries\Rust/atlas-btrfs-y4b`, branch `y4-b`, same commit; no Claude lines in its commits): `src/write/{commit,tx,ops,volume,fsck}.rs`, `fuzz_write.rs`, `mount_writable`, README. App: one `WriterRow` for Btrfs in `fs/writable.rs`, `btrfs_write_check` (the writer's refusals over a view that refuses every write), and in `state/sources/writing.rs` a Btrfs preflight, refusal and confirmation (`confirm_text_btrfs`: the last committed state is kept, no journal line). Facts, measurements and the outside-check results: the B3 lines of `design/y4-writers.md` "Changes during build".

- Proof (logs re-read this session): 79 of 79 crash-cut and operation images clean by `check-linux.sh btrfs`, plus 14 for mode, owner and date changes (cut tests added: `write_support` said yes to them with no cut); edits of kernel-made volumes (all checksum kinds, `^no-holes`, dup/dup, `^block-group-tree`) pass `btrfs check --check-data-csum`, mount read-write in the kernel, all files equal by SHA-256; fuzz `btrfs_write` (12 987 runs) and `btrfs_mount` (561 181 runs) 601 s each, no finding (run before two lint-only commits). All five carried items of B1 and B2 are closed (crash cuts, fuzz, data extent items under `btrfs check`, the superblock writer and commit).
- Gates: `atlas-btrfs` `cargo test` (39 + the 2 new pass, 7 ignored), clippy `--lib --tests --all-features` and `--lib` with no features, fmt; app `cargo fmt`, `cargo clippy --workspace --all-targets --all-features -D warnings`, `cargo test -p disk-atlas-lib btrfs` (a file written through the app entry reads back after a fresh mount), `cargo test -p disk-atlas writing`.
- One line outside B: a test in `fs/writable.rs` built `ApfsWriteVolume` without the new `locked` field that lane C added to `atlas-apfs` `main` (7e481f4 era), so the lib's tests did not compile; B3 added `locked: false` (a rebase with C's own fix is a trivial conflict).
- `state/sources/writing.rs` is F's file and F4 (Y4) is not on `dev`: the Btrfs lines (preflight, refusal, `confirm_text_btrfs`) are in their own commit so F4's rebase is deliberate. Without them a Btrfs volume would get the HFS confirmation. The confirmation says only what B3 does (last committed state kept, changes in flight lost); the design has no wording.

**Open.**
- missing: redo the Btrfs lines of `state/sources/writing.rs` (commit "Y4 B3: Btrfs preflight, refusal and confirmation") on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app (Enable writing, confirmation, refusal text, bin) has no screenshot or driven run -> Z
- unverified: older-volume refusal, free-space-cache-v1 refusal and shared-block refusals have no test image -> B4
- unverified: snapshots written beside shared data (reflink, shared tree blocks) -> B4

NEXT: B4
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B4: shared data and snapshots kept right; compressed extents overwritten as plain data (2026-12-04, resumed after a crash; half the unit)

Done: sharing, and the proof of it. Engine in `atlas-btrfs` `main` (70ed150; worktree `Libraries\Rust\atlas-btrfs-y4b`, branch `y4-b`, same commit; no Claude lines in any commit): `src/write/{refs,share}.rs`, `check::backrefs`, `Tx::settle_shares`, four reference kinds inline and keyed, copy-on-write of shared blocks accounted as the kernel does it (rules measured in the B4 lines of `design/y4-writers.md` "Changes during build"; `FULL_BACKREF` is 0x100). Nothing changed in the app crates.

- Carried items closed: the older-volume and free-space-cache-v1 refusals have a test on kernel-made images (`older_volumes_are_refused_for_writing`, ignored, `refuse-test.sh`; re-run this session, passes, both messages with Julian's wording). Shared tree blocks, keyed and shared data references are no longer refused: `share-0..5.img` (kernel-made snapshots, edited through the engine in both trees), `keyed.img` (190 reflinks), and the `zstd`, `zlib` and `xxh` (`--csum xxhash`) snapshot volumes all pass `btrfs check --readonly --check-data-csum` after the edits, the kernel mounts each read-write, reads every file equal and survives 60 to 120 new files and a mass removal, `dmesg` empty.
- Compressed extents (kernel-made zstd and zlib): removed and overwritten as plain data with no engine change (187 compressed extents gone from `zstd`, the `COMPRESS_ZSTD` bit kept).
- Crash cuts with sharing: `fixtures/shared-writable.img.zst` (made by `fixtures/make_share_fixture.sh`) and four operation kinds (remove, overwrite, create, rename and mix), both cut modes (`a_cut_in_a_volume_with_a_snapshot_*`, `a_torn_write_in_a_volume_with_a_snapshot_*`): every cut image checks clean by ours and holds the files of one step boundary; 85 images pass `check-linux.sh btrfs` (`btrfs check --check-data-csum` and a kernel mount). Each remove or overwrite is its own transaction (only creations are batched).
- Fuzz after the last engine change: `btrfs_write` (now also over the snapshot volume, with a hand-made seed) 20 220 runs and `btrfs_mount` 842 772 runs, 601 s each, no finding (`b4\fuzz.sh`; the outputs `fuzz-write.out`, `fuzz-mount.out`).
- Gates: `atlas-btrfs` `cargo test` (43 pass, 10 ignored: the image tests), clippy `--lib --tests --all-features` and `--lib` with no features, fmt; app `cargo fmt --check`, workspace clippy `-D warnings --all-targets --all-features` (no warning of ours), `cargo test -p disk-atlas-lib btrfs`. The two new cut tests take about 80 s each in release (about 3 minutes for the whole crate in debug).

For the next B4 session (what is left of §8.2's B4): `write_support` still says no to `links`, `streams` (xattrs) and creating symlinks (`volume.rs`); the reader has no `XATTR_ITEM` path (`xattrs`, `read_xattr`), so "read back" needs the reader first. Measure on a kernel image before coding (`dump-tree`: short xattrs, name-hash collisions, a value near the maximum; hard links in one folder and in two, enough names to force `INODE_EXTREF`; short and long symlinks), and write the lines under "Changes during build". Refuse `btrfs.*` xattr names until B7 (the kernel sets `COMPRESS_ZSTD`/`LZO` once `btrfs.compression` exists). `remove` and `rename` go through `ops::sole_name`: decide what they do with `nlink > 1` (refuse with a clear message and let the app call `remove_name`, or act on the one name) and test it on a kernel image that already has hard links. Each new kind (`link`, `remove_name`, `create_link`, `write_xattr`, `remove_xattr`) needs its own crash-cut test and both checkers before `write_support` says yes, and the two fuzz runs above go stale once they land: rerun them (add the new ops to `fuzz_write.rs::step`).

**Open.**
- missing: xattrs: the reader (`XATTR_ITEM`) and the writer (`write_xattr`, `remove_xattr`, `btrfs.*` names refused until B7) -> B4
- missing: hard links (`INODE_REF` and `INODE_EXTREF`, `link`, `remove_name`) and what `remove` and `rename` do on an item with `nlink > 1` -> B4
- missing: symbolic links (`create_link`; removing a kernel-made one) -> B4
- missing: a crash cut and both checkers for each of those kinds, and the 10-minute fuzz of `btrfs_write` and `btrfs_mount` rerun after them (today's runs predate them) -> B4
- missing: redo the Btrfs lines of `state/sources/writing.rs` (commit "Y4 B3: Btrfs preflight, refusal and confirmation") on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app (Enable writing, confirmation, refusal text, bin) has no screenshot or driven run -> Z

NEXT: B4 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B4 (second half): xattrs, hard links and symbolic links; every carried item closed (2026-12-05, resumed after a crash that left the code uncommitted)

Done. Engine in `atlas-btrfs` `main` (06d9aa3, fast-forwarded from `y4-b`; no Claude lines in any commit): the reader (`XATTR_ITEM`: `xattrs`, `read_xattr`, `link_count` through `INODE_REF` and `INODE_EXTREF`), the writers `write_xattr`, `remove_xattr`, `link`, `remove_name`, `create_link` (symlinks; junctions refused) in `src/write/{xattr,links}.rs`, `write_support` yes to `links` (files and the volume's top folder) and `streams`. Rules, measurements and decisions are in the B4 line of `design/y4-writers.md` "Changes during build" (2026-12-05). Decisions worth a look: `btrfs.*` names are refused for write and remove until B7; `remove` and `rename` of an item with several names refuse ("remove or move it by one of its names"), as NTFS does for rename, and the app already deletes by `remove_name` where `links` is yes; `user.*` is refused on symlinks; a well-formed ACL is required.

- Crash cuts, both modes (`a_cut_in_any_extra_*`, `a_torn_write_in_any_extra_*`): 6 cases (xattr, same-hash xattr, large xattr, link, link in extended references, symlink); every cut image checks clean by ours and holds the files of one step boundary. 136 of the cut images pass `check-linux.sh btrfs` (`btrfs check --readonly --check-data-csum` and a kernel mount).
- Kernel read-back: 30 engine-written images (the end of each case and after every step) read by the kernel exactly as the engine reads them (names, link counts, attribute values, symlink targets, file hashes; `extras-verify.py`), and each survives kernel churn (`extras-kernel.sh`). The kernel unlinks, renames and adds names inside engine-written `INODE_EXTREF` items (7 images, `extref-kernel.sh`), `btrfs check` clean, `dmesg` empty.
- Kernel-made volume edited by the engine (`links.img`: 102 names, colliding attribute names, an ACL, a 3000-byte value, four symlinks): kernel symlinks and attributes removed or replaced, names dropped from `INODE_REF` and `INODE_EXTREF` items and added; clean, kernel-read the same, halfway and at the end (`edit_a_links_image`).
- Snapshot volumes (shared leaves) `share-0`, `share-3`, `xxh` (`--csum xxhash`), `zstd`: attributes, names and symlinks in each tree (`edit_a_snapshot_image_with_extras`, `shx-kernel.sh`): `btrfs check --check-data-csum` clean, kernel-read the same (3005 to 3008 entries), 120 new files, attribute and link churn and a mass removal, `dmesg` empty.
- A volume made with `-O ^extref`: the name that no longer fits one reference item is refused, the volume stays clean and the incompat bit stays unset (`a_volume_without_extended_references_refuses_the_overflow`).
- Carried items closed: older-volume and free-space-cache-v1 refusals (tests on kernel images, last session), shared tree blocks, keyed and shared references and snapshots written beside shared data (last session and the snapshot volumes above), xattrs, hard links, symlinks, and the crash cut plus both checkers for each.
- Fuzz after the last engine change, in WSL, no finding (`b4/fuzz-write2.out`, `fuzz-mount2.out`): `btrfs_write` (the step now covers `write_xattr`, `remove_xattr`, `link`, `remove_name`, `create_link`) 18 707 runs in 601 s, `btrfs_mount` (its walk now calls `xattrs`, `read_xattr`, `link_count`; new seed `btrfs-synth-extras` with colliding attributes, an extended reference and a symlink) 824 875 runs in 601 s.
- Gates: `atlas-btrfs` `cargo test --release` (52 pass, 12 ignored: the image tests), clippy `--lib --tests --all-features` and `--lib` with no features `-D warnings`, fmt; app `cargo fmt --all --check`, workspace clippy `-D warnings --all-targets --all-features`, `cargo test -p disk-atlas-lib btrfs`.

**Open.**
- missing: redo the Btrfs lines of `state/sources/writing.rs` (commit "Y4 B3: Btrfs preflight, refusal and confirmation") on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app (Enable writing, confirmation, refusal text, bin; deleting one name of a multi-name file; a symlink and attributes through the app) has no screenshot or driven run -> Z

NEXT: B5
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B5: SquashFS and cramfs readers, rebuild, change list (2026-12-05, session 1: the cramfs half of the readers)

Not finished (the unit is split by the advisor: this session the readers, the next the rebuild and the change list). Done: **`atlas-cramfs`** (new crate, `Libraries\Rust\atlas-cramfs`, main `46b0c08`, worktree `atlas-cramfs-y4b` on branch `y4-b` at the same commit; no Claude lines in any commit): reader (both byte orders, padded images, holes, block size found from the data or given, CRC-32, every field validated, a folder's entries must follow its inode), `build::encode` (a tree to a seekable output, streaming file data from a `BlockSource` a block at a time; refuses a file over 16 MiB, a name over 252 bytes, a user over 16 bits, a group over 8 bits, an image over 256 MiB), `testkit` (sample images, seeds, `fuzz_open`), fuzz target `open`, README, CHANGELOG. In the app: `Content::Cramfs` probe and `mount` in `fs/probe.rs`, `pub use atlas_cramfs as cramfs`, `atlas-cramfs` in the workspace and lib `Cargo.toml` (rule 10 path dependency), `cramfs_tests.rs` (probe and mount in both byte orders and padded). Measurements and traps: the B5 line of `design/y4-writers.md` "Changes during build".

- Proof: all six B0 images (little, host, blk8k, holes, pad, big) read with the names, modes, sizes, file CRC-32s and link targets the kernel mount (or `fsck.cramfs --extract`) shows, and the superblock CRC verifies on each; five encoder images (little, big, holes, padded, 8k) pass `tools/y4/check-linux.sh cramfs`. Gates: `atlas-cramfs` `cargo test` (4 pass, 4 ignored image and seed tests; the ignored ones pass), clippy `--lib --tests --all-features` and `--lib` with no features `-D warnings`, fmt; app `cargo fmt --all`, `cargo check --workspace`, workspace clippy `-D warnings --all-targets --all-features`, `cargo test -p disk-atlas-lib --lib -- cramfs probe`.
- The carried item "check-linux.sh must call `fsck.cramfs --extract`" is closed: F0's `tools/y4/check-linux.sh` already does (`--extract=<dir>`, `-b` from `--block-size`, and a kernel-mount walk for the `-z` images fsck refuses; it ran above).
- No new dependency for cramfs (`miniz_oxide` 0.8 is already `atlas-btrfs`'s). For SquashFS, checked for rule 7 (freshness on 2026-12-05, all GPL-3 compatible): `lz4_flex` 0.14.2 (MIT, updated 2026-11), `lzokay-native` 0.2.1 (MIT, pure Rust, compress and decompress, 2026-11), `lzma-rust2` 0.26.0 (Apache-2.0, pure Rust LZMA, LZMA2, xz and BCJ, 2026-11), `zstd` 0.14 (already in `atlas-btrfs`), `miniz_oxide` 0.8 (deflate both ways). `lzma-rs` is stale and `lzo1x` is GPL-2.0 only: not used.

For the next B5 session (SquashFS reader first, then rebuild and the change list; the advisor's plan, kept):
- `atlas-squashfs`: the directory exists with `Cargo.toml` (GPL-3.0-or-later, 26.1.0-a, no dependencies added yet: add `miniz_oxide`, `zstd`, `lz4_flex`, `lzokay-native`, `lzma-rust2` with a comment each), `LICENSE`, `.gitignore`, an empty `src/` and `fuzz/fuzz_targets/`, and a `git init -b main` with no commit. Copy `atlas-cramfs` as the template (lint header in `lib.rs`, `format.rs` / `read.rs` / `build.rs` / `testkit.rs` split, `Cargo.toml` lints, `fuzz/Cargo.toml`). Then `git worktree add ../atlas-squashfs-y4b -b y4-b` after the first commit.
- Reader scope: superblock (4.0), the compressor options block (keep its raw bytes: the rebuild carries them), inode and directory tables, fragment, id, export and xattr tables, all six compressors; plumbing as cramfs (probe line, mount line, fuzz target, ignored tests on `X:\disk-atlas-testing\y4-b\images\squashfs\*.sqfs`; manifests like `b5\cramfs-manifests.sh` with `manifest.py`, here `unsquashfs -d` or the kernel mount; the WSL kernel cannot mount zstd or lzma SquashFS).
- cramfs rebuild is not ready yet: `build::encode` always decompresses and recompresses each block at level 9, and §8.3 wants unchanged data streamed raw. Add a raw-block `Data` variant (copy the compressed bytes as they are, rewrite the end pointers, keep the uncompressed bit and holes) for the case of the same block size and byte order, or a 256 MiB rebuild is slow (rule 11). `Cramfs` already exposes order, base, block size, flags, name and edition for the options. Format strings the F1 bin rule expects (`bin_y4_tests.rs`): `cramfs` (ours, matches) and `SquashFS` (use exactly that for `info().format`).
- Rebuild and the change list (the advisor's notes): the change list records sources it can reopen (a host path, or a source volume and node), never a one-shot reader, so `create_file`'s reader (`fs.rs:1172`) is the open question: read it and the app's copy call site first. `WriterRow::open_writable(Arc<dyn BlockTarget>, ..)` gives a block target but the rebuild needs the image's path and the app's own mount closed before the atomic replace (rule 1): a new row kind in F's `writable.rs` is one rebased commit with advisor moment 3. Layout: unchanged full data blocks copied raw when the block size is unchanged; fragments and every metadata table rebuilt; where there is no encoder, write blocks uncompressed and say so in the confirmation (record under "Changes during build"). Cramfs limits are refused when the change is recorded, not at Apply. A cut anywhere leaves the original intact; a leftover `.rebuild` is removed on the next open. Outside check: `unsquashfs -d` / `fsck.cramfs --extract` plus a byte compare (`-lls` only lists). The pending-changes bar is UI built with U's components: dark and light screenshots of the running window.

**Open.**
- missing: `atlas-squashfs` (reader, probe and mount line, fuzz target, tests on the B0 variant images) -> B5
- missing: rebuild-on-Apply for SquashFS and cramfs (`build::encode` exists for cramfs; SquashFS has no encoder), the generic change list and the pending-changes bar, the confirmation text, `.rebuild` cleanup, crash cuts of Apply -> B5
- unverified: no fuzz run of `atlas-cramfs` (`open` target built, never run; 10 minutes in WSL) -> B5
- missing: redo the Btrfs lines of `state/sources/writing.rs` (commit "Y4 B3: Btrfs preflight, refusal and confirmation") on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app (Enable writing, confirmation, refusal text, bin; deleting one name of a multi-name file; a symlink and attributes through the app) has no screenshot or driven run -> Z

NEXT: B5 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B5: SquashFS reader, cramfs fuzz (2026-12-06, session 2; the rebuild and the change list are still to do)

Not finished (the unit stays split as the advisor set it: readers first, rebuild and change list next). Done: **`atlas-squashfs`** (new crate, `Libraries/Rust/atlas-squashfs`, main `6304142`; the worktree `atlas-squashfs-y4b` on branch `y4-b` is at the same commit; no Claude lines in any commit): the reader (`src/{format,comp,read,testkit,tests}.rs`: superblock 4.0, metadata blocks as one stream, basic and extended inodes of every kind, directory runs, data blocks with sparse and stored blocks, fragments, the id, export and xattr id tables, `user.`, `trusted.` and `security.` attributes in line and out of line, the compressor options block kept as stored), all six decoders (`miniz_oxide` gzip, `lzma-rust2` lzma and xz, `lzokay-native` lzo, `lz4_flex` lz4, `zstd` zstd; size caps and a 64 MiB memory limit on the dictionary), `testkit` (a hand-made uncompressed image, seeds, `fuzz_open`), fuzz target `open`, README, CHANGELOG. In the app: `Content::Squashfs`, its probe (`hsqs` and version 4) and mount line in `fs/probe.rs`, `pub use atlas_squashfs as squashfs`, the crate in the workspace and lib `Cargo.toml` (rule 10 path dependency), `squashfs_tests.rs`. Facts and measurements: the B5 line of `design/y4-writers.md` "Changes during build" (2026-12-06).

- Proof: all 20 images (the 18 B0 variants and `extra`, `extra-gz`, made by `b5/mk-extra.sh`) read exactly as `unsquashfs -d` extracts them: names, modes, sizes, CRC-32 of every file, link targets and every attribute (`b5/squashfs-manifests.sh`, test `b0_images_match_the_outside_manifests`), six compressors, 4 KiB and 1 MiB blocks, with and without fragments, exports, xattrs, uncompressed, xz BCJ and dictionary, lz4hc; the export table finds an inode by number. Fuzz in WSL, 601 s each, no finding: `atlas-squashfs` `open` 4 507 760 runs (seeds: the tiny image and the B0 images; `b5/fuzz-squashfs.out`) and `atlas-cramfs` `open` 1 272 393 runs (`b5/fuzz-cramfs.out`). Gates: `atlas-squashfs` `cargo test` (6 pass, 3 ignored image tests that pass), clippy `--lib --tests --all-features` and `--lib` with no features `-D warnings`, fmt, `cargo package --list`; app `cargo fmt --all --check`, workspace clippy `-D warnings --all-targets --all-features` (clean), `cargo test -p disk-atlas-lib --lib -- squashfs probe` (35 pass), `graphify update .`.
- New dependencies of `atlas-squashfs` (rule 7, all GPL-3 compatible, released 2026-11 or later, recorded in its `Cargo.toml`): `lz4_flex` 0.14 (MIT), `lzokay-native` 0.2 (MIT, pure Rust), `lzma-rust2` 0.26 (Apache-2.0); `miniz_oxide` and `zstd` are the ones `atlas-btrfs` has.
- Housekeeping: `lane-b.md` and the design file had control bytes where an earlier Python heredoc turned a backslash and a letter into one (a bell, a form feed, a backspace) and one stray Latin-1 byte; all repaired. Edit these files only with forward slashes in paths.

For the next B5 session (the rebuild, in this order):
- Work in `atlas-squashfs-y4b` (branch `y4-b`) and `atlas-cramfs-y4b`, fast-forward their `main` before the hand-off.
- Measure the xattr id entry's third word before the SquashFS encoder writes it: the reader ignores it because one data point (12 for a 14-byte entry) is not its length; `extra.sqfs` has entries of many sizes (dump the id table with Python and fit the formula).
- cramfs: the raw-block `Data` variant (see the entry of session 1). SquashFS encoder: tree to image with the options, block size and compressor of the source (`compressor_options` is the raw bytes to write back after the superblock), data blocks of unchanged files copied raw, fragments and every table rebuilt; where a compressor has no encoder crate, write blocks stored and say so in the confirmation.
- The change list and the pending-changes bar, the open questions of session 1 (a reopenable source for `create_file`, a path-based row kind in F's `writable.rs`, one rebased commit with advisor moment 3).

**Open.**
- missing: cramfs rebuild without recompressing unchanged blocks (the raw-block `Data` variant in `build::encode`) -> B5
- missing: the SquashFS encoder (tree to image with the source's compressor, block size and options; xattr id words measured first) -> B5
- missing: the generic change list and the pending-changes bar (U's components, dark and light screenshots of the running window), with a reopenable source for `create_file` -> B5
- missing: Apply: the confirmation text, `<name>.rebuild` beside the original, atomic replace with the app's own mount closed, `.rebuild` removed on the next open, crash cuts of Apply, the path-based `writable.rs` row kind -> B5
- missing: rebuilt images checked by `unsquashfs -d` and `fsck.cramfs --extract` with a byte compare, and a fuzz run of both encoders -> B5
- missing: redo the Btrfs lines of `state/sources/writing.rs` (commit "Y4 B3: Btrfs preflight, refusal and confirmation") on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app (Enable writing, confirmation, refusal text, bin; deleting one name of a multi-name file; a symlink and attributes through the app) has no screenshot or driven run -> Z
- unverified: a SquashFS and a cramfs image opened in the running window (list, read, Properties; dark and light) -> Z
- unverified: the app's recursive walkers (folder sizes, copy, search index) on an image where a folder lists itself as a child (neither reader refuses it: other tools may not write the post-order layout) -> Z

NEXT: B5 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B5: the rebuild engines and Apply's mechanics (2026-12-11, session 3; the pending-changes bar is still to do)

Not finished (the unit stays split: engines and Apply here, the bar and the explorer's recording of changes next). Done, engines in the atlas crates' `main` (`atlas-cramfs` 7e97eb9, `atlas-squashfs` b23bfb0; worktrees `atlas-*-y4b` on branch `y4-b` at the same commits; no Claude lines in any commit): **cramfs raw-block copy** (`Cramfs::tree`, `RawFile`, `Data::Raw`: the stored blocks of a file of the same block size are copied with their uncompressed bit; a hole stays a hole only where the new image has the holes flag), **the SquashFS encoder** (`atlas_squashfs::build`: tree to image with the source's compressor, block size and options block; all six compressors encode (gzip, lzma, lzo, xz, lz4, zstd), fragments, holes for zero blocks, xattrs, export table, id table, hard links as one inode, special files; unchanged blocks copied raw and `mksquashfs`'s shared data stays shared; `Squashfs::tree`, `RawFile`), a fuzz target `rebuild` in each crate (mount, rebuild with the image's settings and with another block size, compressor and fragment setting, reopen, compare every name, mode, owner, size, CRC, target and attribute). In the app lib: `fs/rebuild.rs` (`ChangeList` with `record` that refuses what the format cannot hold when the change is recorded, `Change` (new folder, add file, overwrite, remove, rename, move), `Source` that reopens (host path, bytes, a node of another volume, or a file of the image itself resolved at Apply: `Image(path)`), `rebuild_squashfs`, `rebuild_cramfs`, `apply_atomically` (`<name>.rebuild` made with `create_new`, synced, renamed over the original), `remove_stale`, `RebuildFormat::confirmation`) and `fs/rebuild_tests.rs`. Measurements and decisions: the B5 line of 2026-12-11 in `design/y4-writers.md` "Changes during build" (the xattr size word is `len(full name) + 1 + len(value)` per pair; lz4 needs its options block).

- Proof: the 21 SquashFS images (the 20 of session 2 and `xattr3`) and the 6 cramfs images rebuilt with no change pass `check-linux.sh` (`unsquashfs -d`, `fsck.cramfs --extract`), their extraction equals the original's manifests (names, modes, sizes, CRC-32, targets, attributes), the kernel mounts the rebuilt gzip, lz4, lzo and uncompressed ones equal (xz, lzma and zstd: the WSL kernel cannot mount them) and shows the same attributes on three images; the encoder's own 12 SquashFS images (six compressors, with and without fragments, built from a tree with big, sparse, empty, linked, special and attributed files and a 700-entry folder) pass the same checks. Rebuilds with changes of every kind (a longer and a shorter overwrite, a copy within the image, a 300 000-byte host file, a new folder with a file, a move, a rename, a removal) on all 21 SquashFS and 6 cramfs images (`b5/changes-check.sh`): 27 of 27 pass `check-linux.sh` and the extraction equals our manifest. Hard links by `mksquashfs` (three names, two folders): the rebuilt image mounted by the kernel shows link count 3 and one inode, as the original (`b5/hardlinks-check.sh`). Crash cuts of Apply through the whole build with the changes applied, for both formats: every 37th (SquashFS) and 61st (cramfs) byte of a rebuild (`a_failure_anywhere_in_apply_leaves_the_original_whole`: the original is byte-identical and no `.rebuild` remains each time), a simulated crash that leaves half a `.rebuild` (removed by `remove_stale` and by the next Apply), a source gone at Apply and a change against a path that is not there (the original untouched). Fuzz in WSL, 601 s each: `atlas-cramfs` `rebuild` 513 110 runs, no finding; `atlas-squashfs` `rebuild`: the first run found a harness mismatch at 161 278 runs (a directory entry whose type says another kind than the inode: the rebuild writes the inode's kind; the harness now compares inode kinds), second run 436 570 runs, no finding. The advisor's review at commit time then found `tree()` amplifying memory (386 to 459 MB resident on inputs of 4 KiB: a folder listed twice was walked twice, each name copying its attributes): both `tree()`s now refuse a folder listed twice and bound the bytes of names, targets and attributes; the follow-up runs, with `-rss_limit_mb=1024` and the first crash input replayed first, found nothing: `atlas-squashfs` `rebuild` 707 538 runs (peak 456 MB, unchanged, so the SquashFS peak is the fuzzer's corpus and decoders rather than the tree; not investigated further) and `atlas-cramfs` `rebuild` 452 086 runs (peak 242 MB, was 386 MB).
- Gates: `atlas-cramfs` and `atlas-squashfs` `cargo test` (cramfs 5 pass and 5 ignored; squashfs 9 pass and 6 ignored image tests that pass), clippy `--lib --tests --all-features` and `--lib` with no features `-D warnings`, fmt; app `cargo fmt --all --check`, workspace clippy `-D warnings --all-targets --all-features` clean, `cargo test -p disk-atlas-lib --lib rebuild` (6 pass), `graphify update .`.
- Dependencies: `atlas-squashfs` now also compresses (`lzma-rust2` feature `encoder`, `lz4_flex` feature `safe-encode`); nothing new in the app.
- Review fixes (advisor, moment 3): overwriting one name of a hard-linked SquashFS file makes it its own file (it was silently dropped before); `Source::Image` for copies within the image; new and overwritten nodes get the current time; the cut test now goes through `build_squashfs` / `build_cramfs` with changes applied, for both formats.
- Decisions: the rebuild does not go through a `WriterRow` (that row mounts a `BlockTarget`; here Apply needs the image's path and the app's own mount closed), so Settings' list of writable formats does not name SquashFS and cramfs yet: the pending-changes bar's session adds them in the place F4 leaves for it. The rebuild is single-threaded for data that must be recompressed (a block size or compressor change would be the only case; Apply keeps both), and copies unchanged blocks as they are.

**Open.**
- missing: the pending-changes bar (U's components, dark and light screenshots of the running window), Enable writing for SquashFS and cramfs images, recording the explorer's copy in, new folder, rename, move, overwrite and delete into the `ChangeList`, the confirmation shown (text is `RebuildFormat::confirmation`; F's `writing.rs` structure from F4), closing the app's own mount of the image before Apply, calling `remove_stale` when an image is opened, Discard -> B5
- unverified: rebuild time and memory of a large image (256 MiB cramfs, a SquashFS of some GiB) were not measured; unchanged blocks are copied, but the cramfs encoder writes unbuffered through the file and a SquashFS tail is read through the source's block cache -> B5
- unverified: rebuilding an image whose compressor is xz with BCJ filters or lzma with a changed dictionary: the options block is kept and our blocks use no filter (valid, read by `unsquashfs`; the kernel cannot be tried here) -> Z
- missing: redo the Btrfs lines of `state/sources/writing.rs` (commit "Y4 B3: Btrfs preflight, refusal and confirmation") on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app (Enable writing, confirmation, refusal text, bin; deleting one name of a multi-name file; a symlink and attributes through the app) has no screenshot or driven run -> Z
- unverified: a SquashFS and a cramfs image opened in the running window (list, read, Properties; dark and light) -> Z
- unverified: the app's recursive walkers (folder sizes, copy, search index) on an image where a folder lists itself as a child (neither reader refuses it; both `tree()` calls stop it with a budget) -> Z

NEXT: B5 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B5: the pending-changes bar (2026-12-11, session 4: reading and plan only, usage limit)

No code written; the worktree was clean at the start and the only change is this entry. Reading done, with the advisor's review of the plan (moment 1), for the next session:
- The app's write path for a mounted volume is `PortableWriter::hfs(fs)` -> `HfsWriter::new(fs)`, which needs only `fs.writer()` (a `FileSystemWrite`); the explorer lists through the same `fs`. So the plan is an **overlay `FileSystem`** in the lib (over the read-only mount, with synthesized `NodeId`s in a tagged range, parent/name tracking for the nodes it has listed, `read_dir`/`lookup`/`metadata`/`open` showing pending state, `writer()` recording into `ChangeList`). Enable writing for SquashFS and cramfs then goes through `finish_enable` with the overlay as `fs`, and nothing else in the explorer changes.
- **The blocker to settle first:** `FileSystemWrite::create_file` / `create_file_with` / `overwrite` take `&mut dyn Read`, which the overlay cannot reopen at Apply. `HfsWriter::copy_in` (`state/hfs_writer.rs` ~500-560) opens the host file itself and knows the path. Options: a path-carrying entry (e.g. a `NewFile` field or a `PendingSource` hook the overlay's writer reads before `create_file`), a `Source::Host(path)` recorded in `copy_in` before the call, or (rejected: breaks rule 11) buffering the bytes. Copies from another open volume (`transfers.rs`, `copy_within`) must land as `Source::Volume` / `Source::Image`, not bytes. `portable.rs` is U's file and `hfs_writer.rs` F's: keep the seam small.
- Also check: F1's bin rule for these two formats (`bin_y4_tests.rs`, `fs/bin.rs`): Delete must be a `Remove`, so `can_trash` / `write_support` say no to a bin; Apply on Windows needs every `Arc` on the image dropped first (the overlay's base mount, `swap_fs_in_windows`, preview, thumbnail, folder-size and index tasks); every exit path with pending changes (Turn writing off, `disable_all_writing`, closing the image) must Apply, Discard or refuse, never drop the list; call `remove_stale` when an image is opened.
- Order for the next session: one vertical slice (Enable, new folder, copy in a host file, delete, rename, bar count, `RebuildFormat::confirmation`, Apply, reopened image shows it, `check-linux.sh` plus a byte compare), then the bar with U's components and dark and light screenshots, then the large-image timing (a generated 256 MiB cramfs and a multi-GiB SquashFS, time and peak RSS), then the commit-time advisor call.

**Open.** (all carried again; the two B0 and B5 "missing" items about check-linux.sh, `atlas-squashfs`, rebuild engines and the cramfs fuzz run are closed by sessions 1 to 3)
- missing: the overlay `FileSystem`, the reopenable source for `create_file` / `overwrite`, Enable writing for SquashFS and cramfs images, the pending-changes bar (U's components, dark and light screenshots of the running window), the confirmation shown, closing the app's own mount before Apply, `remove_stale` on open, Discard, the exit paths -> B5
- unverified: rebuild time and memory of a large image (256 MiB cramfs, a SquashFS of some GiB) were not measured -> B5
- unverified: rebuilding an image whose compressor is xz with BCJ filters or lzma with a changed dictionary (kernel cannot be tried here) -> Z
- missing: redo the Btrfs lines of `state/sources/writing.rs` on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app -> Z
- unverified: a SquashFS and a cramfs image opened in the running window (list, read, Properties; dark and light) -> Z
- unverified: the app's recursive walkers on an image where a folder lists itself as a child -> Z

NEXT: B5 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B5: the pending view over SquashFS and cramfs images (2026-12-11, session 5; the app wiring and the bar are still to do)

Not finished (resumed after session 4 ended without a hand-off; nothing was uncommitted). Done, in the app lib (no atlas crate changed; `atlas-cramfs` 7e97eb9 and `atlas-squashfs` b23bfb0 stay on their `main`): **`fs/pending.rs` `PendingFs`**, the overlay session 4 planned: a `FileSystem` and `FileSystemWrite` over the read-only mount that records every write in the `ChangeList` and shows it at once (new folder, new file, overwrite, rename, move, rename-and-move as a checked pair, remove, copy within the image through `clone_file`), with its own id for every name (a SquashFS file with several names is acted on under the name it was reached through; ids never reused after `take_changes` / `discard`), `with_source(Source, || ...)` for the reopenable source of `create_file` / `overwrite` (no source: only an empty file; never buffered), `write_support` that allows only what `Change` holds, `pending()`, `changes()`, `take_changes()`, `discard()`. `RebuildFormat::check_name` factored out of `ChangeList::record`. Decisions: the "Changes during build" line "B5, 2026-12-11, session 5" in `design/y4-writers.md` (also removed a duplicated B5 line there).

- Proof (our reader only; the outside checkers come with the app's end-to-end run): `pending_tests.rs`, 6 tests: every kind of change on a SquashFS sample shows at once and the image rebuilt from the taken list reads exactly as the view did (names, modes, sizes, CRC-32, targets, attributes; 10 changes, among them a folder renamed then written into, one name of a hard link moved while the other reads the same bytes, a 300 000-byte host file); the same on cramfs; no source is refused and the hint is gone after the call; cramfs limits and a clashing name refused when recorded, nothing recorded; Discard. The advisor's commit-time review (moment 3) found three bugs, fixed with a test each: a folder whose first listed entries were removed counted as empty (a recursive Remove would have dropped its other files); a copy of a copy named the first original's old path (Apply would fail or copy the wrong file); ids were reused after Discard (a stale selection could remove another file).
- Gates: `cargo fmt --all --check`, workspace clippy `-D warnings --all-targets --all-features` clean, `cargo test -p disk-atlas-lib --lib -- pending rebuild` (13 pass, 1 ignored), `graphify update .`. Commits d0d72b1, 857e59b (no Claude lines).

For the next B5 session (app slice, then the bar):
- First `PendingFs::replay(base, format, &ChangeList)` in the lib (re-applies each change through the writer by path: `with_source` for added and overwritten files, `clone_file` for `Image` sources; test: the replayed view equals the view before), so a failed Apply (source gone, disk full) re-mounts and replays instead of losing the list; the app keeps the list until Apply succeeds.
- The app: Enable writing for SquashFS and cramfs through `finish_enable` with the `PendingFs` as `fs` (F's `writing.rs`, structure of F4 if on `dev`); the `copy_in` seam in F's `state/hfs_writer.rs` (~line 518-560: wrap `create_file` / `create_file_with` in `with_source(Source::Host(item.path))`; one small rebased commit with advisor moment 3, or a line in `lane-f.md`); copies from another open volume in `transfers.rs` as `Source::Volume`; F1's bin rule for `SquashFS` and `cramfs` (`bin_y4_tests.rs`: Delete must be a remove); before Apply drop every `Arc` on the overlay and the mount (preview, thumbnail, folder sizes, index); `remove_stale` when an image is opened; Turn writing off, `disable_all_writing` and closing the image with pending changes must Apply, Discard or refuse. Then one end-to-end run: `check-linux.sh` and a byte compare on an image changed through the app.
- Then the bar with U's components, dark and light screenshots; then the large-image timing (256 MiB cramfs, a SquashFS of some GiB: time and peak RSS).

**Open.**
- missing: `PendingFs::replay` so a failed Apply keeps the list -> B5
- missing: the app wiring (Enable writing for SquashFS and cramfs with `PendingFs`, the `copy_in` source seam in `hfs_writer.rs`, cross-volume copies as `Source::Volume`, the bin rule check, closing every handle before Apply, `remove_stale` on open, the exit paths with pending changes), an end-to-end run checked by `check-linux.sh` with a byte compare -> B5
- missing: the pending-changes bar (U's components, the confirmation `RebuildFormat::confirmation`, Apply and Discard, dark and light screenshots of the running window) -> B5
- unverified: rebuild time and memory of a large image (256 MiB cramfs, a SquashFS of some GiB) were not measured -> B5
- unverified: rebuilding an image whose compressor is xz with BCJ filters or lzma with a changed dictionary (kernel cannot be tried here) -> Z
- missing: redo the Btrfs lines of `state/sources/writing.rs` on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app -> Z
- unverified: a SquashFS and a cramfs image opened in the running window (list, read, Properties; dark and light) -> Z
- unverified: the app's recursive walkers on an image where a folder lists itself as a child -> Z

NEXT: B5 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## B5: Enable writing, Apply and Discard for SquashFS and cramfs images (2026-12-11, session 6; the bar's UI is still to do)

Not finished (the pending-changes bar and its screenshots are next). Done (commits 4f87f83, ca8563f, no Claude lines; no atlas crate changed): **the app wiring of the image rebuild.** Lib: `RebuildFormat::from_name` / `::rebuild`; `PendingFs::set_applying` (changes refused while Apply builds), `close` refused while changes are pending, every view takes its own id range above 2^62 (an id a window kept from the reader or an earlier view finds nothing). App: new `state/sources/rebuild.rs` (`refusal`: only a raw image file that is the volume alone; the question from `RebuildFormat::confirmation`; `enable_rebuild` with `remove_stale` and a fresh read mount without the sidecar merge; `pending_changes`, `apply_question`, `apply_changes`, `discard_changes` for the bar; `pending_eject_refusal`; `drop_pending_when_experimental_goes`), hooks in F's `writing.rs` (offer, target, preflight, question, enable, `disable_all_writing`; written before F4 is on `dev`, as B3's Btrfs lines), the copy-in source seam in F's `hfs_writer.rs` (`with_source(Source::Host(item.path))` around the non-NTFS `create_file`), an eject guard in `sources.rs`, dev-dependencies `atlas-cramfs` / `atlas-squashfs` (`test-util`) in the app's `Cargo.toml`.

- Measured (Windows, NTFS host folder): **Apply's rename replaces the image while the app's read mount (`image::open`, default share mode) is open**, and the old mount keeps reading the old bytes (`apply_replaces_the_image_while_the_read_mount_is_open`). So Apply needs no handle chasing and **`PendingFs::replay` is not needed**: the list is kept (`changes()`, not `take_changes()`) until the rename succeeded, and a failure leaves the view and the original as they were.
- Proof: the explorer's own writer (`HfsWriter`: copy in a 300 000-byte host file and a folder with a file and an empty folder, new folder, rename-and-move, copy within of a folder, delete) on the pending view of **all 28 B0 images** (22 SquashFS, 6 cramfs), the view equals the rebuilt image (`b0_images_changed_through_the_explorers_writer`), and **`check-linux.sh` plus the extraction compare pass on all 28** (`b5/changes-check.sh b5/app-chg`, `b5/app-chg-check.out`). App tests: the same on the testkit images, the view after Apply covers the new file length, the offer (image files only), the question. The advisor's review (moment 3) found four bugs, fixed in ca8563f: the volume length after Apply was the old one (a truncated mount), ids could repeat between views, eject lost the list (the refusal came after the writers were taken), a rebuild that could not be read again unfroze a stale view.
- Gates: `cargo fmt --all`, workspace clippy `-D warnings --all-targets --all-features` and lib clippy `--lib` clean, `cargo test -p disk-atlas-lib --lib -- pending rebuild bin_y4 writable` (43 pass), `cargo test -p disk-atlas --bin disk-atlas -- writing rebuild hfs_writer sources` (78 pass), `graphify update .`.
- Decisions (in `design/y4-writers.md` "Changes during build", B5 session 6): Turn writing off and eject refuse while changes are pending; Experimental off discards them with a notice naming the count (the image is unchanged); quitting drops them (the image is unchanged; a quit question belongs to the bar); `remove_stale` runs at Enable writing, not at every open.

For the next B5 session (the bar): build the pending-changes bar with U's components over `Sources::pending_changes(id)` (count), `apply_question(id)` (the confirmation), `apply_changes(id)` and `discard_changes(id)`, remove the `#[expect(dead_code)]` on that `impl` in `state/sources/rebuild.rs`; drive it in the running window (Enable on a SquashFS and a cramfs image, a paste, new folder, rename, delete, Apply, Discard; dark and light screenshots); then the large-image timing (256 MiB cramfs, a SquashFS of some GiB: time and peak RSS; the app logs `image rebuilt ms=`).

**Open.**
- missing: the pending-changes bar (U's components, Apply with `apply_question`, Discard, dark and light screenshots of the running window, a question on quit with changes pending) -> B5
- unverified: rebuild time and memory of a large image (256 MiB cramfs, a SquashFS of some GiB) were not measured -> B5
- unverified: Apply's replace on an image kept on a FAT, exFAT or network folder (measured on NTFS only; without POSIX rename it fails safely, original whole, list kept, but could never succeed) -> B5
- missing: explorer paths that give `create_file` no reopenable source are refused on these images ("names no source it can read again"): copies from another image volume, an archive or a phone; a host file that is deleted or changed before Apply fails the Apply (original whole, list kept); copy within leaves out links and special files (`PendingFs` has no `create_link`) -> B5
- unverified: rebuilding an image whose compressor is xz with BCJ filters or lzma with a changed dictionary (kernel cannot be tried here) -> Z
- missing: redo the Btrfs lines and the SquashFS / cramfs hooks of `state/sources/writing.rs` on F4's structure when F4 reaches `dev` -> F4
- unverified: the Btrfs row in the running app -> Z
- unverified: a SquashFS and a cramfs image opened in the running window (list, read, Properties; dark and light) -> Z
- unverified: the app's recursive walkers on an image where a folder lists itself as a child -> Z

NEXT: B5 (continue)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
