# Y3 lane N progress

## N0: measurements, `$Volume` / `$LogFile` / `hiberfil.sys` readers, the refusals

Built in `atlas-ntfs` (sibling worktree `Libraries/Rust/atlas-ntfs-y3n`, branch `y3-n-ntfs`, commit `8bf1d8e`; see the design's "Changes during build" for why a sibling worktree):

- `volinfo`: `$VOLUME_INFORMATION` version and flags, `Ntfs::volume_state()`.
- `node::Ctx::attributes(n)`: every attribute of a file, extension records included (resident value or joined stream). Used by the checks; N1 and S1 can use it for `$MFT:$BITMAP`, `$Secure`, `$Extend` files.
- `write::logfile::check`: the two restart pages (`RSTR` / `CHKD`, fixups, LFS 1.1 or 2.0, the newer restart area decides, clean flag or no client in use) and the all-`0xFF` reset form.
- `write::volume::preflight` / `Ntfs::check_writable()`: every refusal of design §3's volume table (version, the five flags, unclean log, `hiberfil.sys` `hibr`/`HIBR` in any case, `$MFTMirr`, backup boot sector, `$UpCase`, `$Bitmap` against the system files' clusters, `$MFT:$BITMAP` against records in use, short image, unusual layout, missing `$Secure` / `$Extend` / `$Reparse`). Reads only; `mount_writable` is N3.
- Tests: 53 passing in the crate (31 new): one per refusal, restart-page cases, hostile byte flips over records, boot sector, log and bitmap, `attributes` over an attribute list; clippy `-D warnings` and fmt clean. Ignored test `mkntfs_images_pass_the_preflight` (`Y3_N0_IMAGES`): a 4 KiB and a 1 KiB `mkntfs` image both pass.
- Measurements and what Windows must still settle: design "Changes during build" (N0 lines).

Advisor calls: (1) after the reading: sibling worktree for the crate, readers + refusals this session, Windows measurements carried to the units that use them; (2) before the merge: the mirror check compared up to 16 records and kept the update sequence number, which would refuse Windows volumes and our own later writes, so it now compares four records with the USN masked (commit `59f7a53`, a test for it), the MFT-bitmap probe reads 1 MiB pieces in order, and the Windows-volume risk is an `unverified` item.

**Not on `atlas-ntfs` main yet.** Lane S edits the `atlas-ntfs` main working tree directly (uncommitted `security.rs`, `attr.rs`, `node.rs`, `lib.rs`, `test_volume.rs`), so N0's commits stay on `y3-n-ntfs` in `Libraries/Rust/atlas-ntfs-y3n` until S commits there; then `git rebase main` in the sibling worktree (small additions in the same files) and `git -C atlas-ntfs merge --ff-only y3-n-ntfs`. Asked Julian as e1129144515370 (not blocking). N1 builds on `y3-n-ntfs`; nothing in the app uses N0's code yet, so nothing else is blocked.

**Open.**
- missing: fast-forward of `atlas-ntfs` `y3-n-ntfs` into its `main` (blocked by S's uncommitted work in main's tree, see above) -> N1
- unverified: the preflight on Windows-made volumes (F0's `-Make` VHDs, 4 KiB and 64 KiB clusters): `$Extend` children, a large `$SDS`, an attribute list on `$MFT`, Windows' mirror USNs; a false refusal there blocks N3 -> N3
- unverified: mount-time cost of the free-record probe on a big, old volume (rule 5) -> N3
- missing: the per-item restrictions of design §3 (EFS content, foreign reparse points, metadata files, case-sensitive folders) -> N3
- missing: Windows' log reset form, measured with Windows (provisional all `0xFF`) -> N3
- missing: Windows' unused-record form in a grown `$MFT` (§5.2) -> N1
- missing: `USN_RECORD` version on a Windows journal and the quota flag's place (§6.7, §6.9) -> N6
- missing: where the per-folder case-sensitivity flag is stored (§3) -> N3

## N1: clusters, runs, record encoder, MFT records and growth, attribute lists

Resumed after a session that ended without a hand-off: `write/record.rs` and `write/runs.rs` were built but uncommitted in the sibling worktree (`Libraries/Rust/atlas-ntfs-y3n`); they compiled and passed, and are now committed. The rest was built this session. All in `atlas-ntfs` on `y3-n-ntfs`, fast-forwarded into `atlas-ntfs` `main` (commit `7d9c135`; S's uncommitted files in main's tree were not touched, no file overlaps). N0's two carried items for N1 are closed: the fast-forward is done and the Windows unused-record form is measured (design "Changes during build").

- `write::runs`: the mapping-pairs encoder (signed deltas in the fewest bytes, sparse runs, `fit`, `from_vcn`), round trip against the reader's decoder for the reader's own example, sign and length edge cases and random lists.
- `write::record`: `Attr`/`Rec` encode and parse with fresh fixups, attribute order by `$UpCase`, resident-room rule, `$ATTRIBUTE_LIST` encode/parse, `place` (base plus extension records, list resident up to 1 KiB else clusters from the allocator, large non-resident attributes split over extents), `flatten`. Added this session: `Placement::pin_first_extent` (`$MFT`'s VCN 0 `$DATA` extent never leaves record 0), `Placement::reuse` and `Placed::freed` (a file's own extension records are reused with their sequence numbers), fresh ids for pieces that share a record.
- `write::alloc`: `Bits` (lazy 64 KiB pieces, dirty pieces, word scans, padding bits kept) and `ClusterMap` (next-fit, one run first then the largest runs, 4,096-run cap, `NoSpace` before any bit is set, MFT zone, protected ranges, withheld frees, savepoints). Rule 5: 17.7 ms for an allocation that must find the only hole of a full 32 MiB bitmap (release build).
- `write::mft`: `RecordMap` (records from 24 up, sequence number + 1 when handed out, slots 16 to 23 judged by bitmap and header, withheld frees, savepoints, counts only `records` bits of a longer bitmap) and `grow` (64 records: clusters from the zone, resident bitmap to non-resident, bitmap bits cleared for the new records, record 0 laid out again with extension records in 16 to 23, a guard that every extension record lies inside the VCN 0 extent).
- Tests: 117 in the crate (45 new in `write::`): placement exactly full and one byte past, a placed file with a list read back by the **reader** (`attributes`), the record-0 case (synthetic: `$DATA` splits; mounted: two streams overflow into slot 16 and the reader finds them through the bootstrap extent after growth), a placement that fails after taking records rolled back, the allocator over full, one-cluster-hole and fragmented bitmaps and the run cap, a withheld free not reused, hostile bit flips and cuts of a record, a Windows-shaped bitmap (4104 bytes for 28 records). Clippy `-D warnings` and fmt clean. **The fuzz crate does not build on Windows (libfuzzer), so it was not run**; the `ntfs_write` target is N6.
- Not written by N1 and so not checked outside our reader: no image is produced, so no `ntfsfix`, no chkdsk. The first images come with N3.

Advisor calls: (1) after reading: alloc local until F1, pin `$MFT`'s first extent, reuse of extension records, savepoints, withheld frees (a freed cluster is not reusable before its free commits), measure Windows' unused records; (2) before the merge: the record bitmap counted `bytes × 8` bits, which breaks growth on Windows' 4 KiB layout (4104 bytes for 256 records) so it counts `records` now and clears the new bits; the extension-slot test asserted nothing so it now mounts; the guard for slots outside the VCN 0 extent; later extents of the pinned attribute get their own ids; the big-list test parsed nothing.

**Open.**
- missing: `write::alloc`'s `Bits` moves onto F1's `atlas-fs-core` `alloc::Bitmap`, or stays with a stated reason (design deviation line) -> N3
- unverified: records, attribute lists and a grown `$MFT` are checked by our reader only; no image written yet, so no `ntfsfix` or chkdsk run -> N3
- unverified: mount-time cost of the free-record probe on a big, old volume (rule 5), carried from N0 -> N3
## N2: the index B+ tree writer, four collations

Built in `atlas-ntfs` (`write::index`, `write::index_tests`; commits `fed6f0f`, `9a3269b` on `y3-n-ntfs`, fast-forwarded into `atlas-ntfs` `main`; `cargo check --workspace` in Disk Atlas passes against it). Details and measurements: design "Changes during build" (N2 lines).

- `IndexWriter`: insert (`Added` / `Exists` / `FoldCollision`), replace, remove (predecessor replacement, emptied leaves freed with their separator reinserted, a delete that overflows a node splits it or pushes the root down, the root takes a single small block back), get, `find_folded`, entries, `check` (order, every interior entry has a sub-node, one leaf depth, block bits against reachable blocks), `finish` (blocks children first, fresh fixups, root, index bitmap, `blocks_total`, freed VCNs withheld until `finish`). `$I30` (fold by `$UpCase`, then units), `$SII` (u32), `$SDH` (hash, id), `$R`/`$O` (32-bit words). Reader refactor in `index.rs`: `check_block`, `parse_root` (no second parser).
- Tests (22 new, 181 in the crate, clippy `-D warnings` and fmt clean): collation order incl. the `$R` word-order trap, fold collisions, POSIX `a`/`A`, a random model test against a `BTreeMap` in four block / VCN-unit shapes with `check()` after every batch and a reopen from the bytes, the rare delete paths counted (predecessor 563 times, emptied-with-predecessor 61, delete overflow reached), grow-then-drain collapse to a small index with every bit freed, view indexes read back by the reader's `lookup_view`, fixups / flags / sequence numbers, hostile blocks (400 rounds of bit flips, cuts, a sub-node outside the allocation, a live block free in the bitmap, a torn stride, a wrong VCN, a node that mixes leaf and interior entries).
- Measured on Windows (ignored test, six F0 VHDs, read only): all `$I30`, `$SDH`, `$SII` indexes re-encode byte for byte (padding after a name key aside); Windows starts 4 KiB blocks' entries at 0x58 and the writer does too.
- Rule 5: 200,000 sorted inserts 267 ms, finish 37 ms, 100,000 removes 179 ms (release).

Advisor calls: (1) after the reading: a model-based test with counters for the rare paths, collations by 32-bit words, the interior-entry invariant (emptied blocks reinsert their separator), the seam with N3, the validation shared with the reader; (2) before the commit: the fold-only order I had introduced broke POSIX `a`/`A` folders (false "not in order" from `check`, a delete of the wrong name), so the order is fold then units again, exact operations are exact, `find_folded` is new, with a regression test; the other notes went into the design.

**Open.**
- unverified: trees deeper than the root plus one block have been read by no outside checker (`ntfsfix`, chkdsk): interior blocks with flag 0x01, our 0x58 blocks, half-full shapes and the collapse; every measured Windows index has at most one leaf block. This is the fill test of design §12 against chkdsk -> N3 (its first image with a multi-level folder goes into the queue)
- missing: the commit order of an index change: new blocks before the record that holds the root (the reverse of §4.3 step 3 read literally; design N2 note) -> N3
- unverified: the layout of `$R` / `$O` entries without data, and the reader's `lookup_view` rejecting a data offset of 0 -> N4
- missing: carried from N1, unchanged: `write::alloc`'s `Bits` moves onto F1's `alloc::Bitmap` or stays with a stated reason -> N3
- unverified: carried from N1: records, attribute lists and a grown `$MFT` are checked by our reader only (no image written yet) -> N3
- unverified: carried from N0 and N1: mount-time cost of the free-record probe on a big, old volume (rule 5) -> N3
