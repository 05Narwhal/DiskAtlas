# Y4 lane E: ext, qcow2, archives

## E0: `atlas-ext` and the reader (2026-12-02/03)

**Built.**
- New crate `Libraries\Rust\atlas-ext` (GPL-3.0-or-later, Julian e12022048494ca; `26.1.0-a`; `main` at `db5cb5b`, from the sibling worktree `atlas-ext-y4e`, branch `y4-e`). An own reader replaces the third-party `ext4-view`: groups (`flex_bg`, `meta_bg`, `64bit`), extent trees and block maps, linear / htree / inline / casefold folders, inline data, xattrs, fast and slow links, `metadata_csum` and `gdt_csum` checks, JBD2 replay in memory, `extents`, `allocation_map`, `xattrs`, `orphans()`, `unknown_write_features()` (for E5's refusals).
- App: `fs/ext/` and `vendor/ext4-view` are gone; `fs/mod.rs` re-exports `atlas_ext as ext`; stubs `fs/ext_tests.rs`, `fs/ext_fuzz_seeds.rs`; `tools/fuzz-all.sh` gives `ext_mount` 4 MiB inputs. Node ids are inode numbers now (root 2); old saved ext indexes are retired, because the volume path compares the whole identity and `change` differs.

**Verified.** `examples/walk` equals the kernel's manifest on 16 images (list and measurements: `design/y4-writers.md` "Changes during build", E0); crate: 18 tests, clippy clean with and without features; app: `cargo check --workspace --all-targets`, `disk-atlas-lib` clippy, `cargo fmt --check`, 680 engine tests (before the rebase on F0's commits; the 3 ext tests again after it). Fuzz: the crate's `mount` target 601 s, 31 983 runs, no finding.

**Advisor.** Moment 1 (own reader, slices, traps); moment 3 before the app commit (shared files: root `Cargo.toml`, `fs/mod.rs`): its checks are done (ignorable folding against `debugfs`, saved-index keys, provenance note and question, README claims, depth-2 extent tree confirmed).

**Julian.** e12022048494ca: new crates GPL-3.0-or-later. e120309313121a (clean room, details from prior knowledge proven by measurement): "Acceptable: verified by measurement is enough".

**For E1.** E1 runs after F1, which was not on `dev` when E0 ended: rebase on `dev` first and wait for it. Work in `.worktrees/y4-e` and `atlas-ext-y4e` (both kept). `Volume`, `Superblock`, `Group` and `Inode` in the crate are read-only views; the group parser keeps only what reading needs, so E1 adds the counts and flags. WSL: `cargo` and `cargo-fuzz` are the default user's (`bash -l`), not root's; scripts `X:\disk-atlas-testing\y4-e\e0\` (`make.sh` makes the 16-image matrix, `fuzz.sh`). The kernel there cannot mount casefold volumes.

**Open.**
- unverified: Julian's relicensing request, relayed by the manager during E0, in his words: "oh could you also change high-value atlas-* packages like NTFS and APFS with a lot of efort put into read and write into the same GPL or later licensce you just sent to lane E?" (meaning GPL-3.0-or-later). Not part of E0. Note for Z: before editing, Z lists the existing atlas-* crates it proposes to relicense (NTFS, APFS and others with substantial read and write work) and gets Julian's OK on that list through ask.ps1, before Publish; already published MIT/Apache versions stay under that licence -> Z
- unverified: casefold folders checked only against an e2fsprogs-built image (`mke2fs -d`, `debugfs`, `e2fsck -fyD`), never a kernel's: the WSL kernel has no `CONFIG_UNICODE`; use Kali's stock kernel in QEMU as lane X does -> E3
- unverified: `Ext::orphans()` (superblock chain and orphan file) never run on a volume with a real orphan -> E5
- unverified: `bigalloc`, attribute values in their own inodes, `largedir`, `mmp`, block sizes other than 1 and 4 KiB: accepted at mount, never exercised on a real image -> E5
- unverified: ext in the running app (listing, disk-strip shading, selection marks, the new node ids) not looked at -> E5
- unverified: the app's `fuzz/ext_mount` target not rebuilt or run since the switch (the fuzz crate's atlas paths are Windows paths; only the crate's own target ran) -> E5

## E1: the ext allocator (2026-12-03)

**Built** (in `atlas-ext`, `main` at `59a9c0c`; no app code changed).
- `src/write/`: a transaction of staged metadata blocks (`txn.rs`; E4's journal goes in front of its write-home step, `revoked()` is for it), group descriptors with checksums (`desc.rs`), the volume's own blocks and uninitialised bitmaps (`layout.rs`), block and inode allocation in clusters, deferred frees, `itable_unused`, zeroing of never-initialised table slots, placement, superblock totals (`alloc.rs`), the allocation part of `check` (`verify.rs`; E5 wraps it in F1's `CheckReport`), `write::refusal` and `write::open`. Crate-private until E5; `examples/alloc_probe.rs` and fuzz target `alloc` drive it through the `test-util` feature.
- Reader fix: 1 KiB-block `bigalloc` volumes mount now (the descriptors were looked for over the superblock).
- F1 was not on `dev` when the unit began; E1 needed nothing of it and was built in the crate alone, then rebased on `dev` with F1 in and checked against F1's `atlas-fs-core`.

**Verified.** Outside: `e2fsck -fn` and `dumpe2fs` on 14 images, details and measurements in `design/y4-writers.md` "Changes during build" (E1); all clean, with a negative control for the table zeroing. Reader: E0's 16 images and 4 of E1's equal their manifests. Crate: 30 tests, clippy clean plain and with all features, fmt. Fuzz: `alloc`, 601 s, 128 504 runs, no finding. App against the new crate: `cargo check --workspace --all-targets`, `disk-atlas-lib` clippy, 680 engine tests, `cargo fmt --check`. **No crash cuts**: there is no operation and no journal yet; a cut inside `commit` leaves bitmaps and counts disagreeing until E4.

**Advisor.** Moment 1 (don't wait for F1; staged blocks; measure checksums; bigger images; tests e2fsck can judge); moment 3 before the commit (record Julian's answer with owners, rewalk E0's images, build the app against the commit, notes).

**Julian.** e12030940367d1 (`bigalloc`, quotas, `mmp`): **"Write them too (more work in lane E)"**.

**For E2.** Work in `.worktrees/y4-e` and `atlas-ext-y4e`. `Allocator::{alloc_blocks, free_blocks, alloc_inode, free_inode, goal_of, commit}`; every change goes through a `Txn`, and a failed step means dropping it. `alloc_blocks` returns whole clusters, `free_blocks` takes whole clusters only, `metadata: true` revokes. The caller writes the inode itself (a taken slot may hold zeros or an old deleted inode). F1's testkit and write interface are on `dev`.

**Open.**
- unverified: with `bigalloc` a file maps blocks inside clusters: E2 must give a file's blocks their place within a cluster, count a cluster once, and free it only when no block of it is still mapped (E3 the same for folder blocks) -> E2
- missing: crash cuts: `commit` writes home without a journal; E4 puts the journal in front and runs F1's `run_crash_cuts` over it -> E4
- missing: writing volumes with internal or project quotas (Julian e12030940367d1 "Write them too"): usage charged in the quota inodes inside each transaction; `write::refusal` refuses them until then -> E5
- missing: writing `mmp` volumes (Julian e12030940367d1): sequence check and wait at open, updates while writable, clean at close; refused until then -> E5
- unverified: 1 KiB-block volumes of 1 GiB made by `mke2fs` 1.47.4 have a 1 MiB orphan file this WSL kernel refuses to mount; E5's kernel checks need `-E orphan_file_size=256k`, smaller images or Kali's kernel -> E5
- unverified: allocator never run on `meta_bg` with `s_first_meta_bg` above 0 (resized volumes) or on block sizes other than 1 and 4 KiB (an uninitialised group that does not add up is refused, not guessed) -> E5

## E2: inodes, extent trees, block maps, inline data (2026-12-03, in progress)

**Plan** (advisor moment 1 done). In `atlas-ext` `src/write/`: `inode.rs` (raw inode slot kept byte for byte, checksum), `extent.rs` (load the whole tree, edit the run list, repack into the existing node blocks, minimal depth), `blockmap.rs` (ext2/3 pointers edited per block through the `Txn`), `file.rs` (map/unmap a range, write data in place, truncate, inline data and its in-inode attribute), clusters: one logical cluster maps to one physical cluster with `pblk % ratio == lblk % ratio`. Measured by the crashed first session (`X:\disk-atlas-testing\y4-e\e2\measure.log`): a new empty file is extent-based, the first write of up to 128 bytes makes it inline (`system.data`, hash 0), a file shrunk to 5 bytes stays inline, a kernel-written bigalloc file has `i_blocks` counting each cluster once, a mapping whose in-cluster offset differs from the logical one is "violates cluster allocation rules" (e2fsck).
