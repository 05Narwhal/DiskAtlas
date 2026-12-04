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

## E2: inodes, extent trees, block maps, inline data (2026-12-03)

The first session of E2 ended without a hand-off after measuring only (its `measure.sh` and `measure.log` in `X:\disk-atlas-testing\y4-e\e2\` are used); nothing else of it survived, so E2 was built here from the reading.

**Built** (in `atlas-ext`, `main` at `3d5cec2`; crate-private, no app code changed). `src/write/inode.rs`: the raw inode slot kept byte for byte, checksum, times (1901..2446), `i_version`, size (large_file), sectors. `extent.rs`: the whole tree loaded and checked into a run list, edited (map a range, unmap, convert unwritten), stored as the shallowest packed tree reusing its node blocks; `bigalloc` clusters (one logical cluster, one physical, same place in it; taken with the first block, given back with the last). `blockmap.rs`: ext2/3 pointers, indirect blocks taken and given back. `ibody.rs`: the in-inode attribute area (E5 reuses it for xattrs). `file.rs`: `File` = inode + map: `write_at`, `truncate`, `punch`, `read`, `finish`; inline data (first write of a new empty file goes inline when it fits, grows out to extents), sparse holes, `large_file` set on the first 2 GiB file, a file's data written straight to the volume. Probe functions `file_ops`, `deep_file`, `huge_file`, `fuzz_files` (test-util), example `file_probe`, fuzz target `file`, fixtures `ind`, `k4`, `inl`.

**Verified.** Crate: 38 tests (9 new in `file_tests.rs`: model runs on 6 volumes, the byte-for-byte inode store, times, damaged extent node / block map / attribute area refused), clippy clean with all features and plain, fmt. App: `cargo check --workspace --all-targets`, `disk-atlas-lib` clippy clean. Outside (details and measurements: `design/y4-writers.md` "Changes during build", E2): 10 populated images (ext4 1/4 KiB, no checksums, 128-byte inodes, inline, ext2, ext3, bigalloc 64/16/8 KiB clusters) × 5 seeds of random write / truncate / punch / rebuild-in-a-new-inode: `e2fsck -fn` clean and every file equal to the model by `debugfs` (the kernel too, read-only, on the first seed); trees of 5 to 1500 pieces (depth 3) built and shrunk: clean; a 3 GiB file on ext2 (triple indirect), ext4 and bigalloc: clean, `large_file` set where missing; fallocate'd (unwritten) extents converted on 3 images: clean. Fuzz: the new `file` target (writes, truncations, punches and new files on mutated volumes of 9 seeds), 601 s, 71 801 runs, no finding (run before the last guards, see Advisor). **No crash cuts**: there is no journal until E4, so a cut inside `commit` leaves bitmaps, counts and trees disagreeing exactly as E1 said.

**Advisor.** Moment 1 (check what the crash left; commit each piece; repack is acceptable; stored-back-identical inode test; `large_file`; cache hazard of data written around the cache; test without E3 by rebuilding linked inodes); moment 3 before the final commit: four fixes made and tested (extents, tree nodes and block pointers never accepted on the volume's own blocks; `File::open` only for regular files, `open_folder` for folders, never reserved or unlinked inodes; a bounded search for the allocation goal, no walk from block 0; the folder size follows `largedir` as the reader does); the outside checks were re-run after them (seed 8 on all 10 images, deep trees, 3 GiB files, the kernel read every file of 13 images and the six deep ones equal, no `Optimize` or `could be` hints in the `e2fsck` logs); the fuzz target was not re-run after them.

**For E3.** `File`/`ExtentMap` give folders their blocks too: a folder is an inode with `File::open` + `write_at` of whole blocks (E3 writes entries with checksum tails itself), `map_range` with `bigalloc` already places blocks in clusters. `WInode::fresh` + `File::create` makes a new file inode; for a folder E3 sets mode, links 2 and the `EXTENTS` flag itself (or inline for small folders: `ibody` serializer, flag `INLINE_DATA`). `Ctx { vol, alloc, txn }` is the handle every step takes; data goes to the target directly, metadata through the `Txn`. Tests run on `file_tests.rs`' `Bed` and the scripts in `X:\disk-atlas-testing\y4-e\e2\` (`run.sh seed rounds [images]`, `deep.sh`, `kern.sh` as root; `make.sh` makes the images).

**Open.**
- unverified: with `bigalloc` a folder's blocks sit inside clusters like a file's: E3 builds folders on `File::open_folder` (the same `ExtentMap`, which is verified for files by `e2fsck` on 3 bigalloc images) and must check them with `e2fsck` on bigalloc images (carried from E1, now for folder blocks only) -> E3
- missing: crash cuts: `commit` writes home without a journal; E4 puts the journal in front and runs F1's `run_crash_cuts` over it -> E4
- unverified: file data is written to the volume before the metadata transaction and nothing is flushed until after the metadata; ordered mode needs a data flush before the journal's commit block -> E4
- unverified: one `write_at` is one transaction; a large copy must be split into several so each fits the journal -> E4
- missing: general xattrs (`user.*`, ACLs): `ibody.rs` serialises the in-inode area (kept entries, `system.data`), the external block is not written -> E5
- unverified: `extra_isize` of new inodes is 32 (or the inode's room), not the superblock's wanted and minimum values; a volume with other values was not measured -> E5
- unverified: two files naming the same block are not detected when a tree is loaded; the check belongs in `check()` -> E5
- unverified: a new empty file whose first write starts beyond byte 60 goes straight to extents; the kernel's choice was not measured -> E5
- unverified: a cluster that holds both a node and data blocks of one `bigalloc` file (the kernel may share) is kept when a node is released, not otherwise reasoned about -> E5
- unverified: kernel-written `bigalloc` files with unwritten extents were converted on one image only (`e4bigfa`) -> E5
- unverified: casefold folders checked only against an e2fsprogs-built image (`mke2fs -d`, `debugfs`, `e2fsck -fyD`), never a kernel's: the WSL kernel has no `CONFIG_UNICODE`; use Kali's stock kernel in QEMU as lane X does -> E3
- unverified: `Ext::orphans()` (superblock chain and orphan file) never run on a volume with a real orphan -> E5
- unverified: attribute values in their own inodes, `largedir`, `mmp` and block sizes other than 1 and 4 KiB are accepted at mount, never exercised on a real image -> E5
- unverified: ext in the running app (listing, disk-strip shading, selection marks, the inode-number node ids) not looked at -> E5
- unverified: the app's `fuzz/ext_mount` target not rebuilt or run since the switch to `atlas-ext` -> E5
- missing: writing volumes with internal or project quotas (Julian e12030940367d1 "Write them too"): usage charged in the quota inodes inside each transaction; `write::refusal` refuses them until then -> E5
- missing: writing `mmp` volumes (Julian e12030940367d1): sequence check and wait at open, updates while writable, clean at close; refused until then -> E5
- unverified: 1 KiB-block volumes of 1 GiB made by `mke2fs` 1.47.4 have a 1 MiB orphan file this WSL kernel refuses to mount; E5's kernel checks need `-E orphan_file_size=256k`, smaller images or Kali's kernel -> E5
- unverified: the allocator never run on `meta_bg` with `s_first_meta_bg` above 0 (resized volumes) or on block sizes other than 1 and 4 KiB (an uninitialised group that does not add up is refused, not guessed) -> E5
- unverified: Julian's relicensing request relayed during E0 ("change high-value atlas-* packages like NTFS and APFS ... into the same GPL or later licence"): before editing, Z lists the existing atlas-* crates it proposes to relicense and gets Julian's OK on that list through ask.ps1, before Publish; already published MIT/Apache versions stay under their licence -> Z

## E3: directories (2026-12-03)

The first session of E3 ended at the usage limit and wrote "nothing built", but it had already committed folders, a probe and a fuzz target to `atlas-ext-y4e` (`bf718c5`, `db9ef49`, `f28debb`) and run its fuzz for 601 s. This session found them by `git log` in the sibling worktree, kept all of it, ran every outside check again and wrote the notes. The crate's `main` is at `2717659`.

**Built** (in `atlas-ext`, crate-private until E5; no app code changed). `src/write/dir.rs`: `Folder` over `File::open_folder`: `open`, `check`, `find`, `entries`, `parent`, `set_parent`, `insert`, `remove`, `make_folder`, `add_subfolder`, `drop_subfolder`, `finish`. Linear, inline (in the inode, leaving it when full), linear to hashed, leaf split in hash order, a full index pushing entries down a level, "folder full" at the deepest level, removal merging into the previous entry, checksum tails and index checksums, the `filetype` byte (none on `^filetype`), casefold (folded hash and comparison, refusal of a second name that folds equal, new subfolders inherit the flag), link counts. Folder blocks are staged whole in the `Txn` and read through it; the shape is checked before the first change and refused rather than repaired. `dir_probe.rs` + `examples/dir_probe.rs` (feature `test-util`), fuzz target `dir`, 9 unit tests in `dir_tests.rs`, fixtures `nft` and `cf`. README paragraph on how it was checked.

**Verified.** Crate: 49 tests, clippy clean with all features and plain, fmt. App: `cargo check --workspace --all-targets`. Outside (details and measurements: `design/y4-writers.md` "Changes during build", E3): 15 images (`mke2fs -d` + `e2fsck -fyD`; 1 KiB and 4 KiB, `^metadata_csum`, ext2, ext3, `inline_data`, `^filetype`, `bigalloc` 64 KiB and 8 KiB clusters, hashes `tea`, `legacy`, unsigned, casefold, `large_dir`, a full folder) × 3 seeds × 2500 operations: `e2fsck -fn` clean with no hints; the WSL kernel lists and stats every name, 0 wrong; the kernel then wrote into the folders of 9 images and `e2fsck` stayed clean; kernel-built htree folders changed by our writer: clean. **Casefold on a real kernel** (Kali 7.2.15 in QEMU, utf8-12.1.0): reads our folder, finds names in another case, refuses a duplicate that folds equal, writes into it; `e2fsck` clean after every step. `bigalloc` folders past one and several clusters: clean. Fuzz `dir`: 601 s, 79 269 runs, no finding. **No crash cuts**: no journal until E4.

**Advisor.** Moment 1 (the previous session): folder blocks are metadata (never `File::write_at`, staged whole with `txn.put`, never `txn.edit` on a fresh block); folder-block frees pass `metadata: true` (checked in the code: `File::truncate`/`punch` pass the folder flag to `ExtentMap::unmap_range`, and the block map frees with it); lookups and splits read through the transaction, never the home blocks; validate the whole shape before the first edit and refuse, never repair, never make holes; the htree plan above; casefold hash and compare on the folded name; kernel check of casefold in QEMU; test-only collision seam. Moment 3, before the final commit: (1) rebase on `dev` and keep both appended blocks of `y4-writers.md` (done, conflict in the notes only); (2) no Claude trailer in the previous session's three crate commits (checked: none); (3) the fuzz run was the `dir` target (checked in `fuzz.sh`), after the last code commit; (4) `max_depth` is 1 index level, 2 with `largedir`, so `dld` (2 levels) and `dfull` (full at 1 level) cover §5.4's depth rule: the Open item and the design note were reworded; (5) our own check ran on every change (`Folder::check` before every insert, remove and parent change); its report in F1's `CheckReport` is E5's (Open).

**For E4.** The journal goes in front of `commit`'s write-home step; folder operations are the new operation kinds for F1's `run_crash_cuts` (create folder, insert, remove, a hashed-folder split, a folder growth across clusters). The probe (`dir_probe`) already drives many operations on a volume: reuse its loop for the cuts. Scripts: `X:\disk-atlas-testing\y4-e\e3\` (`run.sh` WSL user; `kern.sh`, `qemu\rw.sh`, `kbuilt.sh`, `qemu\cf.sh` as root, `qemu\qemu-ext4.sh` is lane X's runner with the ext4 and unicode modules).

**Open.**
- missing: crash cuts: `commit` writes home without a journal; E4 puts the journal in front and runs F1's `run_crash_cuts` over file and folder operations -> E4
- unverified: file data is written before the metadata transaction and not flushed until after it; ordered mode needs a data flush before the journal's commit block -> E4
- unverified: one `write_at` is one transaction; a large copy must be split so each fits the journal; a hashed-folder split touches many blocks and must fit too -> E4
- missing: rename, link, unlink and rmdir as operations (folder pieces `insert`, `remove`, `set_parent`, `drop_subfolder` exist; the inode's link count, the orphan list and the freeing of the inode's blocks are E5's) -> E5
- missing: general xattrs (`user.*`, ACLs) -> E5
- unverified: `extra_isize` of new inodes is 32, not the superblock's wanted/minimum values -> E5
- unverified: two files naming the same block are not detected at tree load; belongs in `check()` -> E5
- unverified: a new empty file whose first write starts beyond byte 60 goes straight to extents; the kernel's choice not measured -> E5
- unverified: a cluster holding both a node and data blocks of one `bigalloc` file is kept when a node is released -> E5
- unverified: kernel-written `bigalloc` files with unwritten extents converted on one image only -> E5
- unverified: folders with 64 KiB blocks are refused; a folder at the `largedir` maximum (2 index levels) was filled to its limit on no image (`dld` has 2 levels and room left, `dfull` is full at 1 level without `largedir`), so the "folder index full" answer at that depth was never reached -> E5
- missing: our `check` over folders for F1's `CheckReport` (`write/verify.rs` covers allocation only; `Folder::check` guards every change and is the piece to call) -> E5
- unverified: `Ext::orphans()` never run on a volume with a real orphan -> E5
- unverified: attribute values in their own inodes, `mmp`, block sizes other than 1 and 4 KiB never exercised on a real image -> E5
- unverified: ext in the running app (listing, disk strip, selection marks, inode-number node ids) not looked at -> E5
- unverified: the app's `fuzz/ext_mount` target not rebuilt or run since the switch to `atlas-ext` -> E5
- missing: writing volumes with internal or project quotas (Julian e12030940367d1 "Write them too") -> E5
- missing: writing `mmp` volumes (same answer) -> E5
- unverified: 1 KiB-block 1 GiB volumes from `mke2fs` 1.47.4 have a 1 MiB orphan file the WSL kernel refuses; use `-E orphan_file_size=256k`, smaller images or Kali's kernel (QEMU runner above) -> E5
- unverified: allocator never run on `meta_bg` with `s_first_meta_bg` above 0 or on block sizes other than 1 and 4 KiB -> E5
- unverified: Julian's relicensing request (existing atlas-* crates with substantial read and write work to GPL-3.0-or-later): Z lists the crates and gets Julian's OK through ask.ps1 before Publish -> Z

## E4: the journal and the commit order (2026-12-04)

The first session of E4 ended without a hand-off but had written the whole journal writer, the session, the allocator split and 11 tests, uncommitted, in `atlas-ext-y4e`. This session kept all of it (committed as `e932e27`), ran it, and added what was missing: multi-group fixtures, hostile-journal tests, a journal fuzz target, a "nothing lost" check for volumes without a journal, a data-flush test, the kernel comparison, lint clean, notes. The crate's `main` is at `bab69ab`.

**Built** (in `atlas-ext`, crate-private until E5; no app code changed). `src/write/journal.rs`: the JBD2 writer (revoke blocks, descriptor blocks with v1/v2/v3 tags and 64-bit block numbers, escaping of blocks that start with the journal magic, the journal superblock and sequence, the commit block, checkpoint, empty again) and recovery (applies what the reader's replay shows, refuses a tag past the volume or inside the journal before the first write). `session.rs`: `Session::open` (recovers first), `run`, `commit`, `write_stream` (a long write in transactions that fit), `close`; `needs_recovery` (journal) or the clean bit (no journal) is down for the span of a session and a failed write leaves it. `txn.rs`/`alloc.rs`: `commit` split into `prepare`/`applied` so the journal sits in front of the write-home step; without a journal the allocation blocks are written first when space is taken and last when it is given back. Fixtures `j1 j3 j4k j8 p2 p4 p8`; fuzz target `journal`.

**Verified.** Crate: 67 tests pass (11 journal tests of the first session, 6 added), clippy clean with all features and with none (`--lib`), fmt. App: `cargo check --workspace --all-targets` clean against the crate's `main`. **Crash cuts**: every operation kind, three cut modes, journaled volumes (ext3, ext4 1 KiB and 4 KiB, 64-bit v3 journal, three groups) and plain ones (ext2, ext4): 6 836 images judged by `e2fsck` 1.47.4 (`check-summary.txt`): 0 bad; every journaled cut passes `-fn` after `journal_only` replay; 1 002 plain ones need `-fy` (leaks), all repaired, 0 with a block in use that the bitmap calls free. **Kernel** (WSL 6.18): 220 sampled cut images mounted read-write (replaying our log), every file read, `e2fsck` clean, 128 logs read by `debugfs logdump` without complaint; three kernel-made pending logs recovered by us equal the kernel's own replay (trees and `e2fsck`). **The torn superblock**: all failures of the first session's logs were a `TearSector` cut of the 1 KiB superblock rewrite (flag write); one-group volumes have no backup (150 images, listed), three-group volumes recover from the backup (82 images, all repaired); the kernel has the same exposure; kept and documented (README, design notes). **Fuzz** `journal`: 602 s, 69 390 runs, no finding (run before lint-only arithmetic edits). Details and measurements: `design/y4-writers.md` "Changes during build", E4.

**Advisor.** Moment 1 (after the reading): the torn-superblock cuts decide the release bar, measure on multi-group images before excusing; the logs on disk are not evidence, regenerate; add a journal fuzz target; hostile-input tests for the journal superblock, inode and tags; check a log the kernel wrote; close the carried items with evidence; no-journal volumes judged by repair plus a "nothing lost" manifest. All done. Moment 3 before the final commit: see below.

**For E5.** `Session` is the handle every operation uses: `Session::open(target)`, `run(|ctx, target| ...)` is one transaction (data goes to the target, metadata is staged), `commit(txn)` for a batch you built yourself (`nearly_full` says when to commit one before it grows past the journal), `write_stream` for file data of any size, `close()`. Operations stay one transaction each unless batched; a `too big` refusal (`is_too_big`) leaves the session intact. Folder and file steps are in `dir.rs`, `file.rs`; `dir_probe::{with, add_file, new_folder}` build folder operations in tests. Scripts: `X:/disk-atlas-testing/y4-e/e4/` (`check-cuts.sh`, `kern-cuts.sh`, `kern-recover.sh`, `fixtures.sh`, `fuzz.sh`); keep every cut image of a new operation with `ATLAS_EXT_CUT_DIR=<dir>` on the cut tests and judge with them. WSL: Windows `cargo test` runs the cut tests (about 7 minutes for the whole crate); WSL scripts are called from PowerShell (`wsl -d kali-linux bash /mnt/x/...`), Git Bash rewrites `/mnt` paths.

**Open.**
- unverified: recovery of a larger kernel-written log (many transactions, a wrapped log, revokes) was not made: the three pending-log fixtures hold a few transactions each; make one in WSL (`xfs_io -x -c shutdown` or a copy of a mounted loop file while writing) and compare with the kernel's own replay -> E5
- unverified: journals on `bigalloc` volumes, on 64 KiB blocks and on volumes whose journal inode has several extents were not exercised (the fixtures' journals are one extent) -> E5
- missing: the operations (create, rename, link, unlink, rmdir, xattrs, ACLs, `check()`, the app row) are E5's; `Session::nearly_full` is the batching hook and unused until then -> E5
- unverified: a writer is refused on a volume whose `needs_recovery` is set and that is not recoverable (external journal, fast commits, unknown features): the refusal text shown by the app is E5's -> E5
- unverified: single-volume decision on the torn superblock (one-group volumes have no backup): kept, documented; the kernel shares it -> Z (a line for the hand-check list, no action)
- missing: crash cuts for E5's new operation kinds (link, unlink, rmdir, xattr, symlink, `set_mode`/`set_owner`/`set_times`): add each to `operations()` in `journal_tests.rs` and run `check-cuts.sh` -> E5
- unverified: the `ext_write` fuzz target E5 adds must include the journal (`probe::fuzz_session` is the entry) and run 10 minutes in WSL -> E5
- missing: general xattrs (`user.*`, ACLs) -> E5
- unverified: `extra_isize` of new inodes is 32, not the superblock's wanted/minimum values -> E5
- unverified: two files naming the same block are not detected at tree load; belongs in `check()` -> E5
- unverified: a new empty file whose first write starts beyond byte 60 goes straight to extents; the kernel's choice not measured -> E5
- unverified: a cluster holding both a node and data blocks of one `bigalloc` file is kept when a node is released; kernel-written `bigalloc` files with unwritten extents converted on one image only -> E5
- unverified: folders with 64 KiB blocks are refused; a folder at the `largedir` maximum (2 index levels) filled to its limit on no image -> E5
- missing: our `check` over folders and journals for F1's `CheckReport` (`write/verify.rs` covers allocation only; `Folder::check` guards every change) -> E5
- unverified: `Ext::orphans()` never run on a volume with a real orphan -> E5
- unverified: attribute values in their own inodes, `mmp`, block sizes other than 1 and 4 KiB never exercised on a real image; allocator on `meta_bg` with `s_first_meta_bg` above 0 -> E5
- unverified: ext in the running app (listing, disk strip, selection marks, inode-number node ids) not looked at; the app's `fuzz/ext_mount` target not rebuilt since the switch to `atlas-ext` -> E5
- missing: writing volumes with internal or project quotas and `mmp` (Julian e12030940367d1 "Write them too") -> E5
- unverified: 1 KiB-block 1 GiB volumes from `mke2fs` 1.47.4 have a 1 MiB orphan file the WSL kernel refuses; use `-E orphan_file_size=256k`, smaller images or Kali's kernel (QEMU runner `X:/disk-atlas-testing/y4-e/e3/qemu/qemu-ext4.sh`) -> E5
- unverified: Julian's relicensing request (existing atlas-* crates with substantial read and write work to GPL-3.0-or-later): Z lists the crates and gets Julian's OK through ask.ps1 before Publish -> Z

```
NEXT: E5
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
