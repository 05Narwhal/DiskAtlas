# Y4 lane X: XFS, UDF, F2FS

## X0: measurements (2026-12-02), done

No code. Measurements are in `../design/y4-writers.md` "Changes during build" (the "Lane X, unit X0" block); scripts, images and dumps in `X:\disk-atlas-testing\y4-x\` (`README.md` there; about 7 GB, delete after X8).

Julian's answers:
- e12022047390b4: XFS parent pointers and exchange-range (both on by default in mkfs.xfs 7.2.0) are **written** (X2/X3).
- e1202205201946: UDF 2.50 rewritable references are Windows `format`; 2.60 is covered only by mkudffs write-once images (X7).

For the next units:
- **X1/X2/X3**: reference images `xfs\{default,reflink0,rmapbt0,finobt0,sect4k,d}.img`. Parent pointers belong to X2 (the attribute and its hash, to be measured) and to every create, rename, link and remove in X3; the `exchange` bit is accepted, nothing logs an exchange. No wrapped AGFL exists in the references.
- **X4**: references `udf\hd-1.02.img`, `hd-2.01.img`, `udf-win\udf-{1.02..2.50}.vhd` (partition at LBA 128). `udfdesc.py` lists descriptors.
- **X6/X8**: the WSL kernel cannot mount compressed or casefold F2FS; use `qemu-run.sh` (Kali kernel 7.2.15, set up in `/root/y4-x/kernel`). Compressed references: `f2fs\q-{lzo,lz4,zstd,lzo-rle}.img` (inode 7 = `/cdir/child`).
- Installed as root in WSL by X0: `busybox-static` (replaces `busybox`; qemu was already there).

X1 starts after F1 is on `dev` (it was not at the end of X0).

**Open.**
- unverified: the XFS parent-pointer attribute's hash and its leaf and node placement are not measured -> X2
- missing: no wrapped-AGFL reference image (section 6.1 prints) -> X1
- unverified: the F2FS kernel check runs in QEMU, not WSL (asked, e1202205944c2a) -> X6

## X1: XFS space (2026-12-03), done

`atlas-xfs` `src/write/` (crate-private until X3): AG headers (AGF, AGFL with its wrap, AGI checked), the bnobt, cntbt, rmapbt (overlapping) and refcountbt with splits, merges and redistribution, free-list refill and trim, allocate / free / share across AGs with reflink counts, busy extents, superblock free count, the writer's own space check. Merged into the crate's `main` (also a separate commit for the pending 26.0.3-a bump). Nothing in the app changed.

Went ahead of F1: no piece of F1 is used.

Checks: 24 crate tests on kernel-made fixtures (every node's keys compared, byte round trip, random use that returns to the start, a short last AG, hostile damage with checksums put right); clippy on the library without features (the rule 2 lints: `cargo clippy --lib -- -D warnings`; `--all-features` turns them off) and with all targets; outside, `tools/y4/check-linux.sh xfs` and `xfs_repair -n` plus a kernel mount, read back and kernel churn on nine images, and on five images left with two-level trees and a wrapped free list the kernel's own churn and 300 range lookups (details and the accepted messages: design "Changes during build", lane X unit X1). Scripts: `X:\disk-atlas-testing\y4-x\x1-{outside,hold,hold-kernel,more,short}.sh`, `x1-fsmap.py`; images under `x1\` are made by copying a reference (or `x1-more.sh`, `x1-short.sh`) and running the `stress_an_image` test on it (`XFS_STRESS_IMAGE`, `XFS_STRESS_HOLD`, `XFS_STRESS_LAST_AG`).

Carried from X0: the wrapped-AGFL reference is done (`xfs\churn.img`, `measure-xfs4-agfl.sh`, crate fixture `w_churn`).

Julian's answer e1202205944c2a: "Use the QEMU kernel" (X6, X8: `qemu-run.sh`).

For the next units:
- **X2**: `Space::{allocate, free, share, shared}` take packed block numbers, an owner and a file offset with `OFF_ATTR` / `OFF_BMBT` / `OFF_UNWRITTEN` (`write/shapes.rs`). The AGI is only checked; inode trees are X2's, and the generic B+tree (`write/btree.rs`, `Shape`) takes per-AG trees with 56 byte headers (inobt and finobt fit; BMBT has long headers and does not).
- **X3**: new metadata may land on blocks freed earlier in the same transaction (the free list refill and the refcount tree's blocks ignore `Busy`; only file data keeps off them). That is safe only if metadata is written in place strictly after the commit record is durable: do not reorder that to save log space.
- **X3**: `Space::write_back` is the placeholder for the logged commit: `Buffers::dirty` gives old and new bytes, `Buffers::stale` the blocks needing a cancel record; set the LSNs; call `sync_super` at close; a failed operation must `discard`. `Space::check` returns strings: map them to F1's `CheckReport`. The fuzz target `xfs_write` must reach `write/`.

**Open.**
- unverified: crash cuts of the space operations; there is no log yet and `write_back` writes in place -> X3
- unverified: no fuzz run over the writer's parsers (the `xfs_write` target is X3's) -> X3
- unverified: no volume the writer filled up to its per-AG reserve has been mounted by the kernel -> X3
- missing: writing volumes the writer refuses at open though the design does not name them (quotas on, a realtime section, an external log): X3 writes them or keeps the refusals with Julian's yes (ask.ps1 -Kind decide) -> X3

## X2: XFS inodes and names (2026-12-03), done

The names layer in `atlas-xfs` `src/write/` (crate-private until X3): name and parent-pointer hashes, inode chunks (dense and sparse) with the inobt and finobt, v3 inode records, data forks in local, extent-list and BMBT form, folders in short, block, leaf and node form with their hash index, attributes in short and leaf form with remote values, parent pointers on every name, long symbolic links, and make, link, rename, move and remove of names. Merged into the crate's `main` (the unit's commits are `Y4 X2: …`; the last one, `f9943d2`, moves attribute values out to remote blocks when together they overflow a leaf). Nothing in the app changed. The session before this one ended without a hand-off: it had committed everything except that last change; this session finished and tested it, re-ran every outside check with the current code and wrote the notes. No trailer in any commit.

Checks: 35 crate tests (hostile folder, attribute and inode blocks, refusals, trees of every form on three fixtures, a fragmented volume); clippy `--lib` with no features and with all targets and features, `fmt --check`, clean; outside, 11 images (`x2\x2-make.sh`, `x2-outside.sh`): `check-linux.sh xfs`, kernel mount with every reference file equal and the engine's tree equal to the manifest, kernel churn and full removal, `xfs_repair -n` clean after each (22 of 22). Details and the measured parent-pointer hash and placement: design "Changes during build", lane X unit X2.

Carried from X0: the parent-pointer hash and placement are measured and checked outside (done): the hash is `name_hash ^ low32(parent) ^ high32(parent)`; shortform up to about 10 links, one leaf to about 110, node form beyond (refused on write, as §6.3 allows). `xfs_db parent` equals the kernel's names for the engine's 31- and 101-link files, and `xfs_repair -n` rejects a damaged pointer by its hash.

For the next units:
- **X3**: first unit to rebase on F1 (`CheckReport`, `FileSystemWrite`, the row in `writable.rs`). Operations needed by the trait that `names.rs` already has: make file/folder/symlink, link, move, remove; set_mode/owner/times and xattr calls go through `attr.rs` (`set_attr`, `remove_attr`). Metadata only changes in memory until `write_back`; the log (X3) must wrap it as the notes of X1 say.
- **X3**: refusals to write or to keep with Julian's yes (`ask.ps1 -Kind decide`): a folder block in pieces, realtime, quotas on, external log. The node-form attribute fork (about 110 hard links on one file) stays refused: §6.3 allows it.
- **X3**: no crash cut exists for X2's operations (no log yet); X3 owns every crash cut.

**Open.**
- unverified: crash cuts of the names operations (no log yet; `write_back` writes in place) -> X3
- unverified: no fuzz run over the names parsers (`xfs_write` target) -> X3
- unverified: no volume filled to its per-AG reserve and then worked on has been mounted by the kernel -> X3
- missing: refusals not named by the design (a folder block in pieces, realtime, quotas on, external log): X3 writes them or keeps them with Julian's yes -> X3

## X3: XFS log, operations, check, app row (2026-12-03), done

Three sessions: the first built the log writer (usage limit), the second built `mount_writable`, the operations, the cut images and the fuzz target and ended without a hand-off or a progress entry, this one checked everything it left, added the missing cut kinds, finished the app row and wrote the notes. No trailer in any commit.

Julian's answers: e1203123148658 and e1203123534066: **keep refusing** quotas on, a realtime section, an external log, and a folder block in pieces (all four X2 refusals are settled).

Built in `atlas-xfs` (`main` = `94d45c4`, branch `y4-x` fast-forwarded; sibling worktree `atlas-xfs-y4x`): `write/log.rs` (the record format measured from kernel logs, forward-only head, wrap with fill, stripe-unit padding, own replay), `Space::{recover, commit}`, `write/mount.rs` (`mount_writable`, `XfsWrite`: `FileSystem` and `FileSystemWrite` with every operation one logged transaction: file data to free blocks and flushed, then log items, commit record, blocks in place, unmount record; `check` mapped to `CheckReport`; a failed commit poisons the writer), `write/walk.rs`, `fuzz/fuzz_targets/xfs_write.rs`, README and CHANGELOG. The checksum bug the previous entry named (data padded to whole blocks instead of `h_len`) is fixed: the kernel replays the log. App: the row `XFS` in `fs/writable.rs` (`open_xfs`); the probe line was already there. Facts and measurements: design "Changes during build", lane X unit X3.

Checks: crate `cargo test --lib` 40 pass, 10 ignored (they write images for the outside checks), including both testkit crash-cut tests (all three `CutMode`s, every write point of every standard operation, our check and the read back after each); clippy `--lib` with no features, with all targets and features, `fmt --check` clean. Outside (WSL): five whole images (default, reflink0, rmapbt0, finobt0, sect4k) and two volumes filled to the per-AG reserve and worked on (default, rmapbt0) all pass `x3-outside.sh`: `check-linux.sh xfs`, the kernel mount with the 7 153 reference files equal and the tree equal to the manifest, kernel churn and removal, `xfs_repair -n` after each. Kernel crash cuts: 144 images (12 operation kinds x 4 cut points x default, sect4k, rmapbt0): the kernel replays the log, the tree is the before or the after as it should be, `xfs_repair -n` clean, no kernel complaint (`x3-cuts.sh`: PASS). Fuzz `xfs_write` 626 s, four processes, 20 731 runs, no crash. Scripts and images: `X:\disk-atlas-testing\y4-x\x3\`.

App gates (2026-12-04, after the rebase onto `dev` at `ccf1d42`; an earlier rebase had merged the Btrfs and XFS `writable.rs` hunks wrongly so the file did not parse, fixed in the last commit of this unit, which leaves one intermediate commit that does not compile): `cargo fmt --all --check` clean, `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean, `cargo test -p disk-atlas-lib writable` 18 pass (the row test lists `XFS`). `cargo test -p disk-atlas-lib` 696 pass, 49 ignored, 0 fail (the app crate is not changed by this unit).

Carried from X1 and X2, all done: crash cuts (above), fuzz run (above), volumes filled to the reserve and then worked on and mounted by the kernel (above), the four refusals (kept with Julian's yes).

For the next units:
- **X4**: the `writing.rs` lines for XFS (the confirmation text, the owner for new files, the unmount note) are not added: F4 was not on `dev`. Adding the `XFS` row already turns Enable writing on for XFS through `writable_formats()`; check that the default confirmation says nothing false for XFS (no sentence about NTFS or HFS+). Owner: X4 (the table of shared files makes the writer lanes add their lines after F4; X4 adds UDF's anyway).
- **X4 and later**: `Space` and the log are public through `mount_writable` only; the log writer knows only XFS v5 and its own transactions.

**Open.**
- missing: the XFS lines of `state/sources/writing.rs` (confirmation text, unmount note) and the check that the generic Enable writing text is true for XFS -> X4
- unverified: the XFS writer has not been driven in the app (Enable writing on an XFS image, a copy in, a rename, a delete to the freedesktop bin, Undo) -> X4
- unverified: the freedesktop bin rule for XFS (`.Trash-<uid>`) is proven on a fake volume only, not on `XfsWrite` -> X4

## X4: UDF writer (2026-12-04), session 1 of several: carried XFS items and measurements, no UDF code yet

Done this session:
- **Carried XFS items** (app, `dev` side): `confirm_text_xfs`, `Preflight.xfs`, the XFS preflight branch and `xfs_refusal` in `state/sources/writing.rs`, `fs/writable.rs::xfs_write_check` (the writer's own refusals over a view that refuses writes), and a test that the XFS confirmation says nothing of a Mac, journaled volumes, NTFS or HFS. The generic Enable writing text was **not** true for XFS ("not journaled: First Aid on a Mac", "macOS's own disk check"); XFS now has its own. The freedesktop bin on a real writer: `fs/bin_xfs_tests.rs` (create folder and files on the v5 fixture through `XfsWrite`, delete to `.Trash-1000`, restore, empty, `check` clean, re-read with the reader) passes.
- **UDF measurements** (design, "Lane X, unit X4, measurements"): folder link counts, unique IDs and the FID `ADImpUse`, LVID layout, space bitmap CRC, metadata mirror, FID tag locations, and the chkdsk findings: an open LVID alone is clean; a leaked block and a wrong link count both FAIL. So the writer needs its own replay at mount (recount the tree and the bitmap, then close) for a volume left open with Disk Atlas's implementation identifier.
- `atlas-udf` main: the pending 26.0.3-a bump committed (`dcd1b7c`); sibling worktree `atlas-udf-y4x` on branch `y4-x` created, nothing in it yet.

Not done (still X4):
1. `atlas-udf` `src/write/`: tag sealing, the space bitmap(s) (physical and metadata), mount (refusals: VAT, sparable, strategy 4096, access type below rewritable, a bitmap-less partition, a freed-space structure, revision above 2.60), the LVID open and close, the replay, file entries (FE and EFE), folders (embedded and in extents, FIDs with the right tag location), the operations, `check`, the cut tests with `testkit`, the fuzz target `udf_write`.
2. Fixtures: the reader's `test_image` builder makes no space bitmap, so writer tests need small `mkudffs` images (hd 1.02 and 2.01, 512 B and 2048 B blocks) and a Windows 2.50 one (metadata partition), packed as in `atlas-xfs` (zstd under `test-util`).
3. Confirm the reader's `short_ad_part` rule ("unconfirmed") on `udf-win\udf-2.50.vhd` against the manifest before relying on it.
4. Outside checks: `check-win.ps1` on engine-written 2.01 and 2.50 images (queue `y4-queue\`), WSL `udfinfo` and a kernel mount (`-o unhide`), 10 minutes of fuzz.
5. App: the UDF row in `fs/writable.rs`, the UDF lines in `writing.rs` (confirmation, no journal; a volume left open by another system is refused), the bin rule on a real `atlas-udf` writer (`bin_fat_tests.rs` pattern, Windows, Linux and Mac hosts).
6. Driving the app for UDF (Enable writing, copy in, rename, delete to the bin); the XFS drive is done, below.

**XFS driven in the app (2026-12-04, Julian's "Fix now" on e1204102529e53).** Debug build of this branch, scratch profile `X:\disk-atlas-testing\profiles\y4-x` (`experimental.enabled = true`), `DISK_ATLAS_OPEN_IMAGE` on a copy of the 512 MiB `xfs\default.img` (`y4-x\app\xfs-app.img`), posted input by pid, shots in `y4-x\app\shots\` (`b2` the confirmation, `b3` writing on, `b4` new folder, `b8` copy in, `c1` rename, `c2` delete). The sidebar volume menu offers "Enable writing…" only with Experimental features on; the XFS confirmation reads as written (log replayed at the next mount, nothing about a Mac or journaling); New, Folder, a paste of a host file (3 000 000 bytes from the clipboard; pasting the volume's own file is refused by design: "Copy to this computer first, then paste onto this disk"), rename (`copyme.bin` to `a.bin`) and delete all worked. Outside afterwards (`y4-x\app\check.sh`, WSL): `xfs_repair -n` exit 0, the kernel mounts the image, `x4drive` is empty and the deleted file is `.Trash-1000/files/a.bin` with `info/a.bin.trashinfo` (`Path=x4drive/a.bin`, `DeletionDate=2026-12-04T10:38:30`), SHA-256 equal to the file copied in (B1C4E2FC…134B). **Undo is not offered on a disk or image volume**: the menu item stays greyed after a write there; undo is for host operations (r1-redesign 4, session-only) and a delete on a volume is recovered from the Recycle Bin (restore proven by `fs/bin_xfs_tests.rs`). Not driven: Restore from the Bin in the window (the test covers it), dark and light shots (the only app change is the confirmation text; `b2` is dark). The app process stayed alive after its window was closed; killed by pid, not looked into.

Gates (2026-12-04): `cargo fmt --all --check` clean, `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean, `cargo test -p disk-atlas-lib` for `bin_xfs`, `xfs_preflight` (a clean v5 fixture passes `xfs_write_check`, the v4 one is refused with "older XFS") and `cargo test -p disk-atlas the_xfs_confirmation` pass. Lane F's Open item "the freedesktop bin is not yet proven on a real XFS writer" is closed by `fs/bin_xfs_tests.rs`, so Z can drop it.

Design points to hold (from the advisor):
- **The replay accepts only Disk Atlas's own open volumes.** The first write of any change sets the LVID open, **stamps Disk Atlas's implementation identifier in the LVID implementation use, and flushes**, before anything else is written. Without the stamp a cut on a Windows-made volume leaves "open, Microsoft Windows", which the replay refuses forever. The cut harness reopens through the replay before chkdsk and `udfinfo` see the image. FIDs must not be torn by a cut (read what `CutMode::TearSector` tears; keep a FID inside one sector or pad with a deleted FID); rename writes the new name before the old one is deleted and the replay fixes the link count; wrap the writer in a ranged `BlockTarget` over the VHD (partition at LBA 128) instead of copying volumes out.

(Session 1's Open block, superseded by the Open block of session 2 below: `short_ad_part` is closed there, the other two are listed again there.)

## X4: UDF writer, session 2 (2026-12-05): the foundation, measured against real volumes

Resumed after a session that ended without a hand-off: both worktrees were clean and held no UDF code, so nothing was redone.

Done:
- **`short_ad_part` closed** (design "Lane X, unit X4, session 2"): Windows uses long ADs with the physical partition's index for content of a file in the metadata partition, and embeds small files; the writer does not depend on the reader's unconfirmed rule.
- **`atlas-udf` (branch `y4-x`, sibling worktree `atlas-udf-y4x`)**: `src/write/` = `tag.rs` (descriptor sealing), `bitmap.rs` (space bitmaps, in the partition, in a file's extents or embedded in a file entry, flushed one sector at a time, the entry resealed for the embedded one), `scan.rs` (a walk of the whole tree that counts every reference and every name: the basis of `check` and of the replay), `mount.rs` (`mount_writable` and `UdfWrite`: the refusals, the integrity descriptor read, stamped, opened and closed, `check` mapped to `CheckReport`, the **replay** of a volume left open by Disk Atlas: free what nothing refers to, put link counts, counts and the unique ID right, close; a volume left open by anything else is refused). The operations (`create_dir`, `create_file`, `overwrite`, `rename`, `remove`, `check_name`) answer "not finished yet" and `write_support` says none, so nothing can write yet; the app row stays out (rule 1).
- Reader: `Entry` carries the link count, unique ID, strategy and side ICBs; `Loc` is hashable; `mount_with` hands the descriptors on.
- **Tests** (5 packed volumes in `fixtures/`: `mkudffs` 1.02 and 2.01 at 512 and 2048 byte blocks, filled by the kernel, and the Windows 2.50 volume with its metadata partition): the scan agrees with every one (our check clean: bitmap, link counts, stream directory); a volume left open with a leaked block and a link count of 3 too many is replayed to clean on all five; an unstamped open volume is refused. `cargo test` 14 pass, clippy `--all-targets --all-features -D warnings` and `clippy --lib` with no features clean, fmt clean.

Carried items from earlier hand-offs: the three XFS ones (the XFS lines of `writing.rs`, the XFS writer driven in the app, the freedesktop bin rule on the real `XfsWrite`) were **closed in session 1** (commit `2c0aba6`, `fs/bin_xfs_tests.rs`, the drive in the entry above); `short_ad_part` is closed here; the UDF lines of `writing.rs` and the UDF row of `writable.rs` and the release-bar items stay open below.

Not done (X4 still, in this order; the advisor's commit review, 2026-12-05):
0. **First, before any operation: scan before the stamp.** On the first write, before the integrity descriptor is set open and stamped, run the scan and refuse writing if it finds leaked blocks, damage or something it cannot account for; take the file count, folder count and unique ID from the scan, not from a foreign descriptor (the kernel fixture's descriptor counts 6 files where the tree holds 5; once Disk Atlas stamps and closes it, `ours` turns true and every finished operation would show a Leftover; and the replay frees every block used and unreferenced, so a volume whose structures the fixed list does not fully explain must never be stamped). Then the small ones: (a) the sector rule: `SpaceBitmap` host mode and `set_link_count` use the UDF sector size but the cut kit tears at `target.sector_size()` (512 on `MemTarget`): enforce one target sector for every resealed descriptor; (b) compare the metadata mirror's extents with the main's whatever the duplicate flag says, refuse if they differ; (c) the prevailing integrity descriptor is the last in its extent: refuse a second one after the first; (d) refuse a minimum write revision (integrity implementation use +42) above 0x0260; (e) tests: the Windows 1.02, 1.50, 2.00 and 2.01 volumes (`udf-win\*.vhd`, check each partition offset) in the scan-agreement test (the replay is safe only if the fixed list explains every Windows revision; proven for 2.50 only), and the refusals on `udf\cdr.img`, `dvdr.img`, `bdr.img` (VAT) and `cdrw.img` (sparable), each failing `mount_writable` with its reason (none exercised yet).
1. Allocation (extent search that keeps a folder's extents merged, entries from the far end), `begin()` (open + stamp + flush before the first write), embedded small files, file entries (FE and EFE as the volume uses), folder growth with the ordered append, AED continuations, `create_dir`, `create_file`, `overwrite`, `rename`, `remove`, `check_name`, symlink read-back, times, unique IDs and the FID `ADImpUse`.
2. Crash cuts with `testkit` (reopen through the replay, then our check clean, then the tree is the before or the after), the `udf_write` fuzz target, 10 minutes of fuzz.
3. Outside checks: `check-win.ps1` (chkdsk) on engine-written images from the Windows volume (entries in `y4-queue\`), `udfinfo` and the kernel mount (`-o unhide`) on engine-written `mkudffs` images.
4. App: the UDF row in `fs/writable.rs`, the UDF lines in `writing.rs`, the bin rule on a real writer, driving the app. Only after 1 to 3.

**Open.**
- missing: the whole of the UDF operations, cuts and fuzz (items 1 and 2 above) -> X4
- unverified: our check, `udfinfo` and the kernel, chkdsk, read back on engine-written images (item 3) -> X4
- missing: the UDF lines of `writing.rs` and the UDF row of `writable.rs` (item 4) -> X4
- unverified: a metadata partition whose mirror holds its own copy (flag 0x01 with different extents) is refused, not exercised; the Windows 2.50 volume has flag 0 -> X4
- unverified: the scan-agreement test covers four `mkudffs` volumes and one Windows 2.50 volume; the refusals (VAT, sparable, write-once, revision, strategy 4096, write-protect) are written but not tested -> X4
- missing: the UDF preflight that runs before the confirmation (`mount_writable` replays and so writes at mount, which must not happen before the person confirms, rule 1): it has to use the unreplayed mount (`mount_unreplayed`, not yet exported) and say the volume will be repaired when writing is enabled, as XFS's ran over a view that refuses writes -> X4
- unverified: FID tag locations are not verified by `check` yet (the scan checks tags without a location) -> X4

## X4: UDF writer, session 3 (2026-12-05): vetting, the operations, crash cuts

`atlas-udf` branch `y4-x` (sibling worktree `atlas-udf-y4x`), commits `cc1b683` (vetting and tests) and `ac963e7` (operations). No trailer in any commit. Nothing in the app changed: there is still no UDF row (rule 1).

Done:
- **Mounting writes nothing** (`mounting_writes_nothing` on nine volumes). The first write (`begin`) vets the volume (whole-tree scan before the stamp: refuses damage, anything the scan cannot account for, and on a closed volume any leak or wrong link count), repairs a volume Disk Atlas left open, then opens and stamps the integrity descriptor and flushes. Counts and the unique ID come from the scan. `UdfWrite::write_check()` is the preflight (reads only; `Ok(true)` = the volume will be repaired first, `Err` = refused with the reason). Every operation ends by closing the volume.
- The advisor's small ones (a to e of the session 2 list): bitmaps flush in target sectors; the mirror's extents are compared whatever the duplicate flag says; a second integrity descriptor in the extent is refused; a minimum writer revision above 2.60 is refused; the scan agrees (clean, nothing unsure) with **Windows 1.02, 1.50, 2.00, 2.01 and 2.50** and four `mkudffs` volumes; `vat-cdr`, `vat-bdr`, `vat-dvdr`, `dvdr`, `cdr` (virtual partition) and `cdrw` (sparable) are refused with those reasons. Windows 1.02 keeps 56 bytes of extended attributes in every entry: accepted now (design "Changes during build", X4 session 3).
- **Operations** (`write/ops.rs`): `create_file` (embedded when the whole descriptor lies in one target sector, else extents in the data partition; long ADs when the entry is in the metadata partition), `create_dir`, `overwrite`, `remove` (a file or an empty folder; refuses an entry with several names and the root), `check_name`. New entries come from the far end of the partition; a folder grows by what it holds (up to 64 blocks); an embedded folder that outgrows its sector turns into extents; name records never cross a target sector (padding with a deleted record); the folder's entry rewrite is the commit of a name. `rename` is **not written** (it answers "not finished yet").
- **Tests** (release: `cargo test --release` 20 pass, 1 ignored, about 4 minutes; clippy `--lib` with no features and `--all-targets --all-features` clean, fmt clean): every standard operation of the test kit but rename (create 0 B, 1 B, one block, 3 blocks and a byte, 64 MiB on the 128 MiB volumes, folder, overwrite grow and shrink, remove file, remove folder, 1 500 files in a folder) on `hd102-512`, `hd201-2048`, `win201`, `win250`: our check clean after the operation and after a remount, and the read back equals the tree. Crash cuts in all three modes (`Fail`, `DropSilently`, `TearSector`) on `hd201-2048` and `win250`: after the cut the first write repairs and closes, then our check is clean and the tree is the before or the after. **No outside checker has run on an engine-written image yet.** The moment-3 advisor review came after the commit, not before it (the commit was made first so the work was durable); its findings are the list below.

Carried items closed this session: the UDF preflight design (`write_check`; the replay is out of mount); the scan-agreement coverage (nine volumes) and the refusals (written and tested). The mirror compare is written, not exercised.

Julian's answers: none this session; one question is advised and not yet asked (metadata partition size, item 5).

For the next session, in this order (advisor, 2026-12-05):
1. The four small bugs: the append path writes one run through one `write_at` (must go through `resolve` over the whole range: a metadata run can cross the metadata file's extents); the integrity descriptor's free-space table is indexed by position in `state.maps`, not by partition reference; refusals after `begin` leave the volume open and a `NoSpace` in `append_fid` poisons the session (run the pure checks before `begin`, poison only after a write landed, test a refused remove followed by `check` and a further operation); `write_support` says rename is allowed. **Fixed in the commit after the review** (see "After the review" below): all four.
2. **Structures this writer did not make**: remove a pre-existing single-link file, overwrite `big.bin` / `random.bin`, create inside `docs`, on all nine volumes, `check` clean and the originals byte-identical; count the "record across a sector" and "entry spans more than one sector" refusals. If real volumes hit them, build the rule "rebuild in a new block and switch in one sector" instead of refusing: deleting existing files is the app's main use.
3. Cuts on `hd102-512` and `win102` too, `create-large` in `Fail`, the many-files judge checking a prefix with correct bytes, FID tag locations in the scan's check.
4. `rename` (append the new name, update the entry's length, mark the old name deleted, rewrite `..` of a moved folder, both parents' link counts).
5. **Measure the Windows metadata partition**: one admin job that formats a larger VHD at 2.50 and records its metadata partition's size. The 128 MiB volume's holds 2 048 blocks (about 1 900 entries); a person with many files hits it. Then `ask.ps1 -Kind decide` with the numbers: "Grow the metadata partition" or "Refuse with 'metadata partition full'". Until then the error says "volume full" (change the reason).
6. Outside checks: `check-win.ps1` (chkdsk) on engine-written and cut `win*` images, `udfinfo` and the kernel mount (`-o unhide`) on `hd*` ones; 10 minutes of fuzz (`udf_write` target, not written yet); then the app: the UDF row of `writable.rs`, the UDF lines of `writing.rs` (preflight through `write_check`; a volume left open by another system is refused), the bin rule on a real writer, driving the app.

Hand-off mechanics: fast-forward `atlas-udf` `main` from `y4-x`, then `cargo check --workspace --all-targets` in the app worktree.

**After the review (same session).** The four small bugs are fixed: appends go through `resolve` over the whole byte range (`write_range`); the integrity descriptor's free-space table is indexed by partition reference; a refused or cancelled operation closes the volume again (`settle`) and an operation that cannot fit its name gives its new blocks back instead of poisoning the session; `write_support` says rename is refused. New tests: `files_the_writer_did_not_make_can_be_removed_overwritten_and_added_to` (every root item of all nine volumes: remove, overwrite, create inside; `check` clean after each, every other file byte-identical after a remount; the only refusals were a non-empty folder and `hello.txt` of the kernel volumes, which has two names: "a file with several names: remove is by name, which this does not do yet"; no "record across a sector" or "entry spans more than one sector" refusal happened, but only root items were tried, not `docs/five.bin`) and `a_refused_operation_leaves_the_volume_usable`. A refusal for a file with several names stays: remove by name needs a parent in the call.

**Open.**
- missing: `rename` -> X4
- missing: the `udf_write` fuzz target and 10 minutes of fuzz -> X4
- unverified: our check, `udfinfo` and the kernel, chkdsk, read back on engine-written images (no outside checker has run on any) -> X4
- unverified: structures this writer did not make: root items of the nine volumes pass; nested files and folders (`docs/five.bin`), a folder the kernel made with extents, and a hard-linked file's remove (refused) are not tried; the refusals "record across a sector" and "entry spans more than one sector" did not occur on these -> X4
- unverified: crash cuts ran on `hd201-2048` and `win250` only; `create-large` is not cut; the many-files cut checks our check only -> X4
- missing: the UDF lines of `writing.rs` and the UDF row of `writable.rs`, the preflight through `write_check`, the bin rule on a real writer, driving the app -> X4
- unverified: FID tag locations are not verified by `check` (the scan checks tags without a location) -> X4
- unverified: a metadata partition whose mirror holds its own copy is refused, not exercised; a second integrity descriptor in the extent is refused, not exercised -> X4
- unverified: a plain file entry (FE) is written where the volume uses extended entries (EFE); chkdsk and `udfinfo` decide -> X4
- missing: `NewTimes` is ignored (copies lose their modified dates) -> X4
- unverified: deleted name records are never compacted or reused; each operation opens and closes the volume and each create looks the name up in the whole folder: not measured against rule 11 -> X4
- unverified: the Windows 2.50 metadata partition cannot grow (about 1 900 entries on a 128 MiB volume): measure a larger volume, then `ask.ps1 -Kind decide` -> X4

## X4: UDF writer, session 4 (2026-12-06): outside checkers, rename, fuzz, the app row

Resumed after a session that ended without a hand-off: both worktrees were clean (`atlas-udf` `y4-x`, committed through session 3); nothing was redone. `atlas-udf` `main` is fast-forwarded to `y4-x` (head after the last commit below); no trailer in any commit.

Done (engine, `atlas-udf`):
- **Outside checkers, on engine-written images** (`tests_outside.rs` `outside_images`, `ATLAS_UDF_OUTSIDE_DIR`, `ATLAS_UDF_OUTSIDE_BASE` for the whole Windows partitions): **Windows `chkdsk` clean on 14 of 14** (queue `x4b-*`: `mkudffs` 1.02 and 2.01 at 512-byte blocks and Windows 1.02, 1.50, 2.00, 2.01, 2.50 whole partitions, each with an untouched control, every file read back equal to `expect.json`), and the **Linux kernel mount (`-o unhide`) plus `udfinfo` plus the read-back clean on all nine volumes** (`check-linux.sh udf --expect`). The first chkdsk run failed 16 of 18 and the fixes are the findings in the design ("Changes during build", X4 session 4): folder extents add up to the folder's length (folders are allocated exactly now), the file count counts names, the whole Windows partitions are the base (the packed fixtures lack their tail). The kernel found: a record is at most one block, the implementation-use length is a multiple of 4, the head (38 bytes) of a record lies in one sector.
- **Rename and move** (`rename_body`): new name appended first, a moved folder's `..` repointed, the old name marked deleted, link counts of both parents; refuses a file with several names, the root, a move into itself, a name that exists; the old name's record is checked before anything is written. A cut in the middle leaves the item under both names (the replay counts and fixes the link count): the cut judge accepts before, after, or both names for a rename. EFE entries where the root is an EFE (and the EFE offsets of size, blocks and times fixed: `overwrite` had written the blocks into the object size), kernel permissions, `NewTimes` for create (overwrite still ignores them), "metadata partition full" (Julian: refuse, do not grow).
- **Tests** (`cargo test --release`): the cut tests now run on `hd201-2048`, `win250`, `hd102-512`, `win102` in all three cut modes with rename and move ops; renames and moves on all nine volumes; nested items the kernel made (`docs/five.bin`: remove, overwrite, create inside, move out, move in, rename the folder) on four volumes; a removed folder is not written into. clippy `--all-targets --all-features -D warnings` and `--lib` clean, fmt clean.
- **Fuzz** (`fuzz/fuzz_targets/udf_write.rs`: three volumes, damage to descriptors with the tag resealed or not, then create, folder, remove, rename, overwrite on live nodes; an undamaged volume must check clean after any operations): **661 s, 42 817 runs, no finding after the fixes**. It found three real bugs on the way (a write into a removed folder; an EFE overwrite sized by the FE header and a refusal that poisoned the session; a rename that wrote the new name before finding the old record unrewritable); the inputs are in `fuzz/regressions/udf_write/` (`fuzz/seeds` is ignored).

Done (app, this worktree):
- `fs/writable.rs`: the UDF row (`open_udf`), `udf_write_check` (a view that refuses writes: mounting writes nothing; `Ok(true)` = left open by Disk Atlas, repaired before the first change), a test that it reads only and refuses a bitmap-less volume. `state/sources/writing.rs`: `confirm_text_udf` (no journal; the open mark; a repair note; the platform's unmount note), the preflight branch (`udf`, `udf_repair`, `udf_refusal`), a test of the text. `fs/bin_udf_tests.rs`: **each system's bin (Windows, Linux, Mac) on the real UDF writer**, to the bin, restore, empty, `check` clean, re-read (closes the carried "bin rule on a real writer" item). Gates: `cargo fmt --all`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; the new tests pass.

Julian's answers: e1206205123e27 "Refuse with 'metadata partition full'".

Hand-off mechanics done: `atlas-udf` `main` fast-forwarded from `y4-x`; the app builds against it by path (`cargo check --workspace --all-targets` clean).

**Open.**
- unverified: the UDF writer has not been driven in the app (Enable writing on a UDF image, a copy in, a rename, a delete to the bin, Undo; dark shot of the confirmation) -> X4
- unverified: no outside checker has run on a **cut** image (chkdsk and the kernel after the documented replay: our own first write); only our check judged the cuts; `create-large` is not cut -> X4
- unverified: no Windows 2.60 reference (X0 listed 2.60; the Windows volume of this machine formats up to 2.50) and no `mkudffs` 2.50/2.60 volume (mkudffs cannot make them on rewritable media) -> X4
- unverified: `check` does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records others made; the kernel and chkdsk accepted what was written -> X4
- unverified: a metadata partition whose mirror holds its own copy, and a second integrity descriptor in the extent, are refused, not exercised; the "metadata partition full" message is not tested -> X4
- unverified: `overwrite` ignores `NewTimes`; deleted name records are never compacted or reused; each operation opens and closes the volume and each create looks the name up in the whole folder: not measured against rule 11 -> X4
- missing: removing or renaming a file with several names (by name, which the call cannot say) is refused -> X4
- unverified: the fuzz ran 11 minutes on three volumes; a longer run on the Windows 2.50 volume only has not been done -> X4

```
NEXT: X4 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X4 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X4: UDF writer, session 5 (2026-12-11): the release bar on cut images, folders never named twice, the app driven

Resumed after a session that ended without a hand-off: the worktree held two uncommitted app edits (an optical guard in `writing.rs` and the UDF row's note, which had a string with a run of spaces in it); kept, the note fixed, committed (`55e1717`). The carried XFS items and the stale UDF ones of the prompt were already closed (session 1 and session 4 entries); nothing was redone. `atlas-udf` `main` is fast-forwarded to `y4-x` (head `986b125`); no trailer in any commit.

Done (engine, `atlas-udf`):
- **Outside checkers on crash-cut images** (the release-bar item no earlier session had): `outside_cut_images` writes the images a cut leaves after the documented replay (our own first write), with an `expect.json` of what the replayed volume holds (before, after, or a rename's both names, asserted by our reader first). `create-large` in `Fail` on the Windows 2.50 volume is included. **Windows chkdsk CLEAN on 138 of 138** (queues `x4d-*` 108 and `x4f-*` 30: `hd102-512`, `win250`, `win102`, every operation kind of the test kit, TearSector and DropSilently, plus the folder move and `remove_name`); **kernel mount (`-o unhide`), `udfinfo` and read-back CLEAN on 106 hd images** (`hd102-512`, `hd201-2048`).
- **A folder is never left under two names.** The new test op `move-folder` (a folder to another parent) found that a cut at 2 or 3 writes left the folder named in both parents. The replay now keeps the name in the folder its own `..` points at and marks the others deleted (`drop_second_folder_names`); the cut test fails on every volume without it. Files may stay under both names after a cut rename (the replay counts them) and are deleted by name: **`remove_name`** (the trait's by-name remove; the UDF `write_support` sets `links` so the app calls it; `link()` stays unsupported and nothing in the app calls it for UDF: the copy path's link call is NTFS-only). It is cut-tested (`cuts_of_remove_name`, all three modes on `hd102-512` and `hd201-2048`: one name or both, never none, the bytes whole, our check clean), exported to the checkers, in the fuzz target, and refuses rather than guesses when two records of the item in a folder do not match the name; `require_live` after `begin`.
- Tests: `cargo test --release` 32 pass, 3 ignored (about 6 minutes); clippy `--all-targets --all-features -D warnings` and `--lib` no features clean; fmt clean.

Done (app, this worktree): the UDF row's note now says a file cut mid rename can be left under both names, delete the one you do not want (true: `remove_name`); `write_offer` and `write_target` return `None` for an optical disk (a disc is written only by Burn; line in `lane-f.md` for F8). **Driven in the running app** (debug build, scratch profile `y4-x`, posted input by pid, shots `X:\disk-atlas-testing\y4-x\app\shots2\`): the volume menu offers "Enable writing…"; the confirmation, dark (`a3`), reads as written; rename, delete of `hello.txt` (a file with two names, Shift+Delete, by name) and a 1.5 MB paste worked (`b1` to `c3`); afterwards kernel mount, `udfinfo`, read-back and Windows chkdsk (`x4e-app-driven`) CLEAN. Delete to the bin on Windows is refused ("this volume has no Recycle Bin yet, and your Windows account is not known"): the app never builds a `BinContext`, F4's carried item (line in `lane-f.md`); Undo is not offered on a volume, as the XFS drive found. In shot `c3` the sidebar row's "Writing on" label was gone while the header still said "writing on" (refresh race or a real state loss: not looked into).

**Fuzz** (`udf_write` with `remove_name` added, WSL, 620 s from the seeds and the earlier findings' regression inputs): 23 045 runs, no finding. (The run started before the last two lines of `remove_name` were rewritten as an indexing-free `match`; same logic, the tests and the 138 images ran on it.)

**Open.**
- unverified: the sidebar row lost its "Writing on" label after a paste while the volume header kept "writing on" (shot `c3`, a UDF image; not reproduced) -> U1
- missing: Delete to the bin of a UDF (or FAT, exFAT) volume on Windows needs the user's SID in a `BinContext` the app never builds -> F4
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- unverified: no Windows 2.60 volume (this machine formats up to 2.50) and no `mkudffs` 2.50 or 2.60 volume -> hand-check
- missing: `overwrite` ignores `NewTimes` (create uses them); deleted name records are never compacted or reused -> X7
- unverified: each UDF operation opens and closes the volume and each create looks the name up in the whole folder: not timed against rule 11 (X7 needs the same paths for the append plan) -> X7
- unverified: `check` does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- missing: renaming a file that has several names is refused (the trait's rename is by node; removing one name works) -> X7

## X4: UDF writer, session 6 (2026-12-11): the moment-3 review of session 5, two fixes, the hand-off

Resumed after session 5 ended without a hand-off block: both worktrees were clean, the branch equal to `dev`, `atlas-udf` `main` at `986b125`. The carried items of the prompt were closed in earlier sessions: the XFS lines of `writing.rs`, the XFS drive in the app and the freedesktop bin on `XfsWrite` in session 1; `short_ad_part` in session 2; the preflight (`write_check`), the scan agreement on nine volumes and the refusals in session 3; the UDF row and lines, our check, chkdsk, the kernel and `udfinfo` on engine-written images, the operations, cuts and fuzz in sessions 4 and 5. Nothing was redone. No trailer in any commit.

The moment-3 review session 5 did not record (advisor, on the committed code), and what came of it:
- **`remove_name` read the link count before the replay.** After a cut rename the file has two names and a stored count of 1, and the replay runs on the first write; the delete of one name that the UDF row's note asks for was then refused ("a file with several names"). It did not corrupt anything: `remove_body` reads the entry again after `begin`. Fixed (`begin` first, then the count). Test first, failing on all three volumes, now passing: `remove_name_first_after_a_cut_rename_keeps_the_other_name` (every `Fail` cut of a rename on `hd102-512`, `hd201-2048`, `win250`; where both names are left, `remove_name` of the old one as the first write leaves our check clean, the other name and the bytes whole).
- `drop_second_folder_names` and the counts: folders are counted per entry and files per name (`scan.rs`), so dropping a folder's second name changes no count; nothing to fix.
- **`overwrite` now records the dates it is given** (`NewTimes.modified`, and `created` on extended entries; none given = now, the creation date kept). Test `overwrite_keeps_the_dates_it_is_given` on the four volumes.
- **The sidebar's "Writing on" mark** (Julian's "Fix now" on e1211143135f46): shots `c2` and `c3` show the disk list one row shorter after the paste (another lane's VHD went away), so the FIX row moved up. The mark's fade-in was keyed by the row's place, so a moved row started its fade again from nothing; a window in the background presents no new frames, so a PrintWindow shot keeps the invisible frame. Nothing in `Sources` loses the writing entry: the header and the row read the same map, by exact id. gpui 0.2.2 keeps an animation's start under the whole element id path (`with_element_state(global_id)` in `elements/animation.rs`), so the **row** (`.id(("sidebar-row", index))`) and the mark are now both keyed by the volume's source id (`components/sidebar.rs` `row`, `writing_mark`; nothing else used the row's id; a line in `lane-u.md`). Cause from the code and the shots, not reproduced in the running app; `cargo test -p disk-atlas sidebar` 18 pass.

Julian's answers: e1211150435dc1 "Keep refusing" (renaming a file that has several names stays refused; deleting one of its names works).

No outside checker ran again: `overwrite` now writes only timestamp bytes, through the same encoding at the same offsets create's entries already use (chkdsk and kernel clean), and the `remove_name` path is the replay followed by a by-name remove, both already on the checked images (`x4c`, `x4d`, `x4f`). `atlas-udf` `main` fast-forwarded to `655533b`.

**Fuzz on the handed-off code** (`udf_write` at `655533b`, WSL, `y4-x\outside\fuzz-udf.sh`, from the seeds and the regression inputs): 23 528 runs in 621 s, no finding.

Gates: `atlas-udf` `cargo test --release` 34 pass, 3 ignored (332 s), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean; app: `cargo fmt --all`, `cargo clippy -p disk-atlas --all-targets --all-features -D warnings` clean, `cargo check --workspace --all-targets` after the fast-forward.

**Open.**
- unverified: the sidebar mark keyed by source id is not driven in the app (a disk unplugged above a volume with writing on, the mark stays) -> Z
- missing: Delete to the bin of a UDF (or FAT, exFAT) volume on Windows needs the user's SID in a `BinContext` the app never builds -> F4
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- unverified: no Windows 2.60 volume (this machine formats up to 2.50) and no `mkudffs` 2.50 or 2.60 volume -> hand-check
- missing: deleted name records are never compacted or reused -> X7
- unverified: each UDF operation opens and closes the volume and each create looks the name up in the whole folder: not timed against rule 11 (X7 needs the same paths for the append plan) -> X7
- unverified: `check` does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- missing: renaming a file that has several names is refused, as Julian chose (the trait's rename is by node; removing one name works) -> Julian e1211150435dc1

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 1 (2026-12-11): measured, and both read

Started from X4's hand-off (both worktrees clean, `atlas-udf` `main` at `655533b`). Advisor moment 1 after the reading. No trailer in any commit.

Found at the start: **the reader did not read VAT or sparable volumes at all** (`parse_maps` turned both into `Unsupported`), and the writer's VAT/sparable refusal came only from that reader error. `atlas-optical` (F7) does not exist yet, so X7 defines the append plan's shape.

Done (engine, `atlas-udf` `y4-x`):
- **Measured** the VAT (1.50 and 2.00+) and the sparing tables on X0's `mkudffs` images (`y4-x\x7\vatdump.py`); layouts and decisions in the design's "Changes during build" (X7 session 1). osta.org was unreachable, so the layouts come from the images.
- **The writer refuses VAT and sparable itself** (`mount_unreplayed` matches the map kinds) before the reader learned them, so X4's in-place writer can never run on them; `write_once_and_sparable_volumes_are_refused` and the new `the_in_place_writer_refuses_them` hold, the app's `udf_write_check` goes through the same mount.
- **Reader**: `PartMap::Virtual` (through the VAT) and `PartMap::Sparable` (through the sparing table); the VAT searched backwards from the last recorded sector for the last whole one (`mount_recorded(source, sector)` for F7's track information, the source's end otherwise; bounded); the first whole sparing table copy. Tests (`src/tests_disc.rs`, 8): every VAT fixture (1.50, 2.00, 2.01, dvdr, bdr 2.50 and 2.60, and the whole 64 MiB `cdr`, `dvdr`) opens at its VAT; the hint; **a cut after a VAT opens at the last whole one** (a newer VAT wins, a torn one and plain data after it are passed over); hostile VATs (header length, entries beyond the partition or unmapped, a lying tag location, nothing recorded) fail cleanly; `cdrw` and `dvdrw` read what the kernel wrote; **a remapped packet is read from its spare** (with a control that fails without the table entry); torn and hostile sparing tables. New fixtures `vat-cdr-1.50`, `vat-cdr-2.00`, `vat-bdr-2.60`, `dvdrw`; four VAT images added to the `udf_mount` fuzz seeds.
- Docs: the crate header, README feature line, fixture README.

Done (this worktree): the design notes; a request in `lane-f.md` for `BlockTarget::set_len` (a VAT image must end at its VAT).

**Moment-3 review** (advisor, on `97cd552`), and what came of it (`d524536`):
- **The two open layout questions were settled with the kernel** (hand-made variants, `y4-x\x7\variants.py`, read-only mounts in `kernel-variants*.log`): a descriptor in a virtual partition carries its **virtual** block as tag location (as the reader had it); a sparing table's original location is a **partition block**, not an absolute sector, which **the reader had wrong**: fixed. Both are permanent tests that fail on the wrong rule (`a_virtual_block_is_read_where_the_vat_points` on a root moved to virtual 1 -> physical 42 with the original zeroed; the remap test with the absolute form as a control).
- The VAT search reads a run that fails a tag at a time and skips unreadable blocks (test with a source that fails in the unrecorded tail); a sparable volume reports its capacity (it reported none).
- The app gate of the first commit had run against the old crate (the workspace points at `atlas-udf` `main`); rerun after the fast-forward.

Gates: `atlas-udf` `cargo test --release` 43 pass, 3 ignored (519 s); clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean; fmt clean. **Fuzz** `udf_mount` (WSL, `y4-x\x7\fuzz-mount.sh`, seeds with the four VAT images): 467 792 runs in 621 s on `97cd552` and **344 057 runs in 621 s on `d524536`**, no finding. `atlas-udf` `main` fast-forwarded to `d524536`; app `cargo check --workspace --all-targets` clean and `cargo test -p disk-atlas-lib --lib udf` 5 pass against it.

**Open.**
- missing: the VAT writer (every change appended after the last written sector, a new VAT and its ICB as the last sector, overwrite, rename and remove as appends; no LVID open/close: the VAT is the commit point; a change list is one appended session, a single operation a batch of one), the sparable writer (X4's writer through the remap, packet-aligned whole-packet writes, the tables kept equal; next, as the cheapest: the kernel mounts cdrw read-write), the append plan as a stream (its type shape published early in `lane-f.md` for F7/F8), the new volume for a blank disc, crash cuts, our check, `udfinfo` and the kernel on engine-written images, the writer fuzz -> X7
- missing: `BlockTarget::set_len` in `atlas-fs-core` (a VAT image must end at its VAT; request in `lane-f.md`) -> F (or X7 as a small rebased commit with moment 3)
- unverified: "no whole VAT" is a generic corrupt error; F8 has to tell a cut first burn (an unfinished disc) from damage -> X7
- missing: deleted name records are never compacted or reused (rewritable and sparable volumes only) -> X7
- unverified: each UDF operation opens and closes the volume and each create looks the name up in the whole folder: not timed against rule 11 (to be measured at the VAT batch boundary) -> X7
- unverified: `check` does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control: it must not reject foreign discs) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 2 (2026-12-12): sparable written, the append plan, the first VAT writer

Resumed after the previous session (X7 session 1, committed, worktrees clean; `atlas-udf` `y4-x` at `d524536`). No trailer in any commit. Advisor: moment 1 (plan: sparable first, publish the plan's type, VAT second), moment 3 twice (sparable, then the VAT commit); both reviews found real problems, listed below. Details and measurements: the design's "Changes during build" (X7 session 2).

Done (engine, `atlas-udf` `y4-x`):
- **Sparable (CD-RW, DVD-RW) volumes are written in place, a whole packet at a time** (`write/packet.rs`; X4's writer unchanged on top). Tests (`write/tests_sparable.rs`): every standard operation on a medium that fails any write that is not whole packets, X4's crash cuts (Fail, DropSilently, TearSector) on `cdrw-empty`, `dvdrw-empty` (new fixtures, fresh `mkudffs`) and the kernel-written `cdrw`, `dvdrw`; a partial write across two packets; a hand-made orphan entry is still a leak. Outside: kernel read-only mount and `udfinfo` CLEAN on engine-written copies; **kernel read-write mount** of an engine-written copy writes a file, a folder and a removal, sparing tables byte-equal after, our check clean on the result.
- **Found and fixed**: `mkudffs` puts `*UDF Non-Allocatable Space` in the system stream directory's embedded data; the mount only counted the directory's own block, so every `mkudffs` sparable volume looked leaked and was refused. The mount now walks the stream directory's records. (A first fix, an exemption of empty entries, was rejected in review: it hid real leaks.)
- **The append plan** (`write/plan.rs`: `AppendPlan`, `PlanItem`, `Chunk`; `stream`, `write_to`, `validate`) and its shape published in `lane-f.md` (corrected after review to what the code is).
- **The VAT append writer** (`write/vat.rs`: `mount_append`, `UdfAppend::{create_dir, create_file, plan}`; 2.00+ VAT): new files and folders and a second change list on the first, an existing folder rewritten, the new VAT as the last sector. Tests (`write/tests_vat.rs`): seven write-once images read back; a cut after every sector of the plan opens at the old VAT, the whole plan at the new; a second plan; a plan may not start on the old VAT's entry. Outside (`check-linux`, kernel read-only mount with `lastblock` and `udfinfo`): CLEAN with files equal on cdr, dvdr, vat-cdr-2.00, vat-bdr-2.60, after one and after two change lists.
- App: the writer row's comments say sparable is written (`crates/lib/src/fs/writable.rs`; no behaviour change: the app's write check goes through `mount_writable`).

Gates: `atlas-udf` `cargo test --release` on `cfeda48`: 52 pass, 5 ignored, doctest 1 pass (531 s); clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean; fmt clean; `atlas-udf` `main` fast-forwarded to `cfeda48`; app `cargo fmt --all`, `cargo clippy -p disk-atlas-lib -p disk-atlas --all-targets --all-features -D warnings` clean, `cargo test -p disk-atlas-lib --lib udf` 5 pass. **Not run this session**: the `udf_write` fuzz (no VAT or sparable seed yet) and the outside cut images for the new volumes (Open).

**The VAT row is NOT passing the release bar.** Missing, in the order to do them:

**Open.**
- missing: **file data is recorded through the VAT, one entry per block** (the table grows 4 bytes per data block and every session rewrites it whole; the reader refuses a VAT over 64 MiB, about 32 GiB of data; a 25 GB BD-R burns up to about 48 MB of VAT per session). Fix first: data in the physical partition with long ADs (partition reference = the physical map), only entries and folder blocks in the VAT, confirmed with a kernel mount; check what `Scan::run` does with a block in a partition not in its `parts` list (`mount_append` passes only the virtual partition); reuse a rewritten folder's old virtual blocks; parse the names into the `HashSet` when a folder is read (the rule-11 item for this path) -> X7
- missing: our check for VAT volumes (scan damage, the VAT header's counts against the scan, unique IDs, link counts, every live entry inside the partition and at or below the last recorded sector, no physical block mapped twice), run on every VAT test image and cut image, with a negative control -> X7
- unverified: the kernel and `udfinfo` have only seen a VAT embedded in its entry; an image whose table exceeds one block (about 450 entries or more) must be written and checked outside -> X7
- missing: the VAT cuts through `run_crash_cuts` in all three modes with the judge (disc opens, our check clean, tree equals the old in full or the new), not only prefixes -> X7
- missing: overwrite, rename and remove as appends, the 1.50 VAT form, `new_volume` for a blank disc, the VAT writer fuzz target (`udf_write` with VAT seeds), outside cut images for the VAT and for the sparable volumes (`outside_cut_images` on `cdrw-empty`, `dvdrw-empty`, then `lin-cuts.sh`), a sparable seed in the `udf_write` fuzz and 10 minutes of it -> X7
- unverified: a write on a sparable volume with a remapped packet (session 1's variant; `packet.rs` says writes follow the remap, no test shows it) -> X7
- unverified: "previous VAT ICB" in the new VAT's header is the old entry's physical block; no other implementation's reading of it was seen -> X7
- unverified: "no whole VAT" is a generic corrupt error; F8 has to tell a cut first burn from damage -> X7
- missing: `BlockTarget::set_len` in `atlas-fs-core` (a VAT image file must end at its VAT; the plan's `end_sector` says where; request in `lane-f.md`) -> F
- missing: deleted name records are never compacted or reused (rewritable and sparable volumes only) -> X7
- unverified: each in-place UDF operation opens and closes the volume and each create looks the name up in the whole folder: not timed against rule 11 -> X7
- unverified: `check` does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- unverified: the sidebar mark keyed by source id is not driven in the app -> Z
- missing: Delete to the bin of a UDF (or FAT, exFAT) volume on Windows needs the user's SID in a `BinContext` the app never builds -> F4
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- missing: renaming a file that has several names is refused, as Julian chose -> Julian e1211150435dc1
- note: `atlas-udf`'s README still says "Read-only" under its limits (stale since X4) -> X7

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 3 (2026-12-12): file data in the physical partition, the VAT check, the cuts

Resumed after session 2 (hand-off committed, worktrees clean; `atlas-udf` `y4-x` at `cfeda48`). No trailer in any commit. Advisor: moment 1 (the order of the six steps; stop-and-ask if the kernel refused data in the physical partition: it did not), moment 3 once; the review found three real gaps, all fixed (below). Details and measurements: the design's "Changes during build" (X7 session 3).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` at `fbd2265`):
- **File data is recorded in the physical partition with long ADs** (partition reference = the physical map); the VAT holds only entries and folder blocks. The kernel (`check-linux.sh udf --expect`: read-only mount with `lastblock`, `udfinfo`, every file compared) is CLEAN on cdr, dvdr, vat-cdr-2.00, vat-bdr-2.60 after one and after two change lists, and on 1000-name images (`x4-x7-many-*`: a table of several blocks below its entry, a folder of nine blocks). Images and script: `X:\disk-atlas-testing\y4-x\x7\out2`, `out3`, `lin-vat.sh`.
- A rewritten folder keeps its virtual blocks (surplus unmapped); a folder's names are read once when it is loaded (no per-create lookup; 1000 creates in 1 ms, asserted under 2 s), compared folded like `Udf::lookup` (found in review: the first version was case-sensitive); `plan` fails `NoSpace` past the partition (it saturated to block 0), `mount_append` refuses a position before the partition; the scan marks the physical partition.
- **`check_append`** (our check for write-once volumes, `write/vat.rs`): tree damage, table entries inside the partition, live virtual blocks mapped and at or below the VAT's entry, no physical block used twice (entries, folder blocks and data), **no data block shared by two files** (found in review), header counts against the walk, unique IDs, link counts; old copies are not a leak. **Control: clean on all seven `mkudffs` and kernel write-once images and on ours after one and two change lists.** Negative controls: six hand-made damages each fail with their own message.
- **Crash cuts** (`tests_vat_check.rs`): Fail, DropSilently and TearSector on cdr, vat-dvdr, vat-bdr-2.60, the disc opening as the old or the new tree **in full** (`verify` exact; found in review: the first judge allowed extra names and proved nothing; it now has negative controls) with the check clean; the sector-granular prefix cuts run the check too.

Gates: `atlas-udf` `cargo test --release --all-features` 56 pass, 6 ignored, doctest 1 pass (401 s) before the review fixes, then `tests_vat*` (10 pass) after; clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean; fmt clean. App (against `atlas-udf` `main` at `fbd2265`, branch rebased on `dev`): `cargo fmt --all --check`, `cargo check --workspace --all-targets`, `cargo clippy -p disk-atlas-lib -p disk-atlas --all-targets --all-features -D warnings` clean, `cargo test -p disk-atlas-lib --lib udf` 5 pass. **Not run this session**: the `udf_write` fuzz, outside images for the sparable and cut cases.

**The VAT row is NOT passing the release bar yet.**

**Fix now (Julian, e1212181111e65): `BlockTarget::set_len` built here, not left to F.** `atlas-fs-core` `main` at `6bf65dd`: `BlockTarget::set_len(len)` (default refuses; `FileTarget` truncates or grows the file, `MemTarget` grows with zeros or cuts; a slice and a device refuse), with tests (grow with zeros, cut then out of bounds, a slice refuses, a file's real length). `atlas-udf`: `AppendPlan::write_image` writes the plan (growing the image first when it reaches past its end) and then sets the length to the plan's last sector, so an image ends at its VAT; test: two plans in a row, each opening without a hint from the image alone (`an_image_written_with_write_image_ends_at_its_vat`). `atlas-udf` `main` fast-forwarded. Gates: `atlas-fs-core` 57 lib tests pass, clippy `--all-targets --all-features` and `--lib` clean, fmt clean; `atlas-udf` clippy both ways clean, `tests_vat` pass; app `cargo check --workspace --all-targets`, clippy, `cargo test -p disk-atlas-lib --lib udf` (5) and `bin_udf` (1) pass. F6's line in `lane-f.md` ("`set_len` ... -> F6") is now done; F6 only uses it (a sparse image writer).

**Open.**
- missing: overwrite, rename and remove on a write-once volume as appends (overwrite: new data and the entry moved to a new place under the same virtual block; remove: the name record dropped from its folder, a link count patched for a file with other names; rename: a remove and an add, a moved folder's parent record and the two parents' link counts) with the check and the cuts on each -> X7
- missing: the 1.50 VAT form (`mount_append` refuses it), `new_volume` for a blank disc (the layout `mkudffs --media-type=cdr|dvdr|bdr` makes, measured first), the `udf_write` fuzz with VAT and sparable seeds and 10 minutes of it, outside cut images for the VAT and the sparable volumes (`outside_cut_images`, then `lin-cuts.sh`) -> X7
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there): Julian's disc check at the end, and OSTA's text on whether it is allowed for a file in the virtual partition was not at hand -> hand-check
- unverified: a write on a sparable volume with a remapped packet (`packet.rs` says writes follow the remap, no test shows it) -> X7
- unverified: "previous VAT ICB" in the new VAT's header is the old entry's physical block; no other implementation's reading of it was seen -> X7
- unverified: "no whole VAT" is a generic corrupt error; F8 has to tell a cut first burn from damage -> X7
- missing: deleted name records are never compacted or reused (rewritable and sparable volumes only) -> X7
- unverified: each in-place UDF operation (X4's writer) opens and closes the volume and each create looks the name up in the whole folder: not timed against rule 11 (fixed and timed for the VAT path only) -> X7
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised -> X7
- unverified: the sidebar mark keyed by source id is not driven in the app -> Z
- unverified: Delete to the bin on a UDF (or FAT, exFAT) volume in the running app: `BinContext` is wired now (`state/sources/writing.rs`; `bin_udf_tests` pass), lane X only saw the old message before F4 reached `dev` -> Z
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- missing: renaming a file that has several names is refused, as Julian chose -> Julian e1211150435dc1

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 4 (2026-12-12): overwrite, rename and remove as appends

Resumed after session 3 (hand-off committed, worktrees clean; `atlas-udf` `y4-x` at `370e65e`). No trailer in any commit. Advisor: moment 1 (scope: the three operations only, with the traps below), moment 3 after the commit; its findings and what came of them are listed under "Moment-3 review" below. Scope was cut on purpose: `new_volume`, the 1.50 form and the fuzz seeds were left for the next session. Details: the design's "Changes during build" (X7 session 4).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` at `9dffebe`):
- **`UdfAppend::{remove, overwrite, rename}`** (`write/vat.rs`). Remove is by `(parent, name)`: the record is dropped from the folder's rewritten bytes (a rewritten folder is compacted: records marked deleted are dropped when it is loaded); a file with other names is written again under the same virtual block with one link less; a file with no name left and an empty folder get their virtual blocks unmapped; link and header counts follow. Overwrite: new data (long ADs in the physical partition, or embedded), the entry again under the same virtual block, the dates given (`patch_entry` takes `NewTimes`). Rename and move: the record moves (own bytes on a move, a rebuilt record for a new name, same target and unique ID), a moved folder's `..` is repointed and both parents' counts change; refused with the list unchanged: a name that exists (folded), a folder into itself or below it, a file with several names (Julian, e1211150435dc1), a node the list already removed. Nodes made by the same list are changed in place (`new_files` is a map by virtual block). Shape published in `lane-f.md` for F8.
- **Tests** (`write/tests_vat_ops.rs`, 8 + 1 ignored): overwrite, remove, rename and a mixed list on cdr, vat-dvdr and vat-bdr-2.60: our `check_append` clean, the tree equal to the steps exactly, nothing below the plan changed; lists in a row; **the cuts through `run_crash_cuts` in Fail, DropSilently and TearSector** with the exact old-or-new judge (negative controls: the judge fails a plan with a step missing); refusals leave the list as it was (a follow-up list plans clean); staged nodes; a file with two names (a test-only hard link): rename refused, one name removed keeps the other with its bytes, the last removed takes the file. **Kernel** (`lin-vat.sh`: read-only mount with `lastblock`, `udfinfo`, every file against the expectation) CLEAN on the 12 engine-written images (`X:\disk-atlas-testing\y4-x\x7\out4`, 3 media x overwrite, remove, rename, mixed).
- Gates: `atlas-udf` `cargo test --release --all-features` 66 pass, 7 ignored (529 s, before the review fixes; after them `--lib tests_vat` 19 pass, 4 ignored, and clippy and fmt again), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean; app: `cargo fmt --all --check` clean, `cargo check --workspace --all-targets` clean, `cargo test -p disk-atlas-lib --lib udf` 5 pass. Not run: the app's clippy and `cargo test --workspace` (no app code changed; `lane-f.md` and the design are the only edits here).
- **Rule 11 measured, and it fails** (`tests_ops::creating_many_files_is_not_quadratic`, ignored until fixed): the in-place writer (X4's, rewritable and sparable volumes) took 0.05 s for 300 creates and **2 s for 2400**: 8 times the files, 42 times the time. **The cause is not isolated**: the name lookup through the reader in the whole folder is one suspect, `append_fid`'s folder read another, and `alloc_entry`'s search from the far end of the partition (entries come from there) a third that is quadratic on its own. Time the three first; a name cache alone may not fix it. The VAT path was timed in session 3 (1000 creates in 1 ms).

**Not done, deliberately** (advisor: cut the scope): `new_volume`, the 1.50 VAT form, the `udf_write` fuzz with VAT and sparable seeds and its 10 minutes, outside cut images (for the sparable volumes `outside_cut_images` on `cdrw-empty` and `dvdrw-empty` then `lin-cuts.sh` is still to run).

**Moment-3 review** (advisor, after the first commit) and what came of it:
- **A refused operation still made the plan rewrite a folder** (every refusal path loaded a folder into the change list, and every loaded folder was written again with a new modified date: sectors burnt on an irreversible disc for nothing; `lane-f.md` promised F8 the opposite). Fixed: `Dir.dirty`, set where names, counts or a `..` record change, and `plan` skips the rest. Test `a_refusal_writes_nothing` (a list of refusals plans as long as the empty list, and a list with refusals among real steps as long as the same list without them), **with a negative control** (the skip switched off: the test fails).
- **The cut images can be checked outside, through the documented recovery.** On a VAT disc the replay is the next append: an empty change list puts a fresh VAT after the torn tail. Every cut of every scenario on every medium, in all three modes, is now recovered that way inside the judge (the recovered disc is the same old or new tree, our check clean), and for `Fail` the recovered images were dumped and the **kernel (read-only mount with `lastblock`, `udfinfo`, every file against the expectation) is CLEAN on 87 of 87** (`y4-x\x7\out5`, `out5.log`). The kernel still cannot open a cut disc itself (it looks for the VAT at the last block it is told); recovery is what F8 does after a cut burn, and it is now tested.
- The relinked form (a file with two names, then one name removed: the entry written again with one link less) is seen by the kernel on all three media: CLEAN (`out6`).
- The rule-11 cause was written as a fact and is reworded above to "not isolated".

**The VAT row is NOT passing the release bar yet** (no fuzz over the VAT writer, no new volume, no 1.50 form).

**Open.**
- missing: the `udf_write` fuzz target reaching the VAT writer (`mount_append` with create, overwrite, rename, remove on a hostile disc) and a sparable seed, then 10 minutes of it in WSL -> X7
- missing: `new_volume` for a blank disc (measure what `mkudffs --media-type=cdr|dvdr|bdr` lays down first: `udf/desc/` has the descriptor positions), and the 1.50 VAT form (`mount_append` refuses it) -> X7
- missing: the in-place writer's create path is superlinear (rule 11 failure above, cause not isolated: time the folder lookup, `append_fid`'s folder read and `alloc_entry`'s search first); the ignored test in `tests_ops.rs` is the proof, take its ignore off when it passes -> X7
- unverified: outside cut images for the sparable volumes (`outside_cut_images` on `cdrw-empty`, `dvdrw-empty`, `lin-cuts.sh`; the VAT ones are done) and a write on a sparable volume with a remapped packet (`packet.rs` follows the remap; no test shows it) -> X7
- unverified: "previous VAT ICB" in the new VAT's header is the old entry's physical block; no other implementation's reading of it was seen -> X7
- unverified: "no whole VAT" is a generic corrupt error; F8 has to tell a cut first burn from damage (an existing variant, not a new one in `atlas-fs-core`) -> X7
- missing: deleted name records and freed virtual blocks are never reused on the in-place volumes (the VAT path drops deleted records when it rewrites a folder; its table never shrinks and an unmapped virtual block is not reused) -> X7
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised -> X7
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there) -> hand-check
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- unverified: the sidebar mark keyed by source id is not driven in the app; Delete to the bin on a UDF volume in the running app -> Z
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- missing: renaming a file that has several names is refused, as Julian chose (removing one name works) -> Julian e1211150435dc1

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 5 (2026-12-12): rule 11 fixed, the fuzz bar met

Resumed after session 4 (worktrees clean, hand-off committed; `atlas-udf` `y4-x` at `9dffebe`). No trailer in any commit. Advisor: moment 1 (scope: rule 11, the fuzz target, its seeds and both runs; `new_volume` and the 1.50 form stay open), moment 3 after the commit. Details: the design's "Changes during build" (X7 session 5).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` at `8d5103c`):
- **Rule 11 on the in-place writer, isolated and fixed.** Timed per phase (2400 creates, 1.29 s): the name check before each create took **1.23 s**; `alloc_entry` 0.0006 s, `append_fid` 0.008 s, the commit 0.056 s. The check was `Udf::lookup`, a walk of the whole folder with an allocation per name, per create. Now `UdfWrite` keeps the folded names of the folders a run of creates went through (`State::names`, a map by folder, at most 64 folders): built once per folder, `begin` clears it for every operation but a create, a create keeps it and adds its name only when it succeeded (an early error leaves it empty). Measured after: **300 creates 0.015 s, 4800 creates 0.305 s** (16x the files, 20x the time; before: 8x the files, 42x the time). Files that own data blocks (the 16-byte files of `many_files` lie inside their entries and never touched the data search): `creating_many_files_with_data_is_not_quadratic` (3000-byte files on `cdrw-empty`, 150 against 1200 creates, within 3x of linear): the data search and `alloc_entry` are not quadratic in that range. **But a folder that grows beside such files fails at some count between 1200 and 1600 names with data ('an entry whose descriptor spans more than one sector'): the data allocation takes the block next to the folder's last extent, so every growth of the folder is a new extent, and the extents no longer fit the entry** (see Open). Negative control of the name cache: with `state.names.clear()` removed from `begin` the cache test fails. The ignored test is on, with 4800 against 300 and a limit of 48x the small time plus 0.5 s; `the_name_cache_follows_every_operation` (a folded duplicate, a name freed by remove and taken again, a rename out and in, a second folder, check clean).
- **`udf_append`** (`fuzz/fuzz_targets/udf_append.rs`): the VAT writer on damaged discs (cdr, dvdr, vat-cdr-2.00, vat-bdr-2.60 padded to 64 MiB; descriptor damage with or without the tag put right; 24 operations: create, folder, remove, rename, overwrite). Asserts: every plan chunk lies in `[first, end)` whatever the damage, the plan writes (a failed write is a panic), no sector below `first` differs from what the damage left, and on an undamaged disc `check_append` is clean after the plan. **Negative controls**: the header's file count one too high -> the empty input panics at the clean-check; the plan starting one sector early -> `plan()` refuses with "gap or overlap" (the library's own validation, so the chunk assertion is not what catches that one). A first run crashed on the seed `damage-0`: a bug of the target (it counted its own damage patches as plan writes), fixed by comparing against a snapshot taken after the damage. **10 minutes: 137 178 runs, no finding.** `udf_write` got the sparable volumes (`cdrw-empty`, `dvdrw-empty`) and seeds for them (`fuzz/make_seeds.py` writes both targets' hand-made seeds; `fuzz/seeds` is ignored by git): **10 minutes: 17 395 runs (the 64 MiB images make it slow), no finding.** A separate target closes "the `udf_write` fuzz target reaching the VAT writer".
- **Outside cut images for the sparable volumes**: `outside_cut_images` now covers `cdrw-empty` and `dvdrw-empty` (filters `ATLAS_UDF_OUTSIDE_IMAGE`, `ATLAS_UDF_OUTSIDE_ONLY`; 3 cut points per mode): create-blocks-and-a-byte, overwrite-grow, remove-file, 2 modes, 2 media = 36 images, **the kernel (`lin-cuts.sh` form, read-only mount and the expectation) is CLEAN on 36 of 36** (`y4-x\x7\out7`, `lin-cuts7.log`; the images are deleted, 2 GB).
- Gates: `atlas-udf` `cargo test --release --all-features` 69 pass, 8 ignored (527 s, after the cache change; the data test and the seed-script note came after, run on their own), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean (the fuzz crate separately). The app (code unchanged; `main` moved): `cargo check --workspace --all-targets` clean, `cargo test -p disk-atlas-lib --lib udf` 5 pass.

**Moment-3 review** (advisor, after the first commit and the fast-forward; it came late) and what came of it: (1) the entry claimed the sparable cut images with 3 of 5 operation kinds: create-folder, rename and move were added, 72 of 72 clean now. (2) the sparable `udf_write` seeds were not shown to reach the writer: traced, they do. (3) rule 11 covered only the name check: the data path was timed with files that own blocks (linear) and **that found a real limit** (a folder of more than about 1300 names with data fails), now an Open item. (4) the pick byte of `udf_append` is skipped while the tree has no names, so the seeds' layouts drift: the script says so, the target was left as it was so the 10 minutes still stand. (5) the cache has a negative control now. (6) `append_fid` reads the folder's entry and extent list, not its records: reworded below.

**Not done** (advisor: cut the scope): `new_volume` (a blank disc's layout is still to be measured from `mkudffs --media-type=cdr|dvdr|bdr`) and the 1.50 VAT form. **The VAT row is NOT passing the release bar** until `new_volume` and the 1.50 form are done (they are what F8's blank discs need).

**Open.**
- missing: `new_volume` for a blank disc (measure what `mkudffs --media-type=cdr|dvdr|bdr` lays down first: `udf/desc/` has the descriptor positions), and the 1.50 VAT form (`mount_append` refuses it) -> X7
- unverified: a write on a sparable volume with a remapped packet (`packet.rs` follows the remap; no test shows it) -> X7
- unverified: "previous VAT ICB" in the new VAT's header is the old entry's physical block; no other implementation's reading of it was seen -> X7
- unverified: "no whole VAT" is a generic corrupt error; F8 has to tell a cut first burn from damage (an existing variant, not a new one in `atlas-fs-core`) -> X7
- missing: freed virtual blocks of the VAT path are never reused (its table never shrinks); deleted name records on the in-place volumes are never compacted or reused (the VAT path drops them when it rewrites a folder) -> X7
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised -> X7
- missing: a folder that grows beside files with data ends with more extents than its entry holds: 1200 files of 3000 bytes in one folder pass, 1600 fail with 'an entry whose descriptor spans more than one sector' (the data search takes the block next to the folder's last extent first). Fix: grow the folder into a new contiguous run when the extents run out (the records are sealed for the new place), or reserve room ahead of it; then raise the count in `creating_many_files_with_data_is_not_quadratic` -> X7
- unverified: the in-place create path is linear in the name check (4800 creates 0.3 s); each operation still opens and closes the volume, and `append_fid` reads the folder's entry and extent list per create (0.008 s for 2400 creates): a folder of 100 000 names was not timed -> X7
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there) -> hand-check
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- unverified: the sidebar mark keyed by source id is not driven in the app; Delete to the bin on a UDF volume in the running app -> Z
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- missing: renaming a file that has several names is refused, as Julian chose (removing one name works) -> Julian e1211150435dc1

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Requests from lane F (F7, 2026-12-13)

- **The append plan and the media's write unit (for X7's `AppendPlan`).** F7's emulated drive pads the last write unit when it flushes (DVD±R 16 blocks, BD-R 32; MMC-6 as read, not measured), so a SYNCHRONIZE CACHE before `commit_sector` at an unaligned address moves the next writable address and the VAT lands at the padded address. Please make the plan's `commit_sector` and `end_sector` multiples of the media's unit (a `mount_append` input `unit: u32`, 1 for CD, 16 for DVD, 32 for BD; pad with zeros before the VAT), or tell F7 to skip the mid-plan flush on sequential media. Detail: `lane-f.md`, "F7's question on the plan". Also useful to F8: `new_volume` (not built).
- **Answered (F7, 2026-12-13): `UdfAppend::with_write_unit(16 | 32)` is on `atlas-udf` `main` at `5d8893f`** (commit starts on a unit, VAT table in blocks of its own, zeros between it and the VAT entry, the entry the last sector of a unit; default 1 = the old plan). `y4-x` (at `1c0df60`, `new_volume`) must be rebased onto `main` before X's next fast-forward (the change is in `src/write/vat.rs`: a `unit` field, `to_unit`, the builder, one test in `tests_vat.rs`). `new_volume`'s first plan must take the same unit (a blank DVD or BD burn goes through the same flush). Julian (e12131405075ac): "Leave new_volume to X7".

## X7: UDF write-once and sparable, session 6 (2026-12-13): the 1.50 VAT form

Resumed after session 5 (worktrees clean, hand-off committed; `atlas-udf` `y4-x` at `8d5103c`). No trailer in any commit. Advisor: moment 1 (order: the 1.50 form first and committed, then `new_volume`; check the 1.50 layout against the dump) and moment 3 after the first commit (it came after the commit, as in earlier sessions); the review found a gap in tests and the fuzz, closed below. The session spent its budget on reading and the 1.50 form: **`new_volume` was not started** (the advisor agreed: do not start it without room to finish it).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` at `90ca58f`):
- **`mount_append` and the plan write the 1.50 VAT form**: a plain FE of file type 0, the table then the 32-byte identifier (kept from the VAT being replaced) and the previous VAT; no header, so no counts; a volume with extended entries and a 1.50 table is refused. The reader keeps the identifier in `Vat.header`. Details: the design's "Changes during build" (X7 session 6).
- **Checks**: `vat-cdr-1.50` is in every write-once test list (append, cuts through `run_crash_cuts` in all three modes with the exact judge, overwrite/rename/remove/mixed, the many-names case whose table is several blocks, `write_image`); negative control: an identifier damaged with the tag resealed is not a VAT, the undamaged image opens. **Kernel CLEAN on 37 of 37** engine-written 1.50 images (`y4-x\x7\out8k` and `out9k`, `lin-vat.sh`), the many-names one included. **Fuzz** `udf_append` with the 1.50 volume: 138 556 runs in 621 s, no finding (`fuzz-append6.log`).
- Docs: README (both VAT forms; "not yet": new volumes), the shape note in `lane-f.md` (`mount_append` takes both forms).

Gates: `atlas-udf` `cargo test --release --all-features` 71 pass, 8 ignored, doctest 1 pass (431 s, run before the last test-list edits; then `tests_vat` 19 pass and `tests_disc` 11 pass after them); clippy `--all-targets --all-features -D warnings` clean, fmt clean (the `--lib` no-features clippy ran before the commit; no library code changed after it). The app is unchanged: `cargo check --workspace --all-targets` clean against `main` at `90ca58f`.

**The VAT row is NOT passing the release bar yet**: `new_volume` (a blank disc) is missing.

Carried items of the prompt, mapped: the X4 ones (deleted records, rule 11 of the in-place path, FID tag locations, the mirror and second integrity descriptor) are session 5's Open items below; "overwrite, rename and remove as appends", "the 1.50 VAT form", "the `udf_write`/VAT fuzz" and "outside cut images for the VAT volumes" are **done** (sessions 4 and 5 and above); the in-place superlinear create is **fixed** (session 5); "cut images for the sparable volumes" are **done** (session 5: kernel CLEAN 72 of 72). The other lines of `open-items.jsonl` for X7 are earlier copies of these.

**Open.**
- missing: `new_volume` for a blank disc: the layouts are dumped (`y4-x\x7\layout-{cdr,dvdr,bdr}.txt`, `layout.py`; compare field by field against the truncated `udf\vat-*.img`, masking time stamps, uuid and CRCs; gaps are explicit zero chunks because write-once media is written in order); build, then `udfinfo`, a kernel mount with `lastblock`, `check_append`, one `mount_append` plan on top and the kernel again; a cut of a **first** burn must report an unfinished disc (an existing error variant), not damage -> X7
- unverified: **the write unit**: do a plan's end and its VAT sit on the media's write unit (CD, DVD 16-sector ECC block, BD 32-sector cluster; the truncated `mkudffs` images end on one, the VAT its last sector) as a drive requires? Decides a parameter shared by `new_volume` and the appends; publish it in `lane-f.md` with the plan's shape. Check before `new_volume` -> X7
- unverified: a write on a sparable volume with a remapped packet (`packet.rs` follows the remap; no test shows it) -> X7
- unverified: "previous VAT ICB" in the new VAT's header (and the 1.50 tail) is the old entry's physical block; no other implementation's reading of it was seen -> X7
- unverified: "no whole VAT" is a generic corrupt error; F8 has to tell a cut first burn from damage (an existing variant, not a new one in `atlas-fs-core`) -> X7
- missing: freed virtual blocks of the VAT path are never reused (its table never shrinks); deleted name records on the in-place volumes are never compacted or reused -> X7
- missing: a folder that grows beside files with data ends with more extents than its entry holds (1200 files of 3000 bytes in one folder pass, 1600 fail with 'an entry whose descriptor spans more than one sector'); fix: grow the folder into a new contiguous run when the extents run out (records sealed for the new place), then raise the count in `creating_many_files_with_data_is_not_quadratic` -> X7
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised; a folder of 100 000 names was not timed (each in-place operation opens and closes the volume) -> X7
- missing: `atlas-udf`'s CHANGELOG has no entry for the writers (it stops at 26.0.2-a) -> Z (the release text)
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there) -> hand-check
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- unverified: the sidebar mark keyed by source id is not driven in the app; Delete to the bin on a UDF volume in the running app -> Z
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- missing: renaming a file that has several names is refused, as Julian chose (removing one name works) -> Julian e1211150435dc1

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 7 (2026-12-13): `new_volume`, the write unit, unfinished discs

Resumed after session 6 (both worktrees clean, `atlas-udf` `y4-x` at `90ca58f`; `out9`/`out9k` are session 6's own kernel runs, written before its commit, so nothing was left half done). No trailer in any commit. Advisor: moment 1 (scope: `new_volume` only; the write unit read from `atlas-optical` first, as two parameters; compose from `mount_append`; byte-equal test against `mkudffs`; capacity images; first-burn cut judge) and moment 3 before the final commit, **which found a real bug of the first version** (the commit started in the middle of a write unit: the emulated drive pads a partly written unit when it is flushed and then refuses the commit; fixed, and the fuzz target now asserts it) and four narrower gaps (1.50 VAT as damage, the revision hidden by the byte-equal mask, CD-R's 300-sector first track, the fuzz never using a unit). Lane F landed the same write-unit builder on `atlas-udf` `main` (`5d8893f`, `with_write_unit`) while this session was on it: rebased, theirs kept. Facts and measurements: the design's "Changes during build" (X7 session 7).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` after the last commit):
- **`new_volume`** (`write/new_volume.rs`): a blank CD-R, DVD-R or BD-R volume as one `AppendPlan` from sector 0 (VRS, main and reserve descriptor sequences, LVID, anchor, FSD, root, the first VAT as the last sector of a write unit; gaps written as zeros), `BlankVolume::open` (the new volume mounted from memory through `mount_append`) and `AppendPlan::then`: a first burn is `blank.plan.then(changes.plan())`. **Byte-equal to `mkudffs`** on `vat-cdr`, `vat-dvdr`, `vat-bdr` but for the tag checksum and CRC, times, the volume set id and the implementation identifiers (control: another label differs). Capacity: only the PD length and the LVID's free and size depend on the disc (measured on images of real size).
- **The write unit**, from `atlas-optical`'s `Media::blocking()` (CD-R 1, DVD 16, BD 32): `UdfAppend::with_write_unit` (lane F's builder; the commit starts on a unit and the plan ends on one, the VAT entry its last sector; a cut at every sector of the plan opens the old disc; `new_volume`'s plan commits on its last unit too). `BlankMedia::min_track()` is separate (a CD-R's first track is 300 sectors, which is no unit). Published in `lane-f.md`. Test `commit_on_unit` (the first commit chunk of the stream is a multiple of the unit) fails with the first version, negative control in the design note.
- **Unfinished discs**: `is_unfinished_disc` / `UNFINISHED_DISC` (an existing `Error::Unsupported`, no new variant): whole volume structures and no file entry of type 248 near the last sector. Cut judge at every sector of a first burn on all three media: before the anchor not UDF, anchor to first VAT unfinished, from the first VAT the empty volume and at the last sector the whole tree, our check clean on each; a VAT that is damaged stays `Corrupt` (control).
- **Kernel CLEAN on 12 of 12** engine-written new-volume images (`y4-x\x7\out10`, `lin-out10.log`: blank, files, files and a second change list, cut first burn recovered by an empty append; CD-R, DVD-R, BD-R), `udfinfo` reads each. This closes lane F's carried item (the kernel and `udfinfo` on a unit-aligned plan): the DVD-R and BD-R images, blank, with files and with a second change list, are unit-aligned plans through `with_write_unit` (16 and 32), re-run on the rebased code.
- **Fuzz**: `udf_append` picks a unit of 1, 16 or 32 from its volume byte and asserts the commit and the end of the plan sit on it: **164 096 runs in 621 s, no finding** (`fuzz-append7b.log`, on the merged code; an earlier run on my own padding, 167 241 runs, found nothing either); negative control: with the commit's lead padding removed the target crashes in under 90 seconds (`fuzz-ctl7.log`). The builder reads no disc byte, so `new_volume` has no fuzz target.
- Gates: `atlas-udf` `cargo test --release --all-features` 78 pass, 9 ignored, doctest 1 pass (349 s, on the rebased code); clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean; fmt clean (the fuzz crate too). `atlas-udf` `main` is at `1cae174` (fast-forwarded). The app (code unchanged): `cargo check --workspace --all-targets` clean, `cargo test -p disk-atlas-lib --lib udf` 5 pass. The app shows an `Unsupported` mount error as it is (no special case): F8 must call `atlas_udf::is_unfinished_disc` to say "unfinished disc".

- **Fixed on Julian's "Fix now" (e1213153929115):** `atlas-udf`'s CHANGELOG has an "Unreleased (Y4: the writers)" entry for the writers, `new_volume`, the write unit and the unfinished-disc answer (`atlas-udf` `main` at `139f6e0`). The release version number and date are Z's.

**The VAT row passes the release bar** (engine, on images and the emulated drive's rules): every operation kind (create file, create folder, overwrite, rename and move, remove) and a new volume leave an image our `check_append` and the kernel (read-only mount with `lastblock`, `udfinfo`) both pass; a crash cut at every sector of each operation kind (and of a first burn) opens the disc as the old or the new tree, the check clean; the `udf_append` fuzz ran 10 minutes (twice this lane) with no finding; reading back gives exactly the files written. What is **not** the bar and stays open is below (hand-checks on Windows and a real burner; the app's drive is F8's).

**Open.**
- unverified: a VAT whose tag checksum or identifier bytes are damaged cannot be told from a sector that was never written: the disc reads as unfinished, not damaged -> F8
- unverified: a **torn VAT sector** in a first burn (a prefix of the sector written) reads as damage, not unfinished (its tag verifies); the cut judge is whole sectors -> F8
- unverified: new volumes for other UDF revisions than the `mkudffs` default per medium (CD-R and DVD-R 2.01, BD-R 2.50) are not built; the UDF 1.50 form for a blank disc is not built -> X7
- unverified: the write unit as a real drive wants it is the emulated drive's `blocking()`; no real burner was asked -> hand-check
- unverified: a write on a sparable volume with a remapped packet (`packet.rs` follows the remap; no test shows it) -> X7
- unverified: "previous VAT ICB" in the new VAT's header (and the 1.50 tail) is the old entry's physical block; no other implementation's reading of it was seen -> X7
- missing: freed virtual blocks of the VAT path are never reused (its table never shrinks); deleted name records on the in-place volumes are never compacted or reused -> X7
- missing: a folder that grows beside files with data ends with more extents than its entry holds (1200 files of 3000 bytes in one folder pass, 1600 fail with 'an entry whose descriptor spans more than one sector'); fix: grow the folder into a new contiguous run when the extents run out, then raise the count in `creating_many_files_with_data_is_not_quadratic` -> X7
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> X7
- unverified: a metadata partition whose mirror holds its own copy, a second integrity descriptor in the extent and the "metadata partition full" message are refused or written, not exercised -> X7
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised; a folder of 100 000 names was not timed (each in-place operation opens and closes the volume) -> X7
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there) -> hand-check
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- unverified: the sidebar mark keyed by source id is not driven in the app; Delete to the bin on a UDF volume in the running app -> Z
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- missing: renaming a file that has several names is refused, as Julian chose (removing one name works) -> Julian e1211150435dc1

```
NEXT: X7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X7 -Resume) -- a short correctness session on the Open items owned by X7 (the folder that outgrows its entry's extents, a remapped packet on a sparable write, the FID tag-location rule in `check`, other revisions for new volumes); the VAT row itself passes. If the manager judges those not worth a session, X5 is next in the lane order.
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 8 (2026-12-13): a folder that outgrows its entry, the entry's own descriptor room, a remapped packet written

Resumed after a session that ended without a hand-off. Found: the app worktree clean (session 7's hand-off is on `dev`); `atlas-udf-y4x` with **uncommitted work** (the folder move in `ops.rs`, new tests in `tests_ops.rs`) and **`tests_ops.rs` damaged** (a stray paste had put 13 lines of another hunk in front of the SPDX header and the file was cut off mid-test at the end). Kept the engine change, removed the 418 stray bytes, rebuilt the missing test tail, committed. No trailer in any commit. Advisor: moment 1 after the first commit (it asked for more images, the name-cache and L_EA checks, the kernel on moved images, the full gate; I had committed first, as in earlier sessions) and moment 3 after the commits again (it found the overwrite site still on the old limit and told me to use the admin runner and give the Open items real owners). Details: the design's "Changes during build" (X7 session 8).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` at `f2e8c52`):
- **A folder whose entry has no room for another extent moves to one new run** (X7's carried "a folder that grows beside files with data" item): all its bytes, deleted records too, plus the new record, sealed for the new place; the new run is flushed in the bitmap, the entry rewritten (the commit), the old blocks go back. 1200 names with data passed before, 1600 failed; 2400 now (`creating_many_files_with_data_is_not_quadratic` is 300 against 2400 and passes).
- **The descriptor room is the entry's own**: `max_ads_at(loc, long)` reads the entry's tag (176 or 216 bytes of header) and its L_EA; used by the folder's growth and by an overwrite's new extents (the old `max_ads` counted 176 for every entry). `hd201` writes extended entries, `hd102` and `win201` plain ones: both seen in `an_entrys_descriptor_room_follows_its_own_header`.
- **A remapped packet is written**: `a_write_into_a_remapped_packet_lands_in_its_spare` (a sparing-table entry for the packet that holds a file's entry; a rename writes the same sectors the unmoved control writes, in the spare; the original stays zeros; read back through the table).
- **Tests added**: the move on `hd201-512`, `hd102-512`, `hd201-2048`, `win201`, then on the same mount a rename of a name made before the move and two removes, check, remount, every name read back; the create that moves the folder cut at every write in `Fail`, `DropSilently` and `TearSector` on two images (`cut_one` is the old cut loop's body, so every in-place cut test runs through it); `win250`'s small metadata partition fills first (`a_full_metadata_partition_is_refused_and_leaves_the_volume_clean`: NoSpace, check clean, every earlier name reads back; this is the "metadata partition full" message exercised).
- **Outside checkers**: **kernel CLEAN on 4 of 4** moved images (`y4-x\x7\out11`, `lin-out11.log`, 372 to 1380 names read back; `outside_images_after_a_folder_move` writes them); two 512-byte ones as `x7-fullfolder-hd{102,201}-512.vhd` in `y4-queue`, **chkdsk CLEAN on both** (admin runner `e1213161228264`, reports `x7-fullfolder-hd{102,201}-512.report.txt`; "UDF version 1.02" read-only attach; the 5 failures of that run are other lanes' images).
- **Docs**: the design note, `atlas-udf`'s CHANGELOG (the folder move; the "not yet" line about 1,300 names is gone).

Gates: `atlas-udf` `cargo test --release --all-features` 82 of 83 on the first full run (307 s; the one failure was my new remapped-packet test comparing bytes that carry a time stamp: made to compare the changed sectors, 3 runs pass), then `write::tests_ops`, `write::tests_sparable`, `write::tests` 34 pass after the overwrite change, doctest 1 pass; clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean. App (code unchanged): `cargo check --workspace --all-targets` clean at `f2e8c52`, `cargo test -p disk-atlas-lib --lib udf` 5 pass.

**The release bar for the UDF in-place writer and the VAT row stays as session 7 left it (passing).** What is left is hardening of cases no test or image shows failing; one `decide` went to Julian (`e1213161239b09`) and he answered **move them to the Y5 candidates**: they are a line of `roadmap.md` now (owner `Julian e1213161239b09`: the gate does not take "Y5 candidates" as an owner).

**Open.**
- unverified: a VAT whose tag checksum or identifier bytes are damaged cannot be told from a sector that was never written: the disc reads as unfinished, not damaged -> F8
- unverified: a **torn VAT sector** in a first burn (a prefix of the sector written) reads as damage, not unfinished (its tag verifies); the cut judge is whole sectors -> F8
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- unverified: the write unit as a real drive wants it is the emulated drive's `blocking()`; no real burner was asked -> hand-check
- unverified: "previous VAT ICB" in the new VAT's header (and the 1.50 tail) is the old entry's physical block; no other implementation's reading of it was seen -> hand-check
- unverified: the write into a remapped packet is engine-only (a rename on the cdrw fixture); the kernel was not run on a written spare -> hand-check
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there) -> hand-check
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- unverified: the sidebar mark keyed by source id is not driven in the app; Delete to the bin on a UDF volume in the running app -> Z
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> Julian e1213161239b09
- unverified: a metadata partition whose mirror holds its own copy and a second integrity descriptor in the extent are refused or written, not exercised; the folder move on a 2.50+ volume with a metadata partition is not (`win250` fills before its entry's extents run out; the single new run could also be refused on a fragmented metadata partition with free space) -> Julian e1213161239b09
- unverified: the L_EA term of `max_ads_at` (an entry another system gave extended attributes) is not exercised: no image has them -> Julian e1213161239b09
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised; a folder of 100 000 names was not timed (each in-place operation opens and closes the volume) -> Julian e1213161239b09
- unverified: new volumes for other UDF revisions than the `mkudffs` default per medium (CD-R and DVD-R 2.01, BD-R 2.50) are not built; the UDF 1.50 form for a blank disc is not built -> Julian e1213161239b09
- unverified: a write on a sparable volume with a remapped packet **of the sparing table's own tables or of a second remap** (only one remap, index 0, is tested) -> Julian e1213161239b09
- missing: renaming a file that has several names is refused, as Julian chose (removing one name works) -> Julian e1211150435dc1

```
NEXT: X5 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X5)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X7: UDF write-once and sparable, session 8, continued (2026-12-13): Fix now, deleted records and freed virtual blocks

Julian's gate event `e12131614117b7` ("Fix now") named the `missing` line I had moved to the Y5 candidates; the gate takes only a later unit or `Julian <id>` for `missing` and also refuses "Y5 candidates" as an owner for `unverified`. Fixed the `missing` item; the `unverified` ones are back on `Julian e1213161239b09` (his answer there: move them to the Y5 candidates, a line of `roadmap.md`). No trailer in any commit. Advisor: moment 3 after the commit, then these changes (its points 1 to 3 are in; 4, the fuzz reach, is an Open line).

Done (engine, `atlas-udf` `y4-x`, fast-forwarded into `main` at `a885622`):
- **Deleted name records are given back (in place).** A folder that has to grow and holds deleted records for at least a block and a quarter of its length is rewritten without them into one new run, by the same crash-safe move as the folder that outgrows its extents (`relocate_folder`: new run written and flushed in the bitmap, the entry rewritten as the commit, the old blocks returned). A hint per folder (`State.deleted`) keeps the cost per operation constant (one scan of a folder per session at its first growth, raised by removes and renames). Records that must not cross a sector keep the minimal deleted record before them. An embedded folder drops its deleted records when the new one would not fit. A folder whose records do not fill it (another system's) and a NoSpace on the new run both fall back to the old growth and reset the hint.
- **Freed virtual blocks are used again (VAT).** The table's unused entries as the change list found them are the first virtual blocks new files and folders take (`new_virtual` returns the blocks; ones freed by the same list are not reused in it). VAT folders are rewritten whole, so they never held deleted records.
- **Checks**: 300 rounds of 20 creates and 20 removes (and a rename) in a folder of 20 live names stay under 20 000 bytes on five images, **334 760 bytes without compaction** (negative control); the roots of `win201`, `hd102-512`, `hd201-512` and `win250` (folders other tools made) the same; the free space after 400 rounds is the one after 40; an embedded folder stays under 400 bytes; the create that compacts is cut at every write in all three modes on three images (found by running creates until one drops the deleted bytes); the VAT table is the same length after create, remove and create again on four write-once images (22, 22, 22; **34 without reuse**, negative control).
- **Outside checkers**: **kernel CLEAN on 15 of 15** engine-written images (`y4-x\x7\out12` 8 and `out13` 7, `lin-out12.log`, `lin-out13.log`: churn in a folder of its own on four volumes, churn in the root of three volumes other tools made, four VAT volumes after create, remove, create); **chkdsk CLEAN on 2 of 2** (`x7-churn-hd{102,201}-512.vhd`, admin job `e1213163357683`); the root of a `mkudffs` volume compacted (`x7-churnroot-hd102-512.vhd`, `e121316531267f`) is **CLEAN** too, 3 of 3. **Fuzz** (WSL, 10 minutes each, no finding): `udf_append` 147 240 runs in 621 s, `udf_write` 37 306 runs in 621 s with `MAX_OPS` raised from 24 to 64 so a run can reach a compaction (run before the last small change: the fall-back arms and the hint reset; the arms have tests, the fuzz was not re-run).
- Docs: design note (5), CHANGELOG, `roadmap.md` (the Y5 line no longer names these two).

Gates: `atlas-udf` `cargo test --release --all-features` 89 pass, 12 ignored, doctest 1 pass (313 s, on the final code), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean.

**Open.**
- unverified: neither fuzz target is shown to reach a compaction or a hole reuse (no reach control run); the cut tests and the churn tests are what cover them -> Julian e1213161239b09
- unverified: a VAT whose tag checksum or identifier bytes are damaged cannot be told from a sector that was never written: the disc reads as unfinished, not damaged -> F8
- unverified: a **torn VAT sector** in a first burn (a prefix of the sector written) reads as damage, not unfinished (its tag verifies); the cut judge is whole sectors -> F8
- unverified: the optical guard (`write_offer` and `write_target` return `None` for an optical disk) has no test -> F8
- unverified: the write unit as a real drive wants it is the emulated drive's `blocking()`; no real burner was asked -> hand-check
- unverified: "previous VAT ICB" in the new VAT's header (and the 1.50 tail) is the old entry's physical block; no other implementation's reading of it was seen -> hand-check
- unverified: the write into a remapped packet is engine-only (a rename on the cdrw fixture); the kernel was not run on a written spare -> hand-check
- unverified: how Windows reads data recorded through long ADs into the physical partition (no write-once image mounts there) -> hand-check
- unverified: no Windows 2.60 volume and no `mkudffs` 2.50 or 2.60 volume with a metadata partition -> hand-check
- unverified: the sidebar mark keyed by source id is not driven in the app; Delete to the bin on a UDF volume in the running app -> Z
- unverified: `check` (in-place) does not verify FID tag locations, the head-in-one-sector rule or the multiple-of-4 implementation-use length of records other systems made (any new rule run first against every reference volume as a control) -> Julian e1213161239b09
- unverified: a metadata partition whose mirror holds its own copy and a second integrity descriptor in the extent are refused or written, not exercised; the folder move and the compaction on a 2.50+ volume with a metadata partition are tested on `win250`'s root only (its metadata partition fills before a folder outgrows its extents; the single new run could also be refused on a fragmented one with free space) -> Julian e1213161239b09
- unverified: the L_EA term of `max_ads_at` (an entry another system gave extended attributes) is not exercised: no image has them -> Julian e1213161239b09
- unverified: a file larger than about 114 GB needs more long ADs than one entry holds (the plan fails cleanly); not exercised; a folder of 100 000 names was not timed (each in-place operation opens and closes the volume) -> Julian e1213161239b09
- unverified: new volumes for other UDF revisions than the `mkudffs` default per medium (CD-R and DVD-R 2.01, BD-R 2.50) are not built; the UDF 1.50 form for a blank disc is not built -> Julian e1213161239b09
- unverified: a write on a sparable volume with a second remap, or a remap of the sparing table's own packets (only one remap, index 0, is tested) -> Julian e1213161239b09
- missing: renaming a file that has several names is refused, as Julian chose (removing one name works) -> Julian e1211150435dc1

```
NEXT: X5 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X5)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X5: F2FS reader, `atlas-f2fs` (2026-12-13), done
The previous session of X5 left nothing (no crate, no entry, no stash; every sibling worktree clean). Built from scratch. Advisor: moment 1 after the reading, moment 3 before the entry; its points (a 20 GB test buffer, the folder stream's contract, which read paths the fixtures really exercise, the fuzz numbers, fscrypt) are in. No trailer in any commit.

Done (new crate `atlas-f2fs`, GPL-3.0-or-later, 26.1.0-a, worktree `atlas-f2fs-y4x` on `y4-x`, fast-forwarded into `main` at **`e608b5b`**; no `unsafe`, no app dependency):
- **Reader**: superblock (both copies, checksum when the volume has one, every area checked against the block count and the source), checkpoint packs (checksum, footer, newer valid one, SIT/NAT bitmaps incl. the payload and large-bitmap layouts), NAT with its two copies and the journal of the current segments, inodes (extra attributes, inline xattr size, inode checksum), direct, indirect and double indirect nodes with a node cache, holes and never-written blocks, inline data and inline folders, hash-table folders (a lookup reads one bucket per level, with the TEA name hash), casefold and encrypted folders (names as base64, files do not open), xattrs (inline area plus node), symlinks (a link to a folder is marked and opens as the folder), hard links, compressed clusters (LZO, LZ4, zstd, and LZO-RLE with our own decoder), segment table for free space and the allocation map, `extents()`, `identity()`, `unmounted_cleanly()`.
- **Folders stream** a bounded number of blocks per call (`DIR_BLOCKS_PER_CALL` 16) and keep the entries before a damaged block (test with a damaged block of a 700-name folder).
- **Evidence** (the design note "X5, 2026-12-13" has every measurement): the CRC variants, the inode checksum seed, bit orders, the name hash without the top bit cleared, all measured against kernel-made images. Fixtures: `x5-plain`, `x5-extra`, `x5-dirty` (copied while mounted, checkpoint flags 0x44) from the WSL kernel with a manifest of its read-only mount (type, size, mode, owner, time, links, inode, sha256, attribute names of 732 entries incl. a 14 MB file, a sparse file reaching the double indirect range, a 700-name folder, 255-byte and non-ASCII names, links, fifo, special bits), and `x5-lzo`, `x5-lz4`, `x5-zstd`, `x5-lzo-rle` (casefold + compression, Kali kernel 7.2.15 in QEMU, nine files each incl. random data, zero runs, a partial last cluster). `fsck.f2fs --dry-run` rc 0 on the four QEMU images.
- **App**: `Content::F2fs` (magic at byte 1024), probe line, mount arm, `pub use atlas_f2fs as f2fs`, Cargo lines, `f2fs_tests.rs` (probe and mount through the app engine, on three fixtures). **No `writable.rs` row** (X6). The reader reports `info().format = Some("F2FS")`, the string F1's bin rule matches.
- **New dependency (rule 7)**: `sha2` 0.10 (MIT OR Apache-2.0, dev-dependency only, checks file contents against the kernel's sha256). The crate's `zstd`, `lz4_flex` and `lzokay-native` are the same crates and versions `atlas-squashfs` reads with.

Gates: `atlas-f2fs` `cargo test --all-features` 15 pass + doctest (about 16 s), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean. App: `cargo clippy --workspace --all-targets --all-features -D warnings` and `cargo fmt --all --check` clean; `cargo test -p disk-atlas-lib --lib` f2fs and probe tests pass. **Fuzz** (WSL): `f2fs_patched` (the input damages the metadata of a real fixture image, since a flat input never gets past the size check) **24 937 runs in 621 s, no finding**, on the code before the last link-resolution change (about 50 lines, covered by tests); `f2fs_mount` (flat input) ran 19.8 M runs at coverage 48 and never got past the size check: it is not a fuzz result.

**Open.**
- unverified: the normal (not compact) checkpoint summary layout (NAT journal at 3584 of the first summary block, SIT journal at 3584 of the third) and checkpoints with `cp_payload` > 0 or the large-NAT-bitmap flag are written from the layout documentation, no fixture has them (every fixture is compact, a copy taken while mounted too) -> X6
- unverified: encrypted folders and files: the flag `FS_ENCRYPT_FL` (0x800 in `i_flags`) is taken from the uapi flag list, no image has an encrypted folder (the WSL kernel has no fscrypt, so `f2fscrypt set_policy` fails; the QEMU kernel has it but its busybox guest has no tool) -> X6
- unverified: casefold name comparison is Unicode `to_lowercase`, not the kernel's normalisation plus full case folding (ß, final sigma, composed against decomposed), and a casefold lookup scans the folder (the kernel hashes the folded name); X6 needs that hash to write -> X6
- unverified: the extended attribute values of POSIX ACLs (`system.posix_acl_*`) are returned as stored (F2FS's own header and entries), not converted to the POSIX form; no fixture has ACLs -> X6
- unverified: a volume that was not unmounted cleanly is read at its last checkpoint, nothing is rolled forward from the fsync'd node chain; `unmounted_cleanly()` says so and the writer must refuse such a volume -> X6
- unverified: volumes with more than 2 TiB (`cp_payload` > 0, a SIT bitmap in payload blocks), zoned and multi-device volumes (refused) were not built -> X6
- unverified: an F2FS image opened in the running app (sidebar mark, browsing, the details pane's Unix owner and mode) was not driven; only the probe and mount through the app engine are tested -> hand-check

```
NEXT: X6 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X6)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

- (from F8, 2026-12-13) `atlas-udf` `main` moved to `5bac2c9`: new `NO_ANCHOR` and `is_no_anchor` (a disc with blocks and no anchor volume descriptor pointer), one test, one CHANGELOG line. `y4-x` must rebase onto `main` before its next commit (the sibling worktree is `atlas-udf-y4f`, branch `y4-f`, equal to `main`).

## X6: F2FS writer, `atlas-f2fs` (2026-12-13), PARTIAL (the engine and four operations; the rest is the next X6 session)
The previous session of X6 left only measurements in `X:\disk-atlas-testing\y4-x\x6\` (an `fsck.f2fs` of a fresh image, SIT and SSA dumps); no code, no stash, every worktree clean. Built in the crate worktree `atlas-f2fs-y4x` (branch `y4-x`, fast-forwarded into `main` at **`9c3b308`**, two commits, no trailer). Advisor: moment 1 after the reading (its points: the pack's flag bits, summary entries, the other copy of every table, no fsync marks, a kernel read-write mount as the gate, casefold as a blocker); moment 3 is **not yet done** (it comes before the unit's last commit).

Done (`src/write/`: `engine.rs` state, allocator, checkpoint; `tree.rs` inodes, a file's node tree, folders; `ops.rs` the `FileSystemWrite` impl; `tests.rs`):
- **The commit engine.** `mount_writable(Arc<dyn BlockTarget>)` loads the segment table, the six current segments with their summaries (compact data block, three node blocks), the NAT and SIT journals and both version bitmaps. Every change is one transaction: new blocks go to the end of the warm node and warm data segments, a node being edited is held in memory and written once, each changed NAT block is written to its other copy and each changed SIT block (rebuilt whole from the table in memory) likewise, the journals are written empty, then the new pack: body, flush, header, flush, footer, flush. A failed transaction re-reads the volume. A segment touched since the checkpoint is not given out again until the next one (`touched`); a full current segment gets its SSA block written and a free segment is taken; none left says `NoSpace "F2FS needs cleaning on Linux"`.
- **Refused, with the reason** (`Unsupported`): not unmounted cleanly, any checkpoint flag outside {unmount, compact, crc-recovery, nat-bits, trimmed, nocrc-recovery}, orphan inodes or a pack of unusual length, the not-compact summary layout, `cp_payload` > 0 (> 2 TiB), several segments per section, a current segment in slack-space (SSR) mode; casefold and encrypted folders ("not written yet"). Zoned and multi-device volumes were already refused by the reader.
- **Operations** (all committed with a checkpoint): `create_dir` (inline folder with `.` and `..`), `create_file` (any size, through direct, indirect and double indirect nodes by the kernel's node numbering), `remove` (file or empty folder, frees the tree), `rename` and move (links of both parents, the `..` entry, `pino`, loops refused), a folder that outgrows its inline area is converted to a hash-table block and grows by levels (600 names tested). `check_name`, `close`. A file with several names is refused for rename and remove ("remove one name" is not built).
- **Measured against the kernel's own tools** (WSL, `X:\disk-atlas-testing\y4-x\x6\fsck.sh`, `kernel.sh`, images in `out\`): `fsck.f2fs --dry-run` rc 0 on the images of three tests (create 6 files of 0 B to 200 000 B, folders three deep; remove, rename, move; a folder of 600 files); **the kernel mounts the first image read-write, every file reads back with the right sha256, it creates files and folders in our folder, unmounts, and `fsck.f2fs` is rc 0 again** (this is the check that catches wrong checkpoint counts). What fsck taught: (1) an inode must carry the inline-xattr flag with its 50 words, as the kernel makes them, or fsck reads an inline folder's slots at the wrong offsets (it assumes 3452 not 3688 bytes); (2) `i_blocks` of an inline folder is 1, not the count of its address slots; (3) NAT-bits (0x80) must be cleared in the new pack since we do not write the bits at the end of the pack. The pack of a volume the kernel unmounted is header, one compact summary block, three node summary blocks, footer (6 blocks); the data summaries need 2 or 3 blocks when the three data segments hold more than 439 (then 1023) entries, and `total` follows.
- Gates: `cargo test --lib` 18 pass (about 14 s), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean. The app is untouched by X6 so far (no `writable.rs` row, no `writing.rs` lines, no probe change).

**Left for the next X6 session, in this order** (each ends with fsck and the kernel check as above): (1) `overwrite` (new blocks, swap the slots, free the old; shrink frees nodes), `set_mode`, `set_owner`, `set_times`; (2) symbolic links (`create_link`, short targets inline: the kernel stores up to the inline data size in the inode, else one block), hard links (`link`, `remove_name`, link counts), `write_xattr` / `remove_xattr` / xattr node; (3) `check()` (the walk: every NAT entry reached, every node's block marked in the SIT, summaries, counts) and a `CheckReport`; (4) the crash-cut tests with `atlas_fs_core::testkit::run_crash_cuts` and `ops::standard` (cut anywhere; our `check` and `fsck.f2fs` after; a cut at W-1 mounted by the kernel shows the old tree), the 10 000-file folder, a 64 MiB streamed file, a full volume (`NoSpace`), a volume with an extra-attr / checksum feature set (`x5-extra`) and `x5-dirty` refused; (5) casefold (measure the kernel's name hash on `casefold-kernel.img` in QEMU, build the fold), encrypted and verity files refused per file, compressed files refused (flag 0x4) until X8; (6) the `f2fs_write` fuzz target, 10 minutes in WSL; (7) the app: `writable.rs` row, `state/sources/writing.rs` lines, the bin rule (check F1 did it), a test through the app engine; (8) README and CHANGELOG of `atlas-f2fs` for writing; (9) advisor moment 3 with the diff summary and the outputs.

**Open.**
- missing: everything in the list above after the four operations (overwrite, mode/owner/times, links, symlinks, xattrs, `check`, crash cuts, fuzz, casefold, the app row) -> X6 (next session)
- unverified: the F2FS kernel check runs in QEMU for casefold and compression (Kali 7.2.15, `qemu-run.sh`, Julian chose it); the WSL kernel did the checks above -> X6
- unverified: the normal (not compact) summary layout is now **refused for writing** (the reader reads it from the documentation); a kernel-made image of it is still missing (fill the three data segments in WSL, unmount) -> X6
- unverified: checkpoints with `cp_payload` > 0 or the large-NAT-bitmap flag: the writer refuses them; a 3 TiB sparse `mkfs.f2fs` image to measure was not made -> X6
- unverified: encrypted folders and files (`FS_ENCRYPT_FL` 0x800 from the uapi list; the writer refuses an encrypted folder, not yet checked per file) -> X6
- unverified: casefold name comparison and hash (the writer refuses casefold folders until measured) -> X6
- unverified: POSIX ACL values are returned as stored by the reader; the writer does not touch them -> X6
- unverified: an F2FS image opened in the running app was not driven (nothing is wired into the app yet) -> hand-check


### X6 continued (same day, after the manager's resume): overwrite, attributes, `check`, crash cuts
`atlas-f2fs` `main` is now at **`07d5ffe`**. Added: `overwrite` (frees the tree in memory, writes new blocks, clears an inline-data flag; refuses compressed, immutable, verity, encrypted files and files with several names), `set_mode`, `set_owner` (clears set-id on files), `set_times`; `check()` (`write/check.rs`: walks the tree from the root and compares with the segment table, node table, footers, `i_blocks`, link counts, `..`, and the checkpoint's block, node and inode counts; clean on `x5-plain` and `x5-extra` as the kernel made them, and sees a cleared segment-table bit as damage); `FileSystem::writer()` on the volume. **Crash cuts** (`write/crash_tests.rs`, `atlas_fs_core::testkit::run_crash_cuts` with `ops::standard(4096)`, all non-heavy operations, the three modes Fail, DropSilently, TearSector, up to 64 cuts each, on the 256 MiB `x5-plain`): every cut leaves a volume that opens, `check()`s clean and holds exactly the tree from before or after (about 85 s per mode). Outside: `F2FS_CUTS_DIR` / `F2FS_CUTS_OPS` keep one image per distinct pair of checkpoint headers; `fsck.f2fs --dry-run` rc 0 on the kept cut images of create-one-byte and overwrite-grow; the WSL kernel mounted read-write the two create-one-byte cut images (the old tree and the new one), and `fsck.f2fs` after its own writes is rc 0. fsck rc 0 on the overwrite image (inline-data file replaced, 700 000 B, 0 B, setuid, owner). Gates: `cargo test --lib` 24 tests, clippy both ways and fmt clean.

**Still left, in this order**: symbolic links and hard links (`create_link`, `link`, `remove_name`; refusals for rename and remove of multi-name files then go); `write_xattr` / `remove_xattr` (inline area, then xattr node); the heavy operations of the release bar (the 10 000-file folder and the 64 MiB file, a full volume giving `NoSpace`); `x5-extra` (extra attributes, inode checksums: the writer sets the checksum but no test writes there yet) and `x5-dirty` refused; casefold (measure the name hash in QEMU) and per-file refusal of encrypted and compressed files by flag; the `f2fs_write` fuzz target, 10 minutes in WSL; the app (`writable.rs` row, `writing.rs` lines, a test through the app engine); README and CHANGELOG; advisor moment 3 before the last commit. The Open block above still holds, with "missing" now meaning only that list.

```
NEXT: X6 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X6)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## X6: F2FS writer, `atlas-f2fs` (2026-12-14), done (supersedes the two PARTIAL entries above)
The previous session ended without a hand-off, but its work was committed: the crate was at `3dd41bd` (links, symbolic links, xattrs, heavy operations, write fuzz target, crash cuts for every operation, README and CHANGELOG) and the app side (`writable.rs` row, `writing.rs` confirmation, `bin_f2fs_tests.rs`) was in `bc15c95`. This session kept all of it and did what was missing: lint tidy (clippy-driven edits left uncommitted), the gates again, the cut images of **every** operation through `fsck.f2fs`, the kernel read-back of overwrite, mode, owner and times, and the app drive. Crate `main` = `y4-x` = **`8c1bfbe`**; no trailer in any commit of either repo. Advisor: moment 1 after the reading (the previous session), moment 3 now; its three points (re-keep the standard-operation cut images, a kernel read-back for overwrite and attributes, drive the app as X3 and X4 did) are done below.

Done, evidence (rule: both checkers after every operation kind, crash cuts, fuzz, read-back):
- **Operations**: create file and folder, remove (also `remove_name`), rename and move, overwrite, `set_mode`, `set_owner`, `set_times`, symbolic links, hard links, `write_xattr` / `remove_xattr`, `check()`. Refused per item: compressed (X8), immutable, verity, encrypted files and folders, casefold folders.
- **Crash cuts** (`atlas_fs_core::testkit::run_crash_cuts`, modes Fail, DropSilently, TearSector, 7 tests, about 140 s): every cut leaves a volume that opens, `check()`s clean and holds the tree from before or after. **This session kept one image per distinct pair of checkpoint headers for every operation** (`F2FS_CUTS_OPS='*'`, which the earlier run had left unset, so it kept only the extra operations): 140 images from create (empty, one byte, one block, blocks and a byte, folder), overwrite grow and shrink, rename in place, move across folders, remove file and empty folder, hard link, remove name and last name, symbolic link inline and block, xattr in node and removed, mode, owner; **`fsck.f2fs --dry-run` rc 0 on all 140** (`X:\disk-atlas-testing\y4-x\x6\fsck-all.sh`; images deleted after, 9 GB).
- **Kernel read-back per operation kind** (WSL 6.18.58, read-write mount, then its own writes, then `fsck.f2fs`): create, remove, rename, move, the 600-name folder, 10 000 names, xattrs (3000-byte value), links (3000 and 4000-byte targets), full volume (earlier session); **overwrite, mode, owner and times** now (`kernel-over.sh`, `out\overwrite.img`: `w` 4096 bytes, mode 755, uid 1000, gid 100, mtime 1700000000, sha256 equal; the inline file reads `replaced`; the kernel then appended, `chmod`, `chown`, `touch`ed, unmounted, `fsck` rc 0). The overwrite test now sets a modification date so this covers `set_times`. The compressed volume in QEMU (Kali 7.2.15) mounts read-write, reads equal, takes new files, `fsck` rc 0.
- **Fuzz**: target `f2fs_write` (damaged real image plus a sequence of operations, seeded with the volume's own nodes), WSL, **621 s, 3007 runs, no finding**, run after the last engine commit (the later commits are test-only plus an equivalent `as_chunks`). 5 runs a second is low (each run mounts a 256 MiB image); the number is what it is.
- **Speed (rule 11, rule 5)**: 10 000 creates in one folder 0.9 s on a memory target with a checkpoint per create; a 64 MiB file streamed in 50 ms; both are `assert!`ed against 60 s and 30 s so a collapse fails the test.
- **Gates**: crate `cargo test --all-features` 35 + doctest (138 s), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean. App: clippy `--workspace --all-targets --all-features -D warnings` clean (the one warning is `proc-macro-error2`'s future-incompat note), fmt clean, `f2fs` tests in `disk-atlas-lib` (`writable.rs` preflight, `bin_f2fs_tests.rs`) and the confirmation test in `disk-atlas` pass.
- **App driven** (debug build, scratch profile `y4-x`, posted input by pid, UI lock taken and released, shots `X:\disk-atlas-testing\y4-x\app6\shots\a1..a6`): a 256 MiB `mkfs.f2fs` image opens with the F2FS mark and its label; the volume menu offers "Enable writing…"; the confirmation (dark, `a3`) reads as written (a checkpoint makes the new blocks the volume, nothing about a Mac or journaling); New > Folder `appfolder`, rename to `appfoldertwo` worked; outside afterwards `fsck.f2fs --dry-run` rc 0, the kernel mounted it read-write (`appfoldertwo`, mode 755, owner 0), made a folder inside it, `fsck` rc 0. Not driven: a paste of a file, delete (Windows has no bin context for a volume yet, F4's carried item), a light-mode shot of the confirmation.
- App files: `writable.rs` F2FS row and `f2fs_write_check`, `writing.rs` `confirm_text_f2fs` and `VolumeKind::F2fs`, `bin_f2fs_tests.rs` (the freedesktop bin on the real F2FS writer).

**Open.**
- closed: the F2FS kernel check runs in QEMU for casefold and compression (Julian, e1202205944c2a: "Use the QEMU kernel"); used for the compressed volume. Compressed writes themselves are X8's.
- closed: a volume not unmounted cleanly is refused for writing (tested with `x5-dirty`).
- missing: casefold folders are refused for writing; **Julian answered "Build it after X8" (e1213233218896)**: a new unit that moves the fold into a shared `atlas-casefold` crate (lane E's `atlas-ext` has it for ext4), measures the F2FS name hash in QEMU and writes inside casefold folders. It has no unit id yet: X8's hand-off must name it (add it to `tools/y4/plan.psd1` and `y4-lanes.md`) -> X8
- unverified (refused for writing): the normal (not compact) checkpoint summary layout; the kernel unmounted a volume with 480 data-summary entries and still wrote the compact one, so a kernel-made image of it does not exist -> X8
- unverified (refused for writing): volumes over 2 TiB (`cp_payload` > 0, large NAT bitmap): no 3 TiB sparse `mkfs.f2fs` image was made; zoned and several-device volumes -> X8
- unverified (refused for writing): encrypted folders and files, `FS_ENCRYPT_FL` 0x800 taken from the uapi list, no image has one (WSL has no fscrypt, the QEMU guest no tool) -> X8
- unverified: POSIX ACL attribute values are returned as stored by the reader and left untouched by the writer; no fixture has ACLs -> X8
- unverified: Delete to the bin and Undo on an F2FS volume in the running window (the bin rule is tested through `bin_f2fs_tests.rs`; Windows builds no `BinContext` for a volume, F4) -> Z
- unverified: a light-mode shot of the F2FS confirmation -> hand-check

```
NEXT: X8 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X8)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## Note from C6 (2026-12-14)
- `fs::writable::tests::the_writer_rows_are_the_listed_formats_and_each_one_is_dispatched` fails on `dev`: the writer rows now list "F2FS" (after Btrfs/XFS) and the test's expected list has none. Lane X owns the F2FS row and the test.

## X6: F2FS writer, `atlas-f2fs` (2026-12-14), done after Julian's "Fix now" (e121407590824b)
The gate asked for the Open block in the `missing|unverified: <what> -> <owner>` form and for the unfinished items to be fixed in this session. Fixed and measured instead of carried: volumes over 2 TiB (a real bug found on the way), POSIX ACLs. Crate `main` = `y4-x` = **`db15eaa`**, app branch rebased on `dev` and fast-forwarded earlier (`a9e9b73`; this entry's commit follows). No trailer in any commit. Advisor: moment 3 was before the first hand-off; the changes after it are measured, not designed.

Done:
- **Big volumes (found by measuring, fixed).** I made a 3 TiB and an 8 TiB sparse `mkfs.f2fs` image in WSL (`X:\disk-atlas-testing\y4-x\x6\big*.sh`; the 8 TiB one has `cp_payload` 3 and a 9536-byte SIT bitmap, the 3 TiB one has `cp_payload` 0 and 3584). The reader mounted both; the writer wrote them and **`fsck.f2fs` and the kernel both rejected the result** ("SIT is corrupted node# 7 vs 3"). Cause, measured by letting the kernel write to a copy and diffing the SIT area: **the SIT's second copy is the second half of its area (block 14269 went to 14269 plus the half's length), not interleaved per segment like the NAT's** (checked too: 240 000 kernel-made files change NAT blocks up to offset 1551 = 1024 + 512 + 15, so the NAT is interleaved as the writer had it). The writer, and the reader's allocation map, used the NAT's layout for the SIT; small images (under 512 SIT blocks, under 28 160 segments) never tell the two apart, which is why no earlier image caught it. Fixed in both (`sit_block_at`, `allocation_map`), one test pins the formula. Then the writer learned `cp_payload`: the SIT bitmap is read from and written to the payload blocks, the pack is `1 + payload + summaries + 3 + 1` blocks and `cp_pack_start_sum` is `1 + payload`. Result on **both** images (create folder, 200 000-byte file, overwrite to 30 000, move, remove; `an_image_named_in_the_environment`, `F2FS_REAL_WRITE=1`): our `check()` clean before and after reopening, **`fsck.f2fs --dry-run` rc 0, the WSL kernel mounts it read-write, reads the file with the right size and sha256, writes beside it, `fsck.f2fs` rc 0 again**. Opening a 3 TiB volume for writing takes 0.23 s, 8 TiB 0.64 s.
- **POSIX ACLs (measured).** A kernel-made file with `setfacl` (user, group, mask): the reader lists `system.posix_acl_access` (36 bytes, F2FS's own header and entries, returned as stored), `overwrite` and `rename` keep the ACL (`getfacl` identical afterwards, `fsck.f2fs` rc 0), and **`set_mode` on such a file is now refused** ("change its mode on Linux, where chmod rewrites the ACL"), since the kernel's `chmod` rewrites the ACL and ours would leave it out of step.
- Gates: `atlas-f2fs` `cargo test --all-features` 36 pass + 1 ignored + doctest (141 s), clippy `--all-targets --all-features -D warnings` and `--lib` with no features clean, fmt clean; app clippy `--workspace --all-targets --all-features -D warnings` clean, the F2FS tests in `disk-atlas-lib` pass. Fuzz `f2fs_write` after the engine change: 621 s, 3422 runs, no finding (on the payload commit); and again on the final commit `db15eaa` (ACL guard included): 621 s, 3504 runs, no finding.
- The earlier entry's evidence stands (140 cut images through `fsck.f2fs`, the kernel read-back of every operation, the app driven).

**Open.**
- missing: casefold folders are refused for writing; Julian answered "Build it after X8" (e1213233218896): a new unit moves the fold into a shared `atlas-casefold` crate (lane E's `atlas-ext` has it for ext4), measures the F2FS name hash in QEMU and writes inside casefold folders; it has no unit id yet, X8's hand-off names it and adds it to `tools/y4/plan.psd1` and `y4-lanes.md` -> Julian e1213233218896
- unverified: the normal (not compact) checkpoint summary layout: the reader reads it from the documentation, the writer refuses a volume that has it; the kernel wrote the compact layout for every unmount checkpoint measured (480 entries in the warm data segment, the 3 and 8 TiB images, the fixtures), so no kernel-made image of the normal layout exists to check against -> hand-check
- unverified: encrypted files and folders: `FS_ENCRYPT_FL` (0x800 in `i_flags`) is taken from the uapi flag list, the writer refuses them per item, no image has one (WSL has no fscrypt; the QEMU guest has the kernel feature and no tool to set a policy) -> hand-check
- unverified: Delete to the Recycle Bin and Undo on an F2FS volume in the running window (the bin rule is tested through `bin_f2fs_tests.rs`; Windows builds no `BinContext` for a volume yet, F4's carried item) -> Z
- unverified: a light-mode shot of the F2FS confirmation text -> hand-check

```
NEXT: X8 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane X -Unit X8)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
