# X9 C: writing HFS, HFS+ and HFSX

Spec: `x9-transfers-write-polish.md` §4 (item 17). Plan: `../x9-lanes.md` lane C. Written by the Opus lead in unit C1, 2026-11-26, from §4, `filesystems.md` and the code of `atlas-fs-core`, `atlas-hfs`, `atlas-hfsplus`, the engine's device layer and the helper. Units C2 to C6 build from this file. A builder that finds this design wrong stops and writes it under "Changes during build" (design README rule 4).

**Bar.** Each written image passes our checker (§8) **and** `fsck.hfs -fn` / `fsck.hfsplus -fn` (§8.2). Writing stays behind "Enable writing…" (§9). Turning it on by default needs macOS's own `fsck_hfs` to accept written images (no Mac yet: a later run).

## 1. Where the code lives (rule 10)

| Crate | Gets |
|---|---|
| `atlas-fs-core` | `io::block::BlockTarget`, `WritableSlice`, `MemTarget`; `io::file::FileTarget`; `fs::FileSystemWrite` and its types; new error variants. All additive. |
| `atlas-hfsplus` | `btree_write` (the shared B-tree writer: both formats), `alloc` (bitmap allocator over a bitmap view), `journal_write`, `write` (the HFS+/HFSX writable volume), `check` (our checker). The test builders now in `btree.rs` tests (`node`, `keyed`, `fixed_index`, `header_node`, `set_node_used`) move into `btree_write` as real encoders. |
| `atlas-hfs` | `order` (the Mac OS Roman catalog order, §4.2), `write` (the classic writable volume), `check`. Builds on `atlas-hfsplus::{btree_write, alloc}` as it already does for the reader. |
| `disk-atlas-lib` | The writable device target over the helper (§7), the writable image target, `open_writable` in the volume registry, refusal reasons, the operation calls the app's transfer queue uses. |
| `disk-atlas-helper` + `ipc` | `OpenDevice` with `writable` and a byte range, `WriteDevice`, `FlushDevice` (§7). |

Every other atlas crate builds unchanged: the new trait is separate, and `FileSystem` gets one defaulted method.

## 2. The interface (`atlas-fs-core`)

```rust
/// A block source that can also be written. Writes are bounded exactly like reads.
pub trait BlockTarget: BlockSource {
    fn write_at(&self, offset: u64, buf: &[u8]) -> Result<()>;
    /// Durable barrier: every write before it is on the medium when it returns.
    fn flush(&self) -> Result<()>;
}
pub struct WritableSlice { /* Arc<dyn BlockTarget>, start, len: check_range on every write */ }
pub struct MemTarget  { /* Mutex<Vec<u8>>, for tests and the fuzzer */ }
// io::file
pub struct FileTarget { /* std::fs::File read+write; Windows: share mode read only, so nothing else writes it */ }

pub trait FileSystem { /* … */ fn writer(&self) -> Option<&dyn FileSystemWrite> { None } }

pub trait FileSystemWrite: Send + Sync {
    /// What is allowed here, and why not where it is not (the UI shows the reasons).
    fn write_support(&self, node: NodeId) -> WriteSupport;
    fn create_dir(&self, parent: NodeId, name: &str, times: &NewTimes) -> Result<NodeId>;
    /// Copies `len` bytes from `data` into a new file. `progress` gets bytes done and may
    /// return Break: the file is then removed again and the call returns Error::Cancelled.
    fn create_file(&self, parent: NodeId, name: &str, data: &mut dyn std::io::Read, len: u64,
                   times: &NewTimes, progress: &mut dyn FnMut(u64) -> ControlFlow<()>) -> Result<NodeId>;
    /// Replaces the data fork. New blocks first, then the swap, then the old blocks are freed.
    fn overwrite(&self, node: NodeId, data: &mut dyn std::io::Read, len: u64, times: &NewTimes,
                 progress: &mut dyn FnMut(u64) -> ControlFlow<()>) -> Result<()>;
    /// Rename and move within the volume, in one call.
    fn rename(&self, node: NodeId, new_parent: NodeId, new_name: &str) -> Result<()>;
    /// A file, or an empty folder. Recursive delete is the caller's walk (engine helper).
    fn remove(&self, node: NodeId) -> Result<()>;
    /// Checks a name without writing (the rename field and the drop use it first).
    fn check_name(&self, parent: NodeId, name: &str) -> Result<()>;
    /// Writes everything out and marks the volume cleanly unmounted. Also run when idle (§3.4).
    fn close(&self) -> Result<()>;
}
pub struct NewTimes { pub created: Option<Timestamp>, pub modified: Option<Timestamp> } // None = now
pub struct WriteSupport { pub create: Allowed, pub rename: Allowed, pub remove: Allowed, pub overwrite: Allowed }
pub enum Allowed { Yes, No(Cow<'static, str>) }
```

New `Error` variants (the enum is `#[non_exhaustive]`): `ReadOnly { reason }`, `NoSpace { needed: u64, free: u64 }`, `AlreadyExists { name }`, `InvalidName { reason }`, `NotEmpty`, and `IoContext::Write`. `Cancelled` exists.

All methods take `&self`. One `Mutex` inside the writable volume serialises operations; `FileSystem` reads take the same volume's `RwLock` for metadata, so a listing never sees half an operation. A fork opened for reading before a delete may read reused blocks: acceptable, the app re-lists after each operation.

Mounting writable is a separate call, never a flag on the read mount: `atlas_hfs::mount_writable(Arc<dyn BlockTarget>, opts) -> Result<HfsWrite>` and `atlas_hfsplus::mount_writable(..) -> Result<HfsPlusWrite>`. Each returns `Error::ReadOnly { reason }` for the refusals in §3.3. The returned type implements `FileSystem` (by owning the reader, refreshed after each operation) and `FileSystemWrite`. `opts` carries `utc_offset_secs: i32` (classic HFS stores local time; the crates have no time-zone code) and `now: Timestamp` source for tests.

## 3. Building blocks

### 3.1 The allocator (`atlas-hfsplus::alloc`)

- A bitmap view over a `BlockTarget` region: HFS's volume bitmap at `drVBMSt` (sectors, before the block area); HFS+'s allocation file through its `ForkMap`. Bit set = used, MSB first. Loaded lazily per 4 KiB bitmap piece, cached, dirty pieces written by the operation's commit (§3.4).
- `allocate(count, hint) -> Vec<Run>`: next-fit from the hint (`drAllocPtr` / `nextAllocation`), first one contiguous run of the full length, else the largest free runs until covered. Fails with `NoSpace` before anything changes when free blocks < count, or when the runs would exceed **512 extents** for the fork (cap, "too fragmented"). Updates the hint.
- Never hands out a block that overlaps the first 1536 bytes or the last 1024 bytes of the volume, the bitmap, the journal, or any special file, even if the bitmap says free (corrupt bitmaps exist). Such a block makes the mount refuse writing (§3.3).
- `free(runs)`. The free count (`drFreeBks` / `freeBlocks`) changes with every allocate and free and is written with the header.

### 3.2 The B-tree writer (`atlas-hfsplus::btree_write`)

One writer for the catalog, extents and attributes trees of both formats, generic over a key comparator `Fn(&[u8], &[u8]) -> Result<Ordering>` and the key layout taken from the header: HFS (1-byte key length, data padded to an even offset, fixed-length index keys of `maxKeyLength`), HFS+ (2-byte key length, `kBTBigKeysMask`; variable index keys only when `kBTVariableIndexKeysMask` is set: catalog and attributes yes, extents no).

- **Insert**: descend with the comparator (the reader's `seek` takes one), insert in key order, `AlreadyExists` on an equal key. A full node splits at the byte midpoint into a new right sibling (forward/backward links, `lastLeafNode` when it was the last); the new node's first key goes into the parent, recursively; a root split adds a level (`treeDepth`, `rootNode`, heights).
- **Delete**: remove the record. An empty node is freed: unlinked from its siblings, its index record removed from the parent (recursively), `firstLeafNode` / `lastLeafNode` updated. An index root with one child collapses (depth shrinks); an empty tree keeps `rootNode = 0`, depth 0. **No merging of under-full nodes**: macOS's own B-tree code does not rebalance either, and `fsck_hfs` does not require a fill level.
- **Index keys equal the first key of their child, always.** An insert or delete at record 0 rewrites the parent's key, up to the root. `fsck_hfs` checks this.
- **Node allocation** from the header node's map record and the map-node chain (kind 2, linked by forward links; read and update them, bounded by `totalNodes`). `freeNodes`, `leafRecords` and the map bit of every allocated and freed node go in the header node. When there is no free node the tree file grows by `clumpSize` (rounded to whole nodes) through the allocator, within the fork's in-header extents (3 for HFS, 8 for HFS+); past them it is `NoSpace { "catalog full" }`. Adding a new map node is in C4's scope (large HFS+ catalogs); C2 may refuse with `NoSpace` when the existing map is full.
- Every node change is in memory until the operation's commit. A node is validated as the reader validates it before the writer touches it.

### 3.3 Mounting writable, and the refusals

The writable mount first does the normal read mount, then refuses with a reason the UI shows when:

| Both formats | HFS+ / HFSX only |
|---|---|
| Hardware-lock bit (7) or software-lock bit (15) set | Journal needs replay: journaled, `lastMountedVersion == 'HFSJ'`, `start != end` (any `JournalState` other than `Clean`): "Connect to a Mac, or let Disk Atlas open it read-only" |
| Not cleanly unmounted (bit 8 clear) on a volume without a journal: "run First Aid" | Inconsistent bit (11) set |
| Bitmap marks free a block that a fork or special file uses (checked over the special files and the volume's metadata area only, not every file: it must stay fast) | Journal on another device (journal info flag 2) |
| A B-tree header fails the writer's stricter checks (node size, map chain) | `nextCatalogID` within 2^20 of `u32::MAX`, or the CNIDs-reused bit (12) set |
| The target is shorter than the volume's block count says | |

A journal that is non-empty but **stale** (last mounted by a non-journaling implementation, so macOS would ignore it) is **reset** (`start = end = jhdr_size`, checksum) as the first write. Otherwise, once we write `'HFSJ'` (§3.5), macOS would replay stale blocks over our changes.

### 3.4 Commit order, crash safety, dirty and clean

An operation builds all its metadata changes in memory (nodes, bitmap pieces, the header), then commits them in one step:

- **Classic HFS and HFS+ without a journal:** file data to newly allocated blocks → flush → bitmap pieces → flush → extents and catalog nodes (new nodes before the nodes that point at them) → flush → MDB / volume header. Delete runs the other way round: catalog and extents first, the bitmap last. A crash then leaves leaked blocks or a missing record, which `fsck` repairs, never two files on one block.
- **HFS+ journaled:** file data to new blocks → flush → one journal transaction holding every metadata block (bitmap pieces, nodes, the volume header) (§3.5). File data is not journaled, as on macOS.
- **Dirty and clean:** the first operation clears the "unmounted cleanly" bit (bit 8) and, on HFS+, sets `lastMountedVersion` (§3.5); this header write is committed before anything else. `close()` writes everything out, sets bit 8 again and writes the alternate MDB / volume header. The engine calls `close()` when the volume is closed **and after 2 seconds with no operation** (the queue is idle), so a disk pulled out between copies is clean.
- The alternate MDB (second-to-last sector of the HFS volume) and the alternate volume header (1024 bytes before the HFS+ volume's end) are written at `close()` and whenever a special file's extents change.

### 3.5 The HFS+ journal transaction (`atlas-hfsplus::journal_write`)

Reuses the reader's header and block-list parsing, `calc_checksum` and byte-order detection; writes in the byte order the existing header uses.

1. Encode the transaction at `end`: block list headers (`max_blocks` from `blhdr_size`, flag 2 on the first list, flag 1 with per-block checksums), entry 0 carrying the next sequence number, one `block_info` per metadata block (`bnum = partition byte offset / jhdr_size`; partition = the wrapper start when wrapped, as the reader's notes say), then the block bytes; wrap at `size` to `jhdr_size`.
2. Flush. Write the journal header with the new `end` and `sequence_num`, checksum. Flush. The transaction is now durable.
3. Write every block to its home location. Flush.
4. Write the header with `start = end`. Flush.

`lastMountedVersion` is set to `'HFSJ'` on a journaled volume, so a transaction interrupted by a crash is replayed by macOS and by our reader. On a volume without a journal it is set to `'ATLS'`, which no implementation treats as journaling. A transaction that does not fit the free part of the journal fails the operation before any write (`NoSpace { "journal too small" }`); the 512-extent cap (§3.1) keeps normal operations far below the 512 KiB minimum. Our own reader's replay is the first test of the writer (§8).

### 3.6 The fork writer

- `create_file`: check the name (§4), allocate all of `len` up front (so `NoSpace` comes before any data), stream `data` into the runs in 1 MiB pieces through the target (rounded up to whole blocks, the tail zero-filled), calling `progress`. On `Break` or an error: free the runs, write nothing else, return. Then the commit: bitmap, extents overflow records for runs past the in-record extents (3 HFS / 8 HFS+, keyed by fork type 0, file id, fork-relative start block), file record, thread record, parent valence and dates, header counters.
- `overwrite`: the same into new runs, then one commit that swaps the fork in the file record, rewrites its overflow extents and frees the old runs. Refused on compressed files (decmpfs), hard links and locked files.
- `remove` of a file frees both forks and every overflow extent record (data and resource), and on HFS+ every attributes-tree record of the CNID (inline, fork and extents kinds, freeing their blocks). Otherwise `fsck` reports orphans. Allowed on compressed files.
- Resource forks are never written in X9. A copy from one HFS volume to another copies the data fork only; the transfer window says "Resource fork not copied" for such files (the UI text is in C6).

### 3.7 Catalog records, counters, dates

- **New ids** from `drNxtCNID` / `nextCatalogID`, then increment; the header is written in the same commit.
- **Folder:** folder record + folder thread. **File:** file record + file thread (HFS+ always; classic HFS writes a file thread too and sets the file-thread flag bit, so lookups by id work without the parent map).
- **Parent:** valence ±1, `contentModDate` = now. On HFS+, if the parent has `kHFSHasFolderCountMask` (0x10), its `folderCount` changes with child folders. New folders on HFSX get the flag set (fsck 540 requires it on HFSX: §8.2).
- **Volume:** HFS `drFilCnt`, `drDirCnt` and, for items in the root, `drNmFls` / `drNmRtDirs`; HFS+ `fileCount`, `folderCount` (root not counted). `writeCount` +1 and `modifyDate` = now per commit. HFS+ `encodingsBitmap` bit 0 (MacRoman text-encoding hint, used for every new name).
- **HFS+ BSD info for new items:** owner 99 and group 99 (macOS maps "unknown" to the current user), mode `0o100644` files, `0o040755` folders. Finder info zero. Dates: created / modified from `NewTimes`, attribute-modified and access = now, backup 0.
- **Dates** are HFS seconds since 1904 (`hfs_time` exists): GMT on HFS+ (except the volume header's create date, never touched), local time on classic HFS through `utc_offset_secs`.

## 4. Names

### 4.1 HFS+ and HFSX

- The name the app gives is the display name. The stored name is its exact inverse of the reader's decoding (the `/` and `:` swap included, whatever the reader does: a round-trip test pins it), decomposed with the existing `unicode::decompose` (Apple's Unicode 3.2 variant, the excluded ranges as in `filesystems.md`).
- Refused before any write: empty, more than 255 UTF-16 units after decomposition, a NUL, a name the reader would not show back the same, the root's system names (`\0\0\0\0HFS+ Private Data`, `.HFS+ Private Directory Data\r`, `.journal`, `.journal_info_block`).
- Duplicates by the catalog's own comparison (`Catalog::compare()`: the TN1150 folding on HFS+ and HFSX `0xCF`, binary on HFSX `0xBC`). Renaming "a" to "A" on a case-insensitive volume is allowed (same key position, record rewritten).

### 4.2 Classic HFS

- Encode with `Encoding::encode` (Mac OS Roman, or the mount's encoding). Refused: no encoding, more than 31 bytes (27 for the volume name, which X9 does not rename), `:`, NUL.
- **The catalog order is new work (C2): `atlas-hfs::order`.** The reader never needed it (it seeks by parent only). Insert and the duplicate check need the classic `RelString` order: case-insensitive, diacritic-sensitive, over Mac OS Roman bytes, through a 256-entry order table. The table comes from the published description (Inside Macintosh: Text, string comparison; libyal's `libfshfs` format notes as a cross-check). **Do not copy** it from the Linux kernel (GPL-2.0-only) or Apple's sources (APSL) (`filesystems.md`). Proof: an image made by `mkfs.hfs` filled by our writer with names in every byte class passes `fsck.hfs`, which checks key order. And a classic image written by a Mac (`test_volume` fixtures or a real disk) lists with our order without one key out of place.

## 5. Operations, by risk, and the read-only cases

Built in this order, each with its tests before the next: **create folder → copy a file in → rename → move within the volume → delete → overwrite.**

Read-only in X9, each with its reason in `write_support` (the UI shows it as a tooltip on the greyed item): hard links and directory hard links and the private folders (rename, move, delete, overwrite); writing resource forks; the content of decmpfs-compressed files (delete allowed); extended attributes (none written; removed with their file); locked files (`kHFSFileLockedMask` / HFS lock bit); anything in a volume refused in §3.3.

## 6. Classic HFS first

C2 and C3 prove the allocator, the B-tree writer and the fork writer on classic HFS (no journal, 16-bit counts, 512-byte nodes, at most 65,535 blocks, 2 GB). C4 and C5 put the same writer on HFS+ / HFSX structures and add the journal and the attributes tree.

## 7. The device and images

- **Images** (engine): raw images (`.img`, `.dsk`, `.hfs`, `.iso`-style and partitioned raw images, through the partition's `WritableSlice`) and DMGs whose block map is raw chunks only (UDRW and UDIF raw). A chunk of any other kind (compressed, zero-fill, ignore) keeps the image read-only, as do sparsebundles, DC42, VHD, VMDK and VDI in X9. `FileTarget` opens the file read+write with a read-only share mode.
- **Disks** (Windows): HFS partitions are not mounted by Windows, so raw writes to `\\.\PhysicalDriveN` within the partition succeed without a volume lock. They go through the elevated helper, never a direct open from the app:
  - `OpenDevice` gains `writable: bool` and `range: (start, len)`. With `writable`, the helper itself re-reads the disk's partition map (`atlas-partition`) and accepts only a range that equals one partition of an Apple type (GPT `48465300-0000-11AA-AA11-00306543ECAC` / HFSX equivalent, APM `Apple_HFS` / `Apple_HFSX`, MBR `0xAF`), or the whole disk when it carries no partition map and an HFS signature, and that no Windows volume has an extent on that disk (the extent query `io/device/volumes.rs` already makes). The handle opens with `GENERIC_READ | GENERIC_WRITE` and `FILE_FLAG_WRITE_THROUGH`.
  - `WriteDevice { device, offset, bytes }` (offset relative to the range, sector-aligned, at most 4 MiB, checked against the range in the helper) and `FlushDevice { device }` (`FlushFileBuffers`). The engine's device target does read-modify-write for unaligned writes; the writer aligns its metadata writes anyway.
  - The helper still serves only the Disk Atlas executable (`guards::client_image_path`). Its service description changes from "read-only access" to "read access to disks, and write access to Apple disks you enable writing for". This widens what the elevated helper can do: the hand-off of C1 flags it for Julian.
- macOS and Linux: compile only (spec non-goals). The device target there returns `Unsupported` for writing.

## 8. Tests and the checkers

### 8.1 Our checker (C3, `check` modules)

`pub fn check(source: &dyn BlockSource) -> CheckReport` in `atlas-hfs` and `atlas-hfsplus` (public: a later "Verify disk" can use it). It checks:

- every B-tree: node kinds and heights, sibling chains both ways, key order with the real comparator, index key = first key of child, `leafRecords` / `freeNodes` / map bits = the reachable nodes, `firstLeafNode` / `lastLeafNode`, `treeDepth`;
- the catalog: every item has a thread and every thread an item, parents exist and are folders, valences, `folderCount` where flagged, no CNID ≥ `nextCatalogID`, file and folder totals;
- space: no two forks (special files, journal, attribute forks included) share a block, the bitmap equals the union of all forks plus the metadata areas, the free count matches.

### 8.2 The outside checker (decided in C1)

This PC's WSL **kali-linux** has `hfsprogs 540.1.linux3-6` (`fsck.hfs`, `fsck.hfsplus`, `mkfs.hfs`, `mkfs.hfsplus`). Checked on 2026-11-26: fresh images from `mkfs.hfs -h` (classic), `mkfs.hfsplus`, and `mkfs.hfsplus -J` (512 KiB journal) all pass `fsck.* -fn`. A fresh `mkfs.hfsplus -s` (HFSX) fails it because the Linux mkfs leaves the root's HasFolderCount flag unset, so an HFSX base image gets one `fsck.hfsplus -fy` first and is checked clean before the writer touches it. `hfsutils` is not packaged in Kali and is not needed.

The test harness (an `#[ignore]` test per crate, run in each C unit): make a base image in WSL `/tmp`, copy it to the scratchpad, run a scripted sequence of operations with our writer, then `wsl -d kali-linux -- fsck.hfsplus -fn <wsl path>` and our checker. Both must say clean. A Mac or a VM with macOS (`fsck_hfs`) remains the bar for default-on (§0 "Bar").

### 8.3 Unit tests and fuzzing (lean)

- Per building block, the hostile and boundary cases: a split at every record position of a full node, a delete that empties the first and the last leaf, root growth and collapse; an allocator over a full bitmap, one-block holes, the 512-extent cap; cancel half-way through `create_file` leaves the image byte-equal to before except the data blocks; names at 31 bytes / 255 units and one past; a duplicate by case on HFS+ and not on HFSX binary.
- Journal: a transaction cut after step 1, 2 or 3 (a `BlockTarget` wrapper that stops writing after N bytes) mounts with our reader to the state before or after, never in between.
- `fuzz/fuzz_targets/hfs_write.rs` and `hfsplus_write.rs`: random operation sequences (names, sizes, cancels, deletes) on an in-memory base image, then re-mount, check, and re-read every file. Random disk bytes: the writable mount over a fuzzed image must refuse or work, never panic.

## 9. The app (C6)

- A volume opens read-only. Its menu (sidebar row and the volume's context menu) has **Enable writing…** for HFS / HFS+ / HFSX volumes on a writable image or disk; greyed with the refusal reason otherwise.
- The confirmation: what it means (Disk Atlas will change this disk), that the disk should be backed up first, whether it is journaled ("journaled: a crash is recovered by the journal" / "not journaled: a crash may need First Aid on a Mac"), and that macOS's own check has not yet signed this writer off. Buttons: **Cancel** (default) and **Enable writing**.
- Then the source reopens writable (disk: the helper with `writable`), the volume shows a small "Writing on" mark, and New folder, rename, delete, drop and paste go through lane A's transfer queue (one queue per device, §2.2). "Turn writing off" in the same menu closes the writer (`close()`) and reopens read-only. Closing the volume or the app does the same.
- While open for writing, the volume is never also a host target (rule 1), its search index is marked stale and updated from the operations, and a refusal or a `NoSpace` shows in the transfer window with the item.
- Julian's own HFS+ disk is never written in a C unit's test run. Only images are, until he says so for a run.

## 10. Units

| Unit | Builds | Checks |
|---|---|---|
| C2 | §2 interface and errors; `MemTarget`, `FileTarget`, `WritableSlice`; §3.1 allocator; §3.2 B-tree writer; `atlas-hfs::order` (§4.2); classic HFS fork writer core (§3.6) | Unit tests §8.3; `hfs_write` fuzz target compiles and runs 60 s on the seeds |
| C3 | Classic HFS writable mount, refusals, all operations (§5), commit order (§3.4), `check` (§8.1) | §8.2 harness on classic images: every operation, then `fsck.hfs -fn` clean |
| C4 | HFS+ / HFSX: allocation file, B-tree writer on HFS+ keys, attributes-tree delete, fork writer with 8 extents and overflow, names (§4.1), map-node growth | Unit tests; `fsck.hfsplus -fn` on non-journaled HFS+ and HFSX |
| C5 | Journal transaction (§3.5), refusal of dirty volumes (§3.3), stale-journal reset, all operations on journaled volumes, `hfsplus_write` fuzz target | Crash-cut tests; harness on `mkfs.hfsplus -J` images |
| C6 | Helper and IPC write messages (§7), engine `open_writable`, the app (§9) | Screenshots; a write run on an image through the UI; helper write refusal tests (wrong range, non-Apple partition, mounted volume) |

## Changes during build

(One line each, with the unit.)

- C1: the committed `Cargo.toml` on `dev` says `version = "0.1"` for the atlas path dependencies, but the crates are `26.0.2-a`, so a fresh worktree does not resolve. Lane C's uncommitted `Cargo.toml` uses `26.0.2-a`; lanes A and B need the same local change (recorded in `x9-progress/lane-c.md`).
- C2a: `Error::NoSpace` has a third field, `what: &'static str` ("volume full", "too fragmented", "catalog full", "journal too small"), because §3.2 and §3.5 need the reason. The allocator counts `needed` and `free` in blocks; the volume layer converts them for the UI.
- C2a: the classic order table (`atlas-hfs::order`) was **measured**, not taken from a source. Two keys were written into a catalog leaf of a `mkfs.hfs -h` image and `fsck.hfs -fn` (hfsprogs 540.1, a port of Apple's `fsck_hfs`) was asked whether they are out of order: 1,359 runs sorting all 255 one-byte names, then 1,754 further pairs with 0 mismatches. That is the order macOS's own checker enforces, and no code was copied. Measured quirks, still to confirm against a Mac-written volume: bytes 0xE0 to 0xFF each have their own weight, so the upper-case accented letters there do not fold with their lower-case forms; curly quotes sort beside the straight ones; the no-break space equals the space; `ß` sits between S and T.
- C2a: the allocator keeps every bitmap piece it loads (no eviction), at most the bitmap's size (32 MB for 1 TB at 4 KiB blocks). A free run that straddles the hint is seen as two parts, so the one-run fast path can miss it (the parts merge, so this is harmless).
- C2b: the tree writer's `insert`, `replace` and `write_new_fork` take a growth hook argument (`Grow`: `FnMut(min_bytes) -> Result<new tree file length>`); a tree file that already has whole nodes past `totalNodes` is used first, and the hook is asked only when it has none. `no_growth` is the hook that always says `NoSpace "catalog full"`. A node map that cannot cover another node is also `NoSpace "catalog full"` (new map nodes stay C4).
- C2b: `replace` splits the node in place when the new record no longer fits (one code path with insert and delete), instead of delete plus insert; the result is the same tree. The writer pads every record it inserts to an even length; `leaf_record` / `index_record` encoders do not pad the end.
- C2b: `verify_tree` is stricter than the reader: an empty leaf or index node is an error (the writer frees emptied nodes), index key = child's first key is by the comparator (`Equal`), and the whole tree (`totalNodes * nodeSize`) must lie inside the fork. `TreeWriter::open` applies the same header checks and also refuses a node map that does not cover `totalNodes`.
- C2b: `write_new_fork` puts the overflow records into the extents tree writer before it streams any data, so "catalog full" also comes before any data is written. `AlreadyExists.name` from the tree writer is the key in hex (the tree does not know names); C3 maps it to the real name after its own duplicate check.
- C2b: made `KeyRules`, `NodeKind::{from_byte,to_byte}` and `HeaderRecord::rules` visible and `Node: Clone` in `atlas-hfsplus::btree`; `ForkMap::locate` is `pub(crate)`. `btree::fixtures` are thin wrappers over the new encoders; the old reader tests pass unchanged. The in-memory volume the tests and the fuzz target use is `atlas_hfs::fork_write::testing::MemVolume` (feature `test-util`); C3's mount replaces it.
- C3a: `atlas_hfs::check` takes `Arc<dyn BlockSource>`, not `&dyn BlockSource` (§8.1): the B-tree readers (`BTree::open`, `ForkSource`) hold their source, and safe Rust cannot make an `Arc` out of a borrow. Callers have an `Arc` anyway. It returns `CheckReport { problems, omitted, files, folders, used_blocks }` with `is_clean()`, capped at 100 listed problems.
- C3a: `fork_write::write_new_fork[_in]` take `GrowWith` (`FnMut(&mut Allocator, u64) -> Result<u64>`) instead of `Grow`: the fork writer holds `&mut Allocator`, so a growth hook of the extents tree could not take blocks from the same allocator. `no_growth_with` is the hook that refuses. (C2b's `Grow` for `TreeWriter::insert/replace` is unchanged.)
- C3a: **C2b bug found by `fsck.hfs`:** `btree_write::index_record` wrote the key's own length into the length byte of an index record of a tree without variable index keys; `fsck_hfs` ("Invalid node structure") wants the maximum key length there (37 for the HFS catalog, 7 for extents, the HFS+ extents tree's 10), padded as before. Fixed; every comparator must now ignore bytes after the key proper in an index key (the catalog's already did; the btree_write test comparator `plain` and two exact-key asserts were adjusted).
- C3a: `fsck_hfs` 540.1 calls a name of just "." illegal ("replacement name dot\r"). `check_name` refuses "." and ".." (`InvalidName`), a rule §4.2 did not list. Also: `fsck.hfs -fn` returns exit status 0 for a corrupt volume here, so the harness looks for "appears to be OK" in its output.
- C3a: refusals added to §3.3's classic column: a volume that wraps an HFS Plus volume (`drEmbedSigWord` 0x482B), a damaged primary MDB (the alternate was used), a bitmap that overlaps the boot blocks or the MDB or lies outside the volume, and **no room for the alternate MDB** (it must lie after the last allocation block: an image whose block area runs to its end is read-only, since writing the alternate would trample a block). The "metadata area marked free" check is the allocator's reserved ranges: boot blocks plus MDB sector, the bitmap, and everything from the alternate MDB to the end.
- C3a: tree growth. A tree file grows by `max(node size, min(clump, volume/32))` rounded up to whole units of lcm(block size, node size), falling back to the smallest unit when the volume cannot give that much; the new blocks are zeroed at once (they are free blocks until the bitmap commit). The catalog file's extents past the third go to extents-tree records (file 4), kept in step by `sync_overflow`; the extents file keeps its extents in the MDB, so at most 3: a fourth is `NoSpace "catalog full"`. A 512-byte-node tree is also limited to 2,048 nodes by its header node's map record (new map nodes are C4): an `mkfs.hfs` catalog (512-byte nodes) tops out at 1 MiB, about 2,400 folders. Every growth sets the alternate-MDB write for its commit.
- C3a: a new file's record has `filFlags` = 0x82 (record used + thread exists); `fsck.hfs` accepts it with a file thread. A new folder's `dirFlags` is 0. Neither has Finder info, resource fork or clump size. The first operation after mount clears bit 8 before anything else; a `NoSpace` found by the up-front block count comes before that, so it writes nothing at all; one found later ("too fragmented", "catalog full") leaves bit 8 clear (benign: `close` sets it).
- C3a (lead review): a commit that fails part-way (an I/O error after some metadata reached the disk) used to put the in-memory state back while the disk kept part of the commit, so the next operation could hand out blocks the disk already gives to a file. Now the writer is marked failed: every later operation and `close()` return `ReadOnly` and bit 8 stays clear, so a reopen asks for First Aid. Test: `a_commit_that_fails_part_way_refuses_everything_after_and_stays_dirty`.
- C3b: **one commit order for every operation** (§3.4, which gave create and delete separately): flush data → if blocks were taken, the bitmap with this operation's frees withheld (`Allocator::dirty_pieces_before_frees`, the current bits OR those at the last `mark_clean`) → flush → extents, catalog → flush → if blocks were freed, the real bitmap → flush → MDB. A crash anywhere leaks blocks at worst; overwrite (take new, free old) needs both bitmap writes. Tests pin the order with a target that logs write offsets.
- C3b: files without a thread record (most files on Mac-written classic volumes) are supported for rename, remove and overwrite, found by a scan of the catalog writer for the file record with that id, only when no thread exists: O(catalog). After a commit the re-mounted reader has forgotten the threadless file's parent, so reader calls on that `NodeId` say `NotFound` until a re-list (the app re-lists after each operation).
- C3b: moving a folder into itself or a descendant is `ReadOnly { reason }`; the walk up the folder threads stops at 65,536 steps or a repeated id (corruption). Renaming to the same folder and byte-identical name is Ok and writes nothing; a case-only rename rewrites the record in place.
- C3b: `remove` of a folder needs valence 0 **and** an empty listing from the reader (the last commit). `fork_write::read_fork_runs` (through the extents tree writer, bounded, sizes must add up), `remove_overflow_keys`, `remove_overflow` are new; remove and overwrite delete the overflow keys actually read, so a Mac-written grouping of records is handled.
- C3b: `create_dir` or `rename` into a file that has no thread now says `NotADirectory`, not `NotFound`. The fsck harness image is 16 MB (was 32) so a filler can fragment free space cheaply. `fork_write::testing::MemVolume::commit` (test-util only) keeps the old order.
- C4 split in two: C4a (HFS+/HFSX mount, refusals, commit order, names, create folder, copy in, `check`, harness) and C4b (rename, move, remove with the attributes tree, overwrite, new map nodes).
- C4a: the reader shows stored HFS+ names as stored (composed), with no `/` ↔ `:` swap, so the stored name is `decompose(name)` unchanged: `a/b` keeps its `/`; `:` is refused (`InvalidName`), since a stored name never holds one (`filesystems.md`). "Round-trips" means `decompose(compose(units)) == units`, so `e\u{301}` is accepted and is a duplicate of `é`.
- C4a: extra refusals in C4a only: a journaled volume ("journaled volume: writing comes in a later update", lifted in C5) and an HFS+ volume inside an HFS wrapper (old Mac disks; not yet planned). Also refused, as for classic: a damaged primary header with a valid alternate, no room for the alternate header.
- C4a: the alternate volume header is at the target's end − 1024 (the partition's end, where `fsck_hfs` looks), not at `totalBlocks × blockSize`. The free count comes from counting the bitmap at mount, not the header, and the header is corrected on the first commit (a full bitmap scan at mount: 32 MB for 1 TB at 4 KiB blocks, not timed). `lastMountedVersion` stays `'ATLS'` after `close()`.
- C4a: new folders get flag 0x10 on HFSX and inherit it from the parent on HFS+; files get flags 0x0002, an empty resource fork, `textEncoding` 0. Creating inside a private folder is `ReadOnly`. `mount_writable_with` takes the same arguments as `mount_writable` (C5 adds the journal option); `WriteOptions.utc_offset_secs` is unused on HFS+.
- C3a: `test_volume::VolumeBuilder::spare_blocks(n)` (free blocks after the last fork, default 2). The old `hfs_write` fuzz target (building blocks) is now `hfs_blocks`; `hfs_write` fuzzes the writable mount.
- C4b: **new map nodes** (`btree_write`, both formats): when the node map covers no more nodes, node `totalNodes` becomes a map node (kind 2, height 0, one record filling the node, its own bit the first it holds), linked from the last piece of the map (header node or last map node, which must have no forward link), and the tree spans every file node the new map covers. The growth hook is still asked for one node (`min` = node size, as C3a's hooks assume); `alloc_node` tries growth up to three times, since the first may only give the map node. `TreeCheckpoint` carries the number of map pieces so a rollback forgets a map node. `verify_tree` and `TreeWriter::open` already followed map chains; nothing else changed in either `check`. The old "map full: NoSpace catalog full" test became map-node tests (a 512-byte-node tree past 2,048 nodes, grown and emptied again, reopened; rollback of a map node). `atlas_hfs`'s `a_full_catalog_stops_with_no_space...` used that cap to stop: it now uses a 300-block volume (stops with "volume full").
- C4b: `mkfs.hfsplus` refuses catalog nodes under 4,096 bytes (`-n c=2048` is "invalid catalog b-tree node size"), so an HFS+ map node needs a catalog past 30,720 nodes (a 4,096-byte header node's map): the ignored harness `fsck_hfsplus_accepts_a_catalog_with_a_map_node` fills one in memory with 255-unit folder names (44,136 folders, 31,104 nodes, one map node), removes 4,000 and checks with ours and `fsck.hfsplus` (clean). Classic: the harness makes 3,500 folders, the 512-byte-node catalog reaches 1.5 MB (3,072 nodes) and `fsck.hfs` is clean.
- C4b: the attributes tree is opened for writing at mount (`TreeWriter`, comparator `hfs_attrkeycompare`: id, name as binary units, start block) and its dirty nodes are written with the catalog's, before the first bitmap-freeing write. A volume whose attributes tree fails the writer's header checks, or has 8-bit key lengths, is now refused at mount (like the catalog). `TreeWriter::scan_from(key, visit)` is new (a scan from the first record not below `key`); remove uses it for the attribute records of one id and for "has this folder children" (the writer's own catalog view, not the reader's listing).
- C4b: `remove` refuses (Corrupt, before any write but the dirty bit) a file whose fork extents do not add up to its block count or whose size the blocks cannot hold, and an attribute record set that does not add up per name (a fork record's block count against its own extents and its `0x30` continuations; an extents record with no fork record; an unknown record kind). Their blocks are freed with the file only when all of that holds.
- C4b: private folders: the check is at any depth (`in_private_tree` walks the folder threads, bounded at 65,536) and also stops `create_dir`/`create_file` anywhere inside (C4a only looked two levels up). Rename refuses a file or folder inside, and a move into, a private folder.
- C4b: rename touches both parents' `contentModDate` and `attributeModDate` (as `add_child` does) and the item's `attributeModDate`; the item's `contentModDate`, thread dates and the volume counters are unchanged; `encodingsBitmap` bit 0 is set. `overwrite` sets the file's `contentModDate` (from `NewTimes.modified`, else now) and `attributeModDate`, and does not touch the parent. Compressed files are refused for overwrite by `UF_COMPRESSED` (any mode) or a `com.apple.decmpfs` attribute; rename and remove are allowed.
- C4b: `fsck_hfs` counts the items that carry `kHFSHasAttributesMask` (0x0004) against the attribute owners ("Incorrect number of extended attributes"). The writer never writes attributes and keeps every record's flags, so it stays right; a fixture that injects attributes must set the flag. Our checker does not check the flag, but now reports an attribute whose id is no item.
- C4b: known limit: `TreeWriter::delete` has no growth hook. A delete in a tree with no free node, whose parent index node must grow because the next key is longer, fails with `NoSpace "catalog full"` and the item stays.
- C5: **journals with `JIB_NEED_INIT` (flag 4) are refused**, not initialised ("connect to a Mac"). Linux `mkfs.hfsplus -J` images carry flags 5, `lastMountedVersion` "10.0" and an all-zero journal, so a volume made on Linux and never mounted on a Mac stays read-only. The harness gives such images a journal first (`init_journal`: an empty header, flag 4 cleared). Initialising as xnu's `journal_create` does is left for later.
- C5: bit 8 clear is accepted on a journaled volume whose journal is current (`'HFSJ'`) and empty: the journal makes it consistent, as on macOS. It is still refused when the journal is stale. Also refused: the old `JHDR` header format; a journal size or `blhdr_size` that is not a multiple of 512; block-list capacity under 2 or over 65,535. The journal's own header is parsed first ("journal header is damaged"), then the reader's `journal::open` decides on replay.
- C5: in a transaction, every block list carries the header's `sequence_num` (0 read as 1), and the header goes +1 per transaction (the reader reads the header value as "the next transaction's number"). The first list has flags 3, later lists flag 1. After the last list the writer zeroes 32 bytes at the new `end`, so a replay cannot walk into an earlier lap's lists. **Not yet confirmed against xnu's replay:** a crash-cut image goes to a Mac with the default-on check.
- C5: the journaled commit puts the final bitmap in the transaction (no "before frees" step). The alternate header is not journaled and is written after the transaction. `NoSpace "journal too small"` is counted in bytes of ring and comes before any metadata write, so it does not mark the writer failed (new `touched` flag). Writes not aligned to `jhdr_size` are widened with the bytes around them; adjacent blocks share one entry of up to 64 KiB.
- C6 split in two: C6a (helper, IPC, engine writable open) and C6b (the app, §9).
- C6a: `OpenDevice` keeps its payload; the writable open is a **new kind** `OpenDeviceWritable` (0x0204, `path, start, len`), with `WriteDevice` 0x0205 and `FlushDevice` 0x0206. `VERSION` stays 1: an old installed helper answers `UnknownKind`, which the engine shows as "the disk helper needs updating to write". Reads and writes on a writable handle are relative to the range.
- C6a: the range guard is `io::device::write_guard::check_write_range` (pure) / `check_writable` in the **engine**, called by the helper's own open (`device::open_writable`), since the helper crate has no `atlas-partition` dependency. The helper still decides from the disk's map it reads itself. Stricter than §7: the range must also be sector-aligned, inside the disk, not overlapped by any other entry, and **any Windows volume whose disk is unknown** (spanning disks, extents unread) refuses every disk (fail closed, lead review). The handle shares read+write (the helper's read handle on the same disk may be open). Time of check to open: a map changed by another program between the guard and the open is not re-checked.
- C6a: the engine side is `fs::writable::{mount_writable(target, content, utc_offset_secs), open_image_writable(path, start, len), local_utc_offset_secs}`. Writable images are **raw only** in X9 C6 (`image::detect` says Raw); UDIF raw DMGs stay read-only for now ("this image format is read-only"). `HfsWrapped` is refused. `local_utc_offset_secs` is `GetTimeZoneInformation` on Windows (the one new `unsafe`, accepted), 0 elsewhere. The writable target never goes through `CachedSource`.
- C5: our checker counted the blocks of the hidden `.journal` and `.journal_info_block` files twice against the journal on every journaled volume; it now accepts them when they match the info block. `Blank` / `blank()` moved to `test_blank.rs` (`test-util`) for the fuzz target.
- C6b: the writer of a volume is not on `Source`: `Sources.writing` (a side table, `Sources::writer_of`) keeps the 25 `SourceKind::Volume {` match sites unchanged. While writing, `source.fs` **is** the writable fs (one object reads and writes); `Navigation::swap_fs` points every window's history at it. The HFS writer is a third `PortableWriter` backend (`state/hfs_writer.rs`), so drop, paste, New folder and Delete reuse the phone path through `Listing::portable_here`; Rename is new (`RenameTarget::Volume`).
- C6b: the confirmation is a `window.prompt` (Warning) with Cancel first (default and Esc). The journaled line comes from a read-only look at the volume header's attributes bit 13 before the question (`preflight_write`, background); classic HFS says "not journaled"; unreadable says so. A non-raw image is refused before the question.
- C6b (lead review): the engine's `close()` is not final (a later operation dirties the volume again). `HfsWriter` has a gate: every operation holds it shared for its whole run, `close()` holds it exclusively, so turning writing off waits for a running copy and every operation after a clean close is refused ("writing was turned off for this volume"). A failed close leaves writing on.
- C6b: `write_support` reasons appear when the action runs (the footer), not as menu tooltips: asking at menu time takes the volume's read lock, which a long copy holds against. The search index is rebuilt when writing is turned off (`SourcesEvent::VolumeWritten`), not updated per operation. Eject closes the disk's writers before ejecting (a failed close stops the eject); quit closes them in `on_app_quit`; `Drop` is the last line. Rule 1 was already covered by `open_disk_paths` / `guard_open`.
- C6b, not done: cut and paste of rows within or between writing volumes (still the phone wording), Quick Look and Properties windows opened before a write may show the old read mount, an archive inside a written volume keeps the old fs until reopened.
- C6c (cause): the toolbar's New, Rename and Delete were greyed on every non-host folder (`Cmd::disabled_reason` knew only phones' Paste), and the explorer did not redraw when writing changed (it does not observe `Sources`, and the bar's facts are read at render). Fix: `BarFacts` `device_delete` / `device_rename` from the listing's `SourceFacts`, New follows `phone_writable` (New → Text file stays greyed off the host), and `SourcesEvent::WritingChanged` redraws the explorers.
- C6c (cause): the disk header strip and storage bar said "read-only" from a constant; now "…, writing on" while a volume of the disk is under write (`Sources::disk_is_writing`).
- C6c (cause): New folder on a device selected the new folder without the rename field (`select: (name, false)`, from before device rename existed); now it opens the field where the writer renames (`PortableWriter::can_rename`, volumes).
- C6c: the confirmation and the delete question stay native prompts (light on Windows in the dark theme): the app has no alert of its own. GPUI 0.2.2 has `App::set_prompt_builder`, so one themed in-window prompt would replace every `window.prompt` at once; left for Julian to schedule.
