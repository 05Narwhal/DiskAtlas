# Y5 lane W progress

## A1 gap list for lane W (generated from the capability descriptions, 2026-12-15)

**Tier 3 missing feature or limit**

- Core Storage, read side, MultiDevice: not supported (Fusion Drive (lane W))

## W1: Fusion Drive (2026-12-18)

**Done and committed** (both crate repos under `Libraries\Rust`, sibling worktrees on branch `y5-w`):

- `atlas-corestorage-y5w` @ `595a449`: `open_group(members)`, `open_group_with_limits`, `mount_group`; `CoreStorage::headers/group_members/is_group`. Members in any order, matched by the volume group descriptor's `lvg.physicalVolumes` list (header 0x0011 data offsets 160/164, plist at the descriptor). Each member has its own key and UUID for the metadata it holds; the segment's PV index counts in the list; missing member = that volume `Unsupported` ("a physical volume of this group is missing ... Fusion"), the others open; metadata found on the other member's copy when the primary's disk is missing. A group is read only (`open_writable` volumes refuse with `ReadOnly`; `LogicalVolume::plan` refuses `pv != 0`). New `testkit::build_group`, `group_tests.rs` (8 tests), fuzz target `open_group` (+ `group_seeds`). **The real FileVault 2 sample confirms the list offsets** (`group_members() == [header UUID]`), and both real-sample tests still pass. Capabilities: MultiDevice read = generated images (no oracle); write = not supported. README, CHANGELOG, lib docs updated. fmt, clippy (all features and `--lib` no features), `cargo test` all green.
- `atlas-apfs-y5w` @ `bda3fb4`: `mount_fusion`, `mount_fusion_with(FusionOptions { allow_unflushed_cache })`; new `src/fusion.rs` (tier-2 marker `0x4000000000000000 >> log2(bs)`, middle tree read into an overlay of DIRTY|TENANT runs, write-back cache state check, `main_hint` from the Fusion UUID's top bit at either end), `Blocks::{with_tier2, contains, read_bytes}`, `Container::open_fusion` (tries the hinted order, then the other: the order that gives a verifying checkpoint wins), file content reads go through `Blocks::read_bytes` so extents on the second device and cached runs read right; a tier-2 read before the overlay is installed is refused. Opening one device says "the other device of the Fusion Drive is missing"; the writer still refuses (`write_check` -> ReadOnly/Unsupported). New `fusion_testkit.rs` (`make_fusion`), `fusion_tests.rs` (8 tests: both device orders, both UUID-bit ends, keys with and without the marker, flags 0/1/2/3, wrong pairs, pending cache refused/allowed, hostile tree, cut device, byte-flip sweep), fuzz target `apfs_fusion` (`fuzzing::fusion`, seeds in `fuzz_seeds.rs`). Capabilities: MultiDevice read = generated images. fmt, clippy (both ways), `cargo test --lib fusion` green (8/8). **The full `cargo test` of atlas-apfs was started and not seen to finish** (memory limit `CARGO_BUILD_JOBS=2`, `--test-threads=2`): re-run it first.

**Finished (session 3, 2026-12-18), W1 is done:**

- The full `atlas-apfs` suite passes (190 passed, 43 ignored). Commit-time advisor call made.
- Found and fixed in `atlas-apfs` @ `e15d33f`: the hard drive of a Fusion Drive opened alone said "corrupt superblock" (the descriptor-area check ran before the Fusion check). Both halves now say the other device is missing, and the test pins `write_check`'s refusal for both.
- The write-path change in both crates is refusal only. `write_tests.rs` changed only for the new `pv` field and `members` list, so single-disk writes are unchanged; Y4's release bar (outside checker, writer fuzzing) does not apply.
- Both crates' `main` fast-forwarded: `atlas-corestorage` @ `595a449`, `atlas-apfs` @ `e15d33f` (before N3, by the manager's decision e1218131358965: N3 rebases onto it).
- `docs/capabilities.md` regenerated after a rebase on `dev`. It also carries the NTFS Encryption row (N2b) and the exFAT rows (M2) from those crates' committed `main`; a conflict there is settled by regenerating.
- The old question e1218125906310 (a permission prompt of the earlier session) no longer applies.
- Nothing else found wrong in existing code; the old test that expected "several physical volumes" now expects "another physical volume" (the message changed).

NEXT: W2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

**Open.**
- unverified: no real Fusion Drive and no Mac oracle: every Fusion cell is *generated images*, built from Apple's *Apple File System Reference* (2020-06-22) and the FVDE specification; a real Fusion disk (a later hand-check) must confirm all items below -> hand-check
- unverified: which byte holds the "highest bit" of `nx_fusion_uuid` (both ends accepted, the verifying checkpoint decides) -> hand-check
- unverified: `fmv_length` is read as a count of blocks (the reference gives no unit) and `fmv_lba` and the key as block numbers (the key with or without the marker); entries with neither DIRTY nor TENANT are ignored (a clean cached copy equals the hard drive) -> hand-check
- unverified: the write-back cache state: "nothing pending" is `fwp_stableHeadOffset == fwp_stableTailOffset` (bytes 56 and 64 of `fusion_wbc_phys_t`); a cache that differs, or whose object the checkpoint does not map, is refused. It may refuse clean real drives; `FusionOptions::allow_unflushed_cache` reads anyway (stale blocks possible). The WBC list entries (`fwle_*`) are not read -> hand-check
- unverified: Core Storage Fusion: the order of `lvg.physicalVolumes` is the physical volume index order (the spec says "0 is the first physical volume"); each member's metadata is encrypted with its own header key and UUID; per-member entries in the `0x0405` table and the `check_areas` cross-check are skipped for groups -> hand-check
- missing: an encrypted Fusion boot volume (the `0x0505` extent table) is still refused (needs a published sample; none exists) -> W4
- missing: the app does not open a Fusion Drive yet: `crates/lib` `fs/`, `io/`, the sidebar and disk view must group the two disks (APFS by `nx_fusion_uuid`'s low 127 bits, Core Storage by the group UUID in the header) and call `mount_fusion` / `mount_group`, and show a missing disk as degraded. This is the layer stack in the open path, owned by V (V1 is committed on `y5-v-layers`, not on `dev` yet on 2026-12-18; wire it after V1 is on `dev`) -> W4
- missing: a test that a two-device APFS pair is refused by the explorer's write path in the app (the crate refuses; the app has no path to it yet) -> W4
- unverified: 10 minutes of the new fuzz targets (`open_group` in atlas-corestorage, `apfs_fusion` in atlas-apfs): cargo-fuzz needs Linux or macOS nightly; run both in WSL -> W4

## W2: Windows Dynamic Disks, part 1 (2026-12-18)

**Done and committed.** New crate `Libraries\Rust\atlas-ldm` (own repo, branch `main`, `c0cbdee`; MIT OR Apache-2.0, depends on atlas-fs-core only): `probe`, `assemble`, `assemble_writable` (simple, spanned, striped, mirrored; RAID-5 volumes are listed with a reason), `src/{label,vmdb,group,mapped,testing,capabilities,bytes}.rs`, `tests/{ldm,capabilities,windows_images}.rs`. Tests, clippy (all features and `--lib`) and fmt pass. The write capability cell says *not supported*. Licence table row added here (`df28d58f`).

**Measured, do not repeat these.**
- Windows 11 Pro 26300 refuses `convert dynamic` on any VHD/VHDX (VDS dynamic provider, `C00000BB`), 128 MiB to 20 GB, MBR and GPT. An attached dynamic VHD shows as *Invalid* in diskpart and `Get-Disk` does not list it, so `vhd-only`'s `Assert-TestDisk` cannot see it: no script here attaches or imports one.
- Windows-made images: the libldm project's `test/data/ldm-data.tar.xz` (Server 2003 R2 and 2008 R2; simple, spanned, striped, mirrored, RAID-5), in `X:\disk-atlas-testing\y5-w\libldm-data\img` (GPL repository's data: never commit it or make fuzz seeds of it; no libldm source was opened).
- All images of one release are one disk group (10 and 9 disks). Both assemble Complete with every non-RAID-5 volume starting with an NTFS boot sector; 2008 R2 mixes MBR and GPT disks. Run: `DISK_ATLAS_LDM_IMAGES=<img> cargo test --test windows_images -- --ignored --nocapture`.
- GPT dynamic disks keep `PRIVHEAD` in the last sector of the LDM metadata partition (LBA 2081 there); MBR ones at sector 6, the database at the disk's end. The binary disk GUID of record revision 4 has the byte order of the string in `PRIVHEAD`.

**Next session, in order** (advisor's plan of 13:55):
1. Independent reader: `ldmtool` in WSL Kali on read-only loop copies of the images (`ldmtool create all`, `sha256sum` each `/dev/mapper` device; if device-mapper is missing, compare `ldmtool show` extents and chunk sizes). Pin the agreeing hashes in `windows_images.rs`; the read cells then become *generated images* with that test as proof. Running the tool is allowed; its source is not to be read.
2. RAID-5 read: find the parity rotation from the images (rows XOR to zero across the three columns; the rotation whose hash matches ldmtool, else whose NTFS holds up), degraded case by dropping one image. Both releases have a RAID-5 set.
3. chkdsk: dump each assembled volume into a basic MBR VHD (one 0x07 partition at 1 MiB, `tools/y4/make-ref.ps1` has a fixed-VHD writer), read-only chkdsk through a script in `X:\disk-atlas-testing\y5-w\` with `Assert-TestDisk`.
4. Fuzz target (seeds from `testing.rs`), 10 minutes in WSL.
5. Write-through. **Julian, e1218135613e1e: write simple, spanned and striped; mirrored stays read only.** First make `assemble_writable` refuse mirrored volumes (the code at `c0cbdee` still gives them a target; `tests/ldm.rs` writes to one and cuts a mirror write, so those tests change with it). Then atlas-ntfs writes onto copies, ldmtool and chkdsk check them, a byte check shows only volume data changed, `testkit` crash cuts; commit-time advisor call first.

NEXT: W2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

**Open.**
- missing: RAID-5 volumes are listed and refused; W2's spec reads them -> W2
- missing: no independent reader has confirmed the volume bytes; hashes are printed, not asserted; read cells stay *partial* -> W2
- missing: read-only chkdsk of each assembled volume -> W2
- missing: write-through of simple, spanned and striped volumes has no outside check; its cell stays *not supported*; mirrored volumes still get a write target in the code -> W2
- missing: writing mirrored volumes is dropped from Y5 -> Julian e1218135613e1e
- missing: fuzz target for the LDM parser and its 10 minute run -> W2
- missing: the app does not open dynamic disks, and `docs/capabilities.md` has no LDM row: layer probe in the open path once V1 is on `dev` -> W4
- unverified: every image has a clean database: the transaction log and in-between record states are read from the documentation only -> hand-check
- unverified: sector sizes other than 512 are refused; no image to measure -> hand-check
- unverified: no dynamic disk made by Windows 10 or 11 has been read (the images are Server 2003 R2 and 2008 R2) -> hand-check
## W2: Windows Dynamic Disks, part 2 (2026-12-18, PAUSED by Julian's message)

**Done and committed** in `Libraries\Rust\atlas-ldm` (`main`, `4a274c7` and `26cfa98`, both found/finished after a crashed session; fmt, clippy all features and `--lib`, tests pass):
- RAID-5 read, whole and with one disk gone (parity rebuilt; refused when the volume is not marked healthy or two columns are missing); `Volume::degraded`.
- Mirrored volumes are refused for writing (Julian e1218135613e1e); RAID-5 too. Only simple, spanned and striped get a target.
- Independent reader done: `ldmtool` 0.2.5 hashes (SHA-256 of every volume of both Windows releases, 6 + 5 volumes, RAID-5 included) are pinned in `tests/windows_images.rs` and asserted; the ignored test passes (160 s). Read cells are *real images* (`every_windows_made_set_reads`). The images are the libldm project's data, kept outside the repo.
- Fuzz target `fuzz/fuzz_targets/ldm_assemble.rs` (patch list over a valid group: probe, assemble, assemble_writable, writes; asserts no write reaches the metadata). It compiles natively; **not run yet**.

**Not done.** Chkdsk of the assembled volumes; the 10 minute fuzz run in WSL (Kali, nightly, cargo-fuzz 0.13.2 are present); write-through verification (atlas-ntfs writes onto copies, ldmtool/chkdsk check, crash cuts, commit-time advisor call), so the write cell stays *not supported*. The crate's `fuzz/seeds` are not written (the target builds its own base group, so none are needed). Not yet fast-forwarded anywhere: the crate repo has no `y5-w` worktree, work is on its `main`.

**Open.**
- missing: read-only chkdsk of each assembled volume (dump into a basic MBR VHD, `Assert-TestDisk`) -> W2
- missing: 10 minute run of `ldm_assemble` in WSL (`cargo +nightly fuzz run` from the crate, `--fuzz-dir fuzz`) -> W2
- missing: write-through of simple, spanned and striped volumes has no outside check; its cell stays *not supported* -> W2
- missing: the app does not open dynamic disks, and `docs/capabilities.md` has no LDM row -> W4
- unverified: clean database only; transaction log and in-between record states from documentation -> hand-check
- unverified: sector sizes other than 512 are refused; no image to measure -> hand-check
- unverified: no dynamic disk made by Windows 10 or 11 has been read -> hand-check

NEXT: W2
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## W2: Windows Dynamic Disks, part 3 (2026-12-19): done

**Committed** in `Libraries\Rust\atlas-ldm` (`main`, `3331d81`, `c2f1e92`).
- `tests/windows_write.rs` (ignored, needs the Windows-made images): `atlas-ntfs` writes each operation kind and a file of 60 % of the volume through all 7 writable volumes (simple, spanned, striped) of copies of the images; read back and `check` clean. Second test: each operation kind cut at every member-disk write on two volumes of each release: what is left is always a prefix of the volume's writes, and NTFS calls it crash-safe.
- Outside checks of what was written (scripts in `X:\disk-atlas-testing\y5-w\`: `ldm-write-check.sh`, `ldm-write-read.sh`, `ldm-base-queue.sh`): `ldmtool` maps the written disks; all 522,455 changed sectors lie inside the written volumes and every extent took writes; Linux `ntfs3` and the Windows NTFS driver (check-win) read every file with the right hash, removed names gone.
- `chkdsk` (read-only, admin jobs e1219172756a35 and e1219173641435; the queue grew from 7 to 18 images): the 7 written volumes and all 11 unwritten ones report the same single finding, "bad on-disk uppercase table" (these are Server 2003 R2 and 2008 R2 volumes seen by Windows 11), and nothing else. check-win therefore says FAILED for all 18.
- The cut images were judged by `atlas-ntfs` only, not by an outside checker: the prefix property means the layer makes no state a single disk could not be left in, and the writer's own cuts are Y4's.
- Write cell raised to *real images*; README and CHANGELOG say what is proven. New test-only dev-dependency: `atlas-ntfs` (MPL-2.0, path only, so publishing drops it).
- Fuzz (`ldm_assemble`, WSL, `X:\disk-atlas-testing\y5-w\fuzz-ldm.sh`): two 10 minute runs, both exit 0, no crash. The first (12,028 runs) never grew past 17-byte inputs (at most two patches); the second, with `-len_control=0`, ran 13,592 inputs of up to 1536 bytes (cov 1368, ft 2790).

NEXT: W3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

**Open.**
- missing: the app does not open dynamic disks, and `docs/capabilities.md` has no LDM row: layer probe in the open path once V1 is on `dev` -> W4
- missing: writing mirrored volumes is dropped from Y5 (RAID-5 is read only too) -> Julian e1218135613e1e
- unverified: every image has a clean database: the transaction log and in-between record states are read from the documentation only -> hand-check
- unverified: sector sizes other than 512 are refused; no image to measure -> hand-check
- unverified: no dynamic disk made by Windows 10 or 11 has been read; write-through has only been run on copies of the Server 2003 R2 and 2008 R2 images, never on a real disk -> hand-check

## W3: Storage Spaces, measured facts (2026-12-19; do not repeat these)

- This PC (Windows 11 26300, pool version 29) pools attached VHD and VHDX files. A pool holds its members' files open (`detach vdisk` fails silently): copy dynamic VHDs while attached (VHDX would leave a log), and remove the pool before detaching. Scripts and analysis tools in `X:\disk-atlas-testing\y5-w\spaces\` (`make-spaces.ps1 [-Set ...]`, `vhdx.py` (reads VHD), `dump.py`, `db.py`, `mapping.py`, `csum.py`). Data words written into a space: `(tag << 56) | (sector << 8) | word`.
- Member: GPT, MSR partition and a partition of type `e75caf8f-f680-4cee-afa3-b001e56efc2d`. At its start `SPACEDB ` (512 bytes: version u32 at 8, CRC-32 at 12 over the 512 bytes with the field zeroed, sequence u64 at 16, FILETIME u64 at 24, pool GUID at 32, disk GUID at 48; all big-endian, GUIDs in string order).
- At +0x1000 `SDBC    ` (512 bytes: CRC-32 at 12 as above, pool GUID at 16, database area u32 at 32 (0x7fff80), block size u32 at 36 (64), sequence u64 at 56 and 64, FILETIME at 72). Then 64-byte blocks from number 8: `SDBB`, u32 block number, u32 record id (first block's number, 0 = free), u16 part, u16 parts, 48 payload bytes. A record: u8 type, u8 version, u16 0, u32 length, data.
- Numbers in records: one length byte, then that many big-endian bytes (length 0 = 0). Strings: u16 count, UTF-16BE, NUL counted.
- Type 1 pool (v0x10): vint, vint, GUID, name, ..., u32 pool version, u8 log2 logical sector, u8 log2 physical sector, ..., u64 slab size (0x10000000).
- Type 2 disk (v8): vint id, vint, GUID (= SPACEDB disk GUID), ..., two strings, ..., vint size, vint usable capacity. Data area starts `partition length - usable capacity` into the partition (0x20000000 here).
- Type 3 space (v0x11): vint id, vint, GUID, name, description, u32, vint size, vint, u8, vint bytes per column, 6 bytes, u8 resiliency (2 mirror, 3 parity), vint redundancy, vint copies, vint (1), vint columns, u8 log2 interleave. Records without a name are internal (journal, the metadata space).
- Type 4 extent (v6): u8 0, vint, u8 0, u8 flags (0 data, 4 journal), vint slab count, vint space id, vint first slab of the column, vint column, vint copy, vint -1, vint disk id, vint physical slab. Byte = data area + slab * 256 MiB.
- Type 6 (v5): a journal space; not needed to read.
- Placement: mirror stripe `s` goes to column `s % columns`, row `s / columns`, every copy. Parity with 3 columns: one parity strip per row, rotating by one column per row.

## W3: `atlas-spaces`, part 1 (2026-12-19; handed over at an account limit)

**Done.**
- Feasibility, images and measurements (the block above). Pools in `X:\disk-atlas-testing\y5-w\spaces\<set>\snap-*\d<n>.vhd`: `mirror2` (4 KiB sectors), `mirror4` (2 columns x 2 copies), `parity3` (two 3-column spaces) are complete; `set.json` has Windows' SHA-256 of every filled space; `report-mirror-parity.txt` is their log. The last completed run reported `pools left: 0` and `files still attached: 0`.
- New crate `Libraries\Rust\atlas-spaces` (own repo, `main`, committed): probe, database, records, spaces (simple, two-way mirror, 3-column single parity, degraded reads), read only; `testing.rs` builder; `cargo test --features test-util` passes (5 tests and the capability table). Licence table row added. Disk guard used by the script: `Assert-TestDisk` on every member before pooling; a space (BusType Spaces) is not a VHD, so it is written only after the pool's members are checked to be exactly the set's VHD files.

**Next, in order.**
1. **The image test fails**: `DISK_ATLAS_SPACES_IMAGES=X:\disk-atlas-testing\y5-w\spaces cargo test --release --test windows_images -- --ignored --nocapture` gives "a Storage Spaces database that does not add up" from `assemble`. Find which check in `database.rs` / `records.rs` / `pool.rs` real records fail (the Python `db.py` in that folder reads them fine). Then the hashes decide: whether parity rotation restarts at each slab, and whether a journal or write-back cache holds newer data.
2. `simple3` (simple spaces, a removed and re-made space, fragmented extents): admin job e1219181921145 (`make-simple3.ps1`) was queued; read `report.txt`, confirm the resiliency byte 1 and "first slab" in extents, add its two spaces to `SPACES` in `tests/windows_images.rs` (a simple space is *Unavailable* without a disk: the test expects *Degraded*, adjust). `ask.ps1 -ScriptArgs` joins an array into one argument: use a wrapper script.
3. `hostile_pools_are_refused` takes 150 s in a debug build: flip fewer bytes or shrink the built disks.
4. Fuzz target `spaces_assemble` with seeds from `testing.rs` (10 minutes in WSL, `-len_control=0`); clippy `-D warnings` (all features and `--lib` no features); capability cells must match what the image test proves.

NEXT: W3
MODEL: sonnet   ADVISOR: opus   EFFORT: high

**Open.**
- missing: `atlas-spaces` does not read the Windows-made pools yet, so its *real images* cells are not true until step 1 passes -> W3
- missing: simple spaces not measured against Windows; fuzz target and run; clippy not run -> W3
- missing: thin provisioning, tiers, three-way mirror, dual parity and parity with more than three columns are refused, not measured -> Julian
- missing: the app does not open Storage Spaces pools; `docs/capabilities.md` still shows the planned row -> W4
- unverified: only pool version 29 made by Windows 11 26300 on virtual disks with 10 GB members; the data area offset (partition length minus the disk record's capacity) was seen at one disk size -> hand-check
- unverified: a space with data only in its write-back cache or journal may read stale -> hand-check

## W3: `atlas-spaces`, part 2 (2026-12-19)

**Done.**
- **The image test passes.** The two reader bugs were in the records, not in the checksums: in the pool record and the space record the field after the name is one number byte (0) and then a big-endian u32, not an empty string; the old reader skipped one byte too many and the builder in `testing.rs` had the same mistake, so the unit tests agreed with themselves. Both are fixed (`records.rs`, `testing.rs`).
- `every_windows_made_space_reads` (`DISK_ATLAS_SPACES_IMAGES=X:\disk-atlas-testing\y5-w\spaces cargo test --release --test windows_images -- --ignored`, 71 s) reads six spaces of four Windows-made pools and every SHA-256 equals the one Windows computed: `mirror-one` (2 disks, 4 KiB sectors), `mirror-stripe` (4 disks, 2 columns x 2 copies), `parity-one` and `parity-two` (3 disks, interleave 256 KiB and 64 KiB) and the simple spaces `bravo-two` (2 columns) and `charlie-three` (3 columns, made after `alpha-one` was removed, so fragmented extents). Each is read whole and with every single disk taken away: mirror and parity read *Degraded* with the same hash; a simple space is *Unavailable* (no source) when a disk of its columns is gone. So the parity rotation does not restart at a slab edge, mirror stripes go by `stripe % columns`, and the removed space does not show.
- `hostile_pools_are_refused` takes 15 s in a debug build (was 150 s): built disks have 5 slabs, fewer positions, no whole-disk copy of the source.
- Fuzz target `fuzz/fuzz_targets/spaces_assemble.rs` in the crate (patches on a shared valid three-space pool: partition table, both headers, records; optional re-seal of the checksums so a patch reaches the record parsers; up to three disks dropped; reads from every space). 10 minutes in WSL (`-len_control=0 -max_len=2048`): 24,044 runs, no crash, coverage 1205 and still growing; slow (about 40 runs a second, the PC was shared). Corpus and seeds in `X:\disk-atlas-testing\y5-w\fuzz\`.
- Gates: `cargo fmt`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo clippy --lib -- -D warnings` (no features), `cargo test --features test-util` (5 tests and the capability table) all clean. The capability cells (*real images* for read data and multi-device, *partial* for check) now match what the image test proves; the README table is generated from them.
- Commits are on `main` of `Libraries\Rust\atlas-spaces` (new crate, own repo; no sibling worktree was needed): `e74ff74` (records, image test, simple3, faster hostile test), `2afba70` (fuzz target), `3310820` (clippy), and the fuzz-overlay commit after it. Nothing pushed.

NEXT: W4
MODEL: sonnet   ADVISOR: opus   EFFORT: medium

**Open.**
- missing: thin provisioning, storage tiers, three-way mirror, dual parity and parity with more than three columns are refused, not measured -> Julian
- missing: the app does not open Storage Spaces pools (the open path and the layer probe wait for V1) and `docs/capabilities.md` / `crates/lib/src/fs/capabilities.rs` still show the planned row: add `atlas-spaces` as a dependency of the lib and its `CAPABILITIES` to the registry -> W4
- unverified: only pool version 29 made by Windows 11 26300 on virtual disks with 10 GB members; the data area offset (partition length minus the disk record's capacity) was seen at one disk size -> hand-check
- unverified: a space with data only in its write-back cache or journal may read stale (every hash here matched Windows' own, but the spaces were filled and flushed, then snapshot); a pool member older than the newest database is treated as absent, tested on built images only -> hand-check
- unverified: a pool on real (not virtual) disks, a pool with a disk added after spaces were made, and a space that was resized -> hand-check

## W3: `atlas-spaces`, part 3 (2026-12-19, Julian's "fix now" for the refused layouts)

**Done.**
- Measured on Windows 11 26300 with `make-spaces2.ps1` (admin jobs `run2-a`..`run2-d`, only VHDs under `X:\disk-atlas-testing\y5-w\spaces`, `Assert-TestDisk` on every member): `mirror3` (6 disks: 1 and 2 columns x 3 copies), `parity-wide` (5 disks: 4, 5 and 3 columns), `parity-dual` (7 disks, redundancy 2), `thin3` (a fixed, a thin simple and a thin mirror space) and `tier4` (SSD and HDD media types set on the VHDs, a simple and a mirror tiered space). Windows made all of them; images, `set.json` (Windows' SHA-256 of each space) and reports are in `spaces\<set>\`.
- **Now read, hash equal to Windows' own, whole and with every single disk away:** three-way mirror (also with every *pair* away), single parity with 4 and 5 columns (and 3 columns on 5 disks), dual parity with 7 columns (whole and with each single disk away; two disks away is refused as *Unavailable*, never misread), and tiered spaces (simple, mirror). `every_windows_made_space_reads` reads 15 spaces (the two thin ones are in `thin_spaces_are_refused_not_misread`); both tests take 363 s.
- Facts: the parity rotation is general: strip `j` of row `r` (data first, then P, then Q) stands in column `(j - r * parity columns) mod columns`; P is the XOR of the data strips, a lost data strip is the XOR of the rest including P, Q is left out. A tier is a type 6 record (v5) with a name and a parent space id, then a u32 and the byte start and length of the tier inside the space; its extents carry flag 4 and name the tier as their space, and `first` counts slabs of the whole space. A space record's provisioning byte is 2 for fixed and 1 for thin.
- **Refused with the reason:** a thin space (State::Unavailable "a thin-provisioned space ..."), checked by `thin_spaces_are_refused_not_misread` on the Windows images. Why it is not read: Windows gives a thin space one slab per column and keeps what is written after that in the write-back cache (journal) space of the space, even 150 s after the write (the `thin3` re-run with a settle); the extents alone would read zeros for data that exists. Its index is not measured.
- The second parity (Q) was probed (`q.py`, `q2.py`): the first 16 words (128 bytes) of **every 512-byte sector** of a Q strip are one constant word (`0x80010`, `0x10` ...), from word 16 on byte 0 of a word is its index plus 16 and the rest looks like the data words of the row; byte 0 and byte 7 of the five data strips agree word for word, so no per-byte linear code over the row's own bytes can give Q byte 7 = 0 and Q byte 0 = 0x10: Q mixes in something else (position, wider symbols or another row). It is not read.
- Builder, unit tests (8, 3 new: wider layouts incl. every pair of a three-way mirror, dual parity refusing two missing disks, tiered space), fuzz target (three-way mirror and a tiered space added to the seed pool; 7 minutes in WSL, 26,052 runs, no crash, coverage 1349; `X:\disk-atlas-testing\y5-w\fuzz-spaces.sh`), `cargo fmt`, clippy `--all-targets --all-features` and `--lib` (no features) clean, capability cells and README table updated. Commit `cf0c550` on `main` of `Libraries\Rust\atlas-spaces`. Nothing pushed.
- New unit **W5** (added with `ctl.ps1 -Do add-unit`, row in `y5-lanes.md`) for the thin spaces, the write-back cache and the second parity.

NEXT: W4
MODEL: sonnet   ADVISOR: opus   EFFORT: medium

**Open.**
- missing: thin-provisioned spaces are refused (their data after the first slab lives in the write-back cache, whose index is not measured) -> W5
- missing: the second parity of dual parity is not read, so a dual parity space that lost two disks is unavailable -> W5
- missing: the app does not open Storage Spaces pools (the open path and the layer probe wait for V1) and `docs/capabilities.md` / `crates/lib/src/fs/capabilities.rs` still show the planned row: add `atlas-spaces` as a dependency of the lib and its `CAPABILITIES` to the registry -> W4
- unverified: only pool version 29 made by Windows 11 26300 on virtual disks with 10 GB members; the data area offset (partition length minus the disk record's capacity) was seen at one disk size -> hand-check
- missing: data that is only in a space's write-back cache or journal is not read: the thin3 images show it is real (a thin space's later slabs were still in the journal 150 s after the write), so a fixed space whose newer data sits in its journal would read as Complete and serve stale bytes (every fixed space here matched Windows' own hash, but nothing proves the cache was empty) -> W5
- unverified: a pool member older than the newest database is treated as absent, tested on built images only -> hand-check
- unverified: a pool on real (not virtual) disks, a pool with a disk added after spaces were made, and a space that was resized -> hand-check
- unverified: other widths than those measured (single parity with 6 or more columns, dual parity with 8 or more, a three-way mirror with 3 or more columns), tiers that differ in columns or copies, and tiers on a pool with SSD tiers of more than one column are refused as "not measured", not tried -> hand-check

## W4: registry rows and the carried fuzz runs (2026-12-19)

**Done.**
- `atlas-ldm` and `atlas-spaces` are dependencies of `disk-atlas-lib` and their `CAPABILITIES` replace the planned rows (`7c5e6903`; `cargo test -p disk-atlas-lib --lib capabilities` 7 passed, fmt clean). A1's only gap for lane W (Core Storage MultiDevice) is closed by W1's crate row.
- Seed writers for the Fusion fuzz targets: `atlas-apfs` `d5d9995`, `atlas-corestorage` `b4605ef` (on each `main`). The unseeded 601 s runs (20:17 and 20:28, `fuzz-fusion.sh`) found nothing but stayed shallow (cov 109 and 62); seeded runs (`fuzz-fusion-seeded.sh`, 601 s each, no crash): `open_group` 94,536 runs, cov 1517, ft 3659; `apfs_fusion` 766,193 runs, cov 1669, ft 3337. The carried fuzz item is done.

**For the next session: the app's open path (not started).**
- `crates/lib/src/layer/mod.rs` has `LayerKind` `MdRaid` and `Lvm` only. Add LDM, Spaces and Core Storage Fusion there; the app side is `crates/app/src/state/sources/sets.rs` and `sources.rs` (`probe_whole`/`probe`, near lines 1242 and 1293).
- Shapes differ: `atlas_ldm::probe` + `assemble(members)` -> one `DiskGroup` with named volumes (like LVM); `atlas_spaces::probe` + `assemble(disks)` -> `Vec<Pool>` from all disks at once, each with spaces that are disks with their own partition maps; `atlas_corestorage::open_group(members)`; APFS Fusion is `atlas_apfs::mount_fusion(main, tier2)`, grouped by `nx_fusion_uuid`'s low 127 bits, and yields filesystems, not a block source.
- LDM write-through through the app is a write-path change (commit-time advisor call); read first.

**Open.**
- missing: the app does not open Fusion Drives (APFS pair, Core Storage group) -> W4
- missing: the app does not open Windows dynamic disks -> W4
- missing: the app does not open Storage Spaces pools -> W4
- missing: a test that a two-device APFS pair is refused by the app's write path (needs the open path; the crate already refuses) -> W4
- missing: an encrypted Fusion boot volume (`0x0505` extent table) is refused; no published sample exists -> hand-check

NEXT: W4
MODEL: sonnet   ADVISOR: opus   EFFORT: high

## W4: the app's open path (2026-12-20)

**Done.**
- `crates/lib/src/layer`: `LayerKind` and `Member` gain Ldm, Spaces, CoreStorage and ApfsFusion; `probe` takes an `Arc<dyn BlockSource>` and finds each; `assemble` builds the Dynamic Disk group, the pool's spaces (read only) and the Fusion containers (`atlas_corestorage::mount_group`, `atlas_apfs::mount_fusion`); `assemble_writable` takes LVM and Dynamic Disks. Fusion needs both devices; one alone is listed as degraded and unreadable.
- `crates/app/src/state/sources/sets.rs`: the sets list their volumes (Ldm, Spaces) or their containers' volumes (Fusion); `write_in` refuses Spaces and both Fusion kinds ("Disk Atlas cannot write to a Fusion Drive yet"), so a two-device APFS pair is refused by the write path (test `a_fusion_drive_lists_its_volumes_and_is_never_written`).
- Tests: lib `layer` 12 passed; app `sets` 24 passed; clippy `--all-features -D warnings` and `--lib` with no features clean; fmt clean; capability page regenerated (Fusion row now says the app opens it, read only).

**Open.**
- unverified: the open path was tested on generated and built images only; no real Fusion Drive or Windows dynamic disk was opened in the running app -> hand-check
- missing: an encrypted Fusion boot volume (`0x0505` extent table) is refused; no published sample exists -> hand-check

NEXT: none, lane W done
LANE-DONE

## W5: Storage Spaces: thin provisioning, the write-back cache, the second parity (2026-12-20 and 2026-12-23)

**Done** (`Libraries\Rust\atlas-spaces`, `main`: `5f6737a`, `15714fa`; nothing pushed). The session of 2026-12-20 ended without a hand-off; its uncommitted second parity was kept, and this session found it had never been run on the 9 and 10 column pool.
- **Thin spaces** read: a thin space has one slab per column at first, and what was written after lives in its write-back cache until Windows moves it. An extent's `first` counts slabs of the whole space (a column's k-th slab is `k * columns`).
- **Write-back cache** of every space read and put over the slabs (thin and fixed).
- **Second parity** of dual parity read, 7 to 10 columns, any two disks gone (not on 4 KiB sectors).
- The app needed no code: the layer test builder got the two new fields; `docs/capabilities.md` regenerated.

**Measured, do not repeat these.**
- Cache: an unnamed pool space owned by the space. At 0 a 96-byte header `SPCACHE\0`, the space's GUID (first three fields byte-swapped), then 4 KiB pages `SPSLOT\0\0` from 0x2000 to 0x402000, then the slots (one row of the space each). CRC-32 at 0x24 of header and page. Page: sequence u64 at 0x28, entry count u64 at 0x30, entries from 0x38: space byte u64, slot index u32 (-1 when given back), state u32 (all little-endian).
- State low half: 3 holds the whole row, 2 part of it, 0 given back. For 2 the high half is the byte length of a run list that follows (padded to 8): u16 words, sectors of 512 bytes from the slot's start, bit 15 = the slot holds them; they add up to the slot (2,585 entries checked).
- The log is a ring: 1,024 pages, sequence from 1, one number skipped where it starts again (seen once, `dual-rand`). A full entry replaced a partial one in the same slot 2,574 times; a partial one never replaced a live entry.
- Dual parity of 9 columns also logs partial entries with bit 63 set in the space byte (slot 0), all given back in the images.
- Every space measured has exactly one `SPCACHE`; mirrors also have a `SPACEDRT` log, parity spaces a `SPVDT` log.
- Q: over each 512-byte sector cut into four 128-byte planes (the four bits of a GF(16) symbol, `x^4 + x + 1`), Q is the sum of `x^e_j * D_j`; the exponents per width are in `gf16.rs`.

**Verification.** `every_windows_made_space_reads` (every space whole with Windows' SHA-256; every disk and, for 3-way mirror and dual parity, every pair away; on spaces over 1 GiB the first removal of each size is hashed whole and the others compared over 8 MiB per 256 MiB) and `a_thin_space_reads_right_after_every_phase_of_writes` (a thin and two fixed spaces after o1, o2, o3, o5): both pass on the final code, 418 s. `cargo test --features test-util` 17 tests, clippy all features and `--lib`, fmt clean. Commit-time advisor call made; its four findings (partial slots read by guess, a partial over a live slot, a lost log page unnoticed, a damaged cache header read as "no cache") are fixed, each with a test.

**Test data.** This unit's image sets (`spaces\thin4`, `dual-rand`, `dual-wide`, 92 GB) and the WSL fuzz folder are deleted at hand-off (Julian's 2026-12-22 rule): the two image tests cannot run again until the pools are remade with `make-w5.ps1` and the hashes in `tests/windows_images.rs` updated. Scripts and reports are kept. The W3 sets (65 GB) and `ldm-write` stay until Unit Z's list (Julian, e12231124236de).

**Open.**
- unverified: a live cache entry with bit 63 in its space byte was never seen; it refuses the space -> hand-check
- unverified: a partial slot over a live one, and a partial slot on 4 KiB sectors, were never seen; both refuse the space -> hand-check
- unverified: a cache log whose newest page is lost looks like a shorter log and cannot be told apart -> hand-check
- unverified: the parity log (`SPVDT`) and the mirror's dirty-region table (`SPACEDRT`) are not read; a pool copied in the middle of a write may have parity or a second copy that disagrees -> hand-check
- unverified: a space made with no write-back cache (no pool-owned record) was never measured; it is read from its slabs -> hand-check
- unverified: two disks missing from dual parity on 4 KiB sectors, and dual parity of 11 or more columns, are refused -> hand-check
- unverified: pool version 29 on virtual disks only; a pool on real disks, with a disk added after spaces were made, a resized space, and a member older than the newest database are untried -> hand-check
- unverified: other widths than those measured (single parity with 6 or more columns, three-way mirror with 3 or more, tiers that differ in columns or copies) are refused -> hand-check

NEXT: none, lane W done
LANE-DONE
