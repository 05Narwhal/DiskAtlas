# Y3 A: writing APFS

Spec: `y2-formats-tabs-drag.md` §8 A0. Plan: `../y3-lanes.md` lane A (and F for the shared pieces). Written by the Opus lead in unit A0, 2026-11-28, from `atlas-apfs` (read module by module), `m7-apfs.md`, `filesystems.md` "APFS", `x9-hfs-write.md`, `y3-ntfs-write.md` §2 (the shared interface), Apple's *Apple File System Reference* and Julian's answers below. A builder who finds this design wrong stops and writes it under "Changes during build" (design README rule 4).

**Bar.** Every written container passes our checker (§9.1) **and `apfsck`** (Linux apfsprogs, in WSL) on every crash cut and at the end (§9.2), and `atlas-apfs`'s reader mounts every crash cut to the state before or after the operation, never in between. **APFS writing stays behind Experimental in Y3** (Julian, A0: no Mac). Leaving Experimental needs macOS's own `fsck_apfs` to accept written containers on a Mac (`tools/y3/mac-check.sh`, §9.3), whenever Julian has one.

**Intent.** External APFS disks and APFS images from Macs become writable from Windows and Linux with APFS's own safety: copy-on-write, so a crash leaves the last checkpoint intact. A copy within one volume is an instant clone (rule 11).

**Non-goals.** Encrypted volumes (the reader does not unlock them: `m7-apfs.md` §9 was designed, not built), sealed system volumes, Fusion containers, the roles of §3, creating or deleting snapshots, creating or deleting volumes, resizing, writing compressed files (decmpfs is kept or dropped, never written, §6.5), the secondary file-system root. **Raw writes on macOS** (macOS mounts APFS and writes it itself: a host operation, as NTFS on Windows; on macOS the APFS writer is used for images only).

## §0 Julian's answers (A0, 2026-11-28)

- **Scope:** core copy-on-write writes, checkpoints, the space manager, the object map; files, folders, hard links, symlinks, extended attributes; a copy within one volume becomes a clone; volumes with snapshots are writable and blocks a snapshot uses are never freed. No snapshot creation or deletion.
- **Refused whatever the scope:** encrypted, sealed system, Fusion, Time Machine backup volumes.
- **No Mac:** APFS writing stays Experimental, checked by `apfsck` and our checker, with a Mac run as a later hand-check line.
- **WSL root** allowed: lane F installs apfsprogs (`mkapfs`, `apfsck`, 0.2.1 in Kali) as root.
- From Y2: Experimental off hides "Enable writing"; the foreign bin is the disk's own (`.Trashes/<uid>` on APFS as on HFS+, Y2 H3's rule).

## §1 Where the code lives (rule 10)

| Crate | Gets |
|---|---|
| `atlas-fs-core` | The shared interface (`y3-ntfs-write.md` §2, unit F1); `alloc::Bitmap` (LSB first) for the chunk bitmaps. |
| `atlas-apfs` | `write/` (new): `volume` (the writable mount, refusals, the operations), `tx` (the transaction: dirty objects, copy-on-write, commit), `checkpoint` (the descriptor and data rings, the checkpoint map, ephemeral objects), `spaceman` (chunk bitmaps, the internal pool, the free queues), `btree` (the B-tree writer for fixed and variable layouts, physical and virtual nodes), `omap` (object map updates with snapshot retention), `fs` (inodes, directory records, extended attributes, data streams, file extents, sibling links), `extref` (the extent reference tree, clones, the snapshot rule), `hash` (directory name hashing), `check` (our checker). The reader's `object::seal` (checksum) is reused. |
| `disk-atlas-lib` | `fs::writable` mounts APFS volumes (`Content::Apfs`: one writer per container, volumes share it, §2); APFS joins `writable_formats()`; the write guard accepts the APFS partition type on Windows and Linux (§8); `trash_dir` for APFS. |
| `disk-atlas` (app) | "Enable writing…" on APFS volumes, the confirmation (§10), clone-on-copy in the transfer queue. |

## §2 The writer's shape

- **One writer per container**, because every volume shares the container's space manager, object map and checkpoints. `atlas_apfs::mount_writable(Arc<dyn BlockTarget>, WriteOptions) -> Result<ApfsWrite>` opens the container; `ApfsWrite::volume(index) -> Result<Arc<VolumeWrite>>` gives one `FileSystem + FileSystemWrite` per writable volume. A volume refused in §3 stays readable through the same writer (its reads see the newest checkpoint).
- All operations go through one `Mutex` on the container writer (X9 §2's model); reads take each volume's `RwLock`.
- **Transactions.** An operation changes objects in memory inside the open transaction (`tx`). The transaction **commits** (§4) when an operation batch ends (the transfer queue tells the writer when it goes idle), after 1 second of open changes, when 64 MiB of metadata is dirty, and on `close()`. A crash loses at most the uncommitted operations; the container is always the last checkpoint. File data is written straight into newly allocated blocks before the commit that makes them reachable (rule 11: from the source to the destination with bounded buffers, no temp file).
- Interface: the shared methods of `y3-ntfs-write.md` §2. APFS implements `create_dir`, `create_file(_with)` (holes become sparse, `compress` is ignored), `overwrite`, `rename`, `remove`, `remove_name`, `check_name`, `write_xattr`, `remove_xattr`, `link`, `create_link` (symlinks only; `Junction` is `Unsupported`), `set_times`, `set_attributes` (the BSD flags hidden and immutable map from hidden and read-only), `clone_file`, `close`. `set_security` is `Unsupported`; owner, group and mode follow §6.1.

## §3 Mounting writable, and the refusals

The read mount first, then these checks, each a `ReadOnly { reason }`, all **before any write**:

| Level | Refused when | Reason shown |
|---|---|---|
| Container | Fusion (`NX_INCOMPAT_FUSION`; the reader refuses it anyway) | "Fusion Drives are read-only" |
| Container | An unknown incompatible or read-only-compatible feature bit | "This APFS container uses a newer feature" |
| Container | The newest valid checkpoint is not the newest one in the descriptor ring (a later one exists with a bad checksum or incomplete map) | "This disk was not ejected cleanly. Connect it to a Mac, or let Disk Atlas open it read-only" |
| Container | The reaper has work in progress (its state says something is being deleted) | "macOS is still deleting something on this disk. Connect it to a Mac first" |
| Container | Any free queue's tree, a chunk-info block or the internal pool fails the writer's stricter checks; the spaceman's free count does not equal the bitmaps' count | "The free-space map is damaged: run First Aid on a Mac" |
| Container | `nx_keylocker` present with a volume we would write that is encrypted | (covered by the volume row) |
| Container | The target is shorter than `nx_block_count` blocks | "The image is shorter than the container" |
| Volume | Encrypted (`APFS_FS_UNENCRYPTED` clear) | "Encrypted APFS volumes are read-only" |
| Volume | Sealed (`INCOMPAT_SEALED`) or a role other than none (system, data, preboot, recovery, VM, update, backup and the rest) | "This is a Mac system volume: read-only" / "Time Machine backups are read-only" |
| Volume | Secondary file-system root (`INCOMPAT_SECONDARY_FSROOT`), incomplete restore, encryption rolling | "This volume uses a feature Disk Atlas does not write" |
| Volume | An unknown incompatible feature (the reader's `check_features` known list) | as the reader |
| Volume | The volume's `modified_by` shows a version of macOS newer than the Apple Reference revision we follow **and** an unknown feature in any object we would rewrite (a node subtype, a record type, an xfield type) | "Written by a newer macOS than Disk Atlas knows" |

**Unknown record types and xfields are kept, never dropped**: the B-tree writer moves records it does not understand byte for byte, and an inode's xfields it does not know are copied when the inode is rewritten. A record type the writer would have to *change* and does not know refuses that one operation (`ReadOnly`), not the volume.

## §4 Copy-on-write and the commit (`write::tx`, `write::checkpoint`)

### 4.1 What a transaction changes

- **Never overwrite a live block.** A block the last committed checkpoint (or the one before it, the fallback) or any snapshot can reach is never written. Every changed object gets a newly allocated block.
- **Physical objects** (the container's object map and its tree nodes, the volume object map trees, the extent reference trees, the snapshot metadata trees, chunk-info and address blocks): a changed node is written to a new block and its parent is changed to point there, up to the root and the object that holds the root (the omap object, the volume superblock).
- **Virtual objects** (the volume superblock, the file-system tree nodes): a changed object is written to a new block and the owning object map gets a new mapping `(oid, xid) → paddr` (§5.2).
- **Ephemeral objects** (the space manager, its free queue trees, the reaper): rewritten whole into the checkpoint data ring at each commit and listed in the checkpoint map.
- Every object written gets its header (`o_oid`, `o_xid` = the transaction's xid, type, subtype) and its Fletcher-64 checksum (the reader's `object::seal`).

### 4.2 The commit order

1. File data (already in its new blocks) → flush.
2. Every new physical and virtual object of the transaction, leaves before the nodes that point at them → flush.
3. The ephemeral objects into the next free slots of the checkpoint data ring, then the checkpoint map block(s) (`CHECKPOINT_MAP_LAST` on the last), into the descriptor ring → flush.
4. The new container superblock (`NXSB`) with `nx_next_xid` + 1, `nx_next_oid`, the ring indexes (`xp_desc_index`, `xp_desc_len`, `xp_data_index`, `xp_data_len`, the next positions), the new omap and spaceman references, into the descriptor ring after its checkpoint map → flush. **The transaction is durable here.**
5. The copy of the superblock in block 0 → flush. (Apple keeps block 0 current; a reader walks the ring anyway.)

A crash before step 4's flush leaves the previous checkpoint the newest valid one, and nothing it reaches was touched. The rings wrap; a slot is reused only when it belongs to neither of the two newest checkpoints.

### 4.3 Freeing blocks

- A block that the new checkpoint no longer reaches is not free yet: the previous checkpoint (the fallback) still reaches it. It goes into the **free queue** (`SFQ_MAIN` for data and volume objects, `SFQ_IP` for internal pool blocks) with this transaction's xid, as macOS does.
- At the start of each transaction, queue entries whose xid is older than the oldest checkpoint we could fall back to (the newest two) are released: their bits cleared in the chunk bitmaps, the chunk-info free counts and `sm_dev.free_count` raised, the entries removed, `sfq_oldest_xid` moved on. A1 measures `mkapfs` containers and the Reference's free-queue text for anything stricter `apfsck` asks.
- Blocks a **snapshot** reaches are never queued: §7.

## §5 Building blocks

### 5.1 The space manager (`write::spaceman`)

- The main device's chunks: chunk-info blocks (CIB, behind address blocks CAB on large containers) give each chunk's bitmap block and free count. A chunk's bitmap is one block, LSB first (`alloc::Bitmap`). A changed bitmap block is copy-on-write like any physical object: new block from the **internal pool**, the CIB entry updated (and the CIB itself rewritten), the old block into `SFQ_IP`.
- The **internal pool** (`sm_ip_base`, `sm_ip_block_count`, its own bitmap blocks) gives blocks to the space manager's own structures, never to file data.
- Allocation for data and objects: next-fit from a hint (kept in memory), one contiguous run first, else the largest free runs; up front for a file's whole length so `NoSpace` comes before any data; a cap of 4,096 extents per file ("too fragmented"). Volume reserves and quotas (`apfs_fs_reserve_block_count`, `apfs_fs_quota_block_count`) are honoured: a volume never takes blocks another volume's reserve holds, and never passes its quota.
- Each volume's `apfs_fs_alloc_count` changes with every block it takes or frees (data, its trees); the container's `sm_dev.free_count` and every chunk's free count stay exact.

### 5.2 The object map (`write::omap`)

- A B-tree of fixed-size keys `(oid, xid)` and values `(flags, size, paddr)`, physical nodes. Updating a virtual object inserts `(oid, new xid) → new paddr`.
- The **previous** mapping of that oid is removed and its block queued (§4.3), **unless a snapshot needs it**: if the old entry's xid is not above the newest snapshot's xid, the old entry stays (the snapshot resolves through it) and its block is not freed. The omap's snapshot tree (`om_snapshot_tree_oid`) is read, never changed.
- Deleting a virtual object (an emptied fs tree node) removes its newest entry under the same rule.

### 5.3 The B-tree writer (`write::btree`)

One writer for the omap trees (fixed keys and values), the file-system tree, the extent reference tree, the free queue trees (fixed) and the snapshot metadata tree (read only here), generic over the layout (`btree::Layout` the reader already parses) and a key comparator:

- **Nodes**: the table of contents (fixed `kvoff` entries for fixed layouts, `kvloc` for variable), the key area growing down from the toc, the value area growing up from the end (or from the info footer in a root), the free space between, and the **free lists** of the key and value areas (`btn_key_free_list`, `btn_val_free_list`): a removed record's space goes on its list and is reused first, else the free space is used. The writer may also compact a node it rewrites (rewrite every record contiguously, empty free lists), which is always valid; it compacts whenever a free list would be needed and the free space is short.
- **Root info** (`btree_info_t` at the end of the root): `bt_fixed` (flags, node size, key and value sizes), `bt_longest_key`, `bt_longest_val`, `bt_key_count`, `bt_node_count`, kept exact.
- **Insert**: descend with the comparator, insert in order, `AlreadyExists` on an equal key. A full node splits in two at the byte midpoint; the new node's first key goes into the parent, recursively; a root split adds a level (the old root's info footer moves to the new root; a non-root node has no footer, so the old root's records are rewritten into a full-size area). Index entries are the first key of their child, as the reader assumes (`btree::Cursor`).
- **Delete**: remove the record. An empty non-root node is freed and its index entry removed, recursively; a root with one child at a level above 0 is replaced by that child (which gains the footer). No merging of under-full nodes (A2 checks that `apfsck` accepts sparse trees).
- **Physical vs virtual**: a physical tree's child pointers are block addresses (`BTREE_PHYSICAL`); a virtual tree's (the fs tree) are oids resolved through the volume omap. The writer gets new oids for new virtual nodes from the volume (`apfs_next_obj_id` is for fs objects; virtual node oids come from `nx_next_oid`, A1 confirms against `mkapfs` output).
- Every node is validated as the reader validates it (`Node::parse`) before the writer touches it. A node in the transaction is changed in memory and written once at commit.

### 5.4 Name hashing (`write::hash`)

Directory records on case-insensitive or normalization-insensitive volumes (every volume made since macOS 10.13) are keyed by `name_len_and_hash`: the length in bytes including the NUL (10 bits) and a 22-bit hash of the name. The reader never computed it (it scans folders, decision 4). The writer must:

- normalise the UTF-8 name to NFD (canonical decomposition), on case-insensitive volumes also case-fold it (Unicode full case folding), take the UTF-32 code points and CRC-32C them, keeping 22 bits, as the Reference describes (its exact seed, complement and bit selection are checked in A1, not assumed). The Unicode version: A1 measures it by hashing every directory name in `mkapfs` containers and in the reader's Mac-made fixtures (`tests/fixtures/`, real images where Julian has them) and comparing with the stored hash; `apfsck` also recomputes every hash, so a mismatch fails §9.2. The tables come from Unicode's own data files through a crate (`unicode-normalization` and a case-folding table generated from `CaseFolding.txt`, both MIT/Apache; rule 7 records them), not from Apple's sources.
- Duplicate check: by the comparator the hash and the folded name give (two names that differ only by normalisation are the same name on every such volume; by case also on case-insensitive ones).

## §6 The file-system records (`write::fs`)

### 6.1 Files and folders

- **New ids** from `apfs_next_obj_id`, then + 1; the volume superblock is rewritten in the same transaction.
- **Folder**: an inode record (`j_inode_val`: parent id, private id = its own id, the four times in nanoseconds since 1970 UTC, internal flags, `nchildren` 0, default protection class, write generation 0, BSD flags 0, owner, group, mode `0o040755`) and a directory record in the parent (`j_drec_hashed_key` + `j_drec_val`: file id, date added, type `DT_DIR`). The parent's `nchildren` + 1 and its modification and change times.
- **File**: an inode (mode `0o100644`, `nlink` 1, the `INO_EXT_TYPE_DSTREAM` xfield with size, allocated size, and the default crypto id) with private id = its own id, file extent records (`j_file_extent_key`: private id + logical offset; value: length and flags, physical block, crypto id 0), a directory record of type `DT_REG`, and the extent reference records of §7.
- **Owner and group**: the parent's (macOS maps "unknown" (99) owners to the current user on external disks with "Ignore ownership" on, and the parent's owner is the right owner when it is not). Mode from the source when it is a Unix file system, else the defaults above.
- **Volume counters**: `apfs_num_files`, `apfs_num_directories`, `apfs_num_symlinks`, `apfs_num_other_fsobjects`, `apfs_last_mod_time`, and the **`apfs_modified_by`** array: the newest entry becomes `"disk-atlas <version>"` with the time and the last xid, older entries shift down (8 kept), as every APFS implementation does. Directory statistics xfields (`INO_EXT_TYPE_DIR_STATS`), where a folder has them, are kept exact up the tree.
- **Rename and move**: the directory record is deleted from the old parent and inserted in the new (new hash, new key); the inode's parent id and, for a hard-linked file, its sibling link (§6.3) change. Both parents' counts and times.
- **Remove**: a file loses its directory record; with `nlink` 1 its inode, file extents, xattrs and data stream go, and its blocks are released through §7. An empty folder (`nchildren` 0) goes with its records.
- **Overwrite**: new extents with new blocks, then the file extent records and dstream size swap in one transaction, the old extents released through §7. A compressed file (`UF_COMPRESSED`, the `com.apple.decmpfs` xattr) loses both and its resource fork xattr, and becomes a plain file with the new data.

### 6.2 Names

UTF-8 as given (APFS stores the name it is handed; normalisation-preserving), 1 to 255 bytes with the NUL, no NUL and no `/` (the display's `:` ↔ `/` follows the reader's decoding: a round-trip test pins it), not `.` or `..`. Duplicates by §5.4.

### 6.3 Hard links

`link` raises the inode's `nlink` and adds a directory record in the new parent; a file with more than one link carries sibling link records (`j_sibling_key`: inode id + sibling id → parent id and name) for **every** link and sibling map records (sibling id → inode id), created when the second link is made, and the inode's name xfield names the primary link. `remove_name` removes one name and its sibling records; the inode goes with the last. Links to folders are refused.

### 6.4 Symlinks and extended attributes

- `create_link(Symlink)`: an inode with mode `S_IFLNK | 0o755` and the `com.apple.fs.symlink` xattr holding the target with its NUL, embedded. Junctions: `Unsupported`.
- `write_xattr`: embedded in the xattr record when the value is at most 3,804 bytes, else a data stream (`XATTR_DATA_STREAM`: its own dstream id, extents and extent references). Names up to 127 bytes with the NUL. `com.apple.decmpfs` and `com.apple.fs.*` names are refused from the app (they are the file system's own). `remove_xattr` releases a stream xattr's blocks.
- A copy from HFS+ or APFS carries Finder info (`com.apple.FinderInfo`), the resource fork (`com.apple.ResourceFork`, a stream xattr) and other xattrs, so Mac files keep their icons, tags and forks. A copy from NTFS carries ADS as xattrs only for `AFP_AfpInfo` and `AFP_Resource` (mapped back to Finder info and the fork); other streams are dropped with a note in the transfer window.

### 6.5 Compression

decmpfs-compressed files read as today, can be renamed, moved, linked and removed, and are rewritten uncompressed by overwrite (§6.1). A clone of a compressed file (§7.2) shares its compressed data and its xattrs. New compressed files are not written in Y3.

### 6.6 Sparse files

`NewFile.holes` (whole blocks inside them) become gaps in the file extents (APFS reads a gap as zeros) and the inode gets `INODE_IS_SPARSE` with the dstream's sparse byte count, as the reader reads them (`volume.rs` `INODE_IS_SPARSE`).

## §7 Extent references, clones and snapshots (`write::extref`)

### 7.1 The extent reference tree

Each volume has an extent reference tree (`apfs_extentref_tree_oid`, physical): records `j_phys_ext` keyed by physical block address, value = length and kind, owning object id, reference count. Every block range a file's extents use is covered by a record; a range shared by clones has a count above 1.

- A new extent: a record with count 1 and kind NEW, owner = the file's private id.
- Releasing an extent (remove, overwrite, `remove_xattr`): find the records covering it **in the live tree**, lower their counts (splitting a record when only part of it is released); a range whose count reaches 0 is removed and its blocks queued (§4.3).

### 7.2 Clones (rule 11)

`clone_file` within one volume: a new inode with its own private id and dstream, file extent records that point at **the same physical blocks**, and every covering extent reference raised by 1 (split where a clone covers part of a record). The inode gets `INODE_WAS_CLONED` and both inodes `INODE_WAS_EVER_CLONED`, as the Reference names them. Xattrs are copied (stream xattrs as clones too). The transfer queue calls `clone_file` for every copy whose source and destination are the same writable APFS volume: a copy of any size is a handful of records. Overwrite and remove of either file never touch the other's data (copy-on-write and the counts).

### 7.3 Snapshots kept (Julian, A0)

A volume with snapshots is writable; its snapshots are never changed and **no block a snapshot reaches is freed**:

- **Metadata**: the omap rule of §5.2 keeps every mapping a snapshot resolves through.
- **Data**: when a snapshot is taken, macOS gives the snapshot the volume's extent reference tree at that moment (`j_snap_metadata_val.extentref_tree_oid`) and the volume starts a new one. So an extent born before the newest snapshot has no record in the **live** tree. The writer's rule: **a released range with no covering record in the live tree belongs to a snapshot: nothing is freed**, and the file extent record simply goes. A range born after the newest snapshot has its live record and is freed by count as in §7.1.
- **To measure (A6)**: whether macOS also records such a release in the live tree (a record of kind DEAD or UPDATE) so that a later snapshot deletion frees the blocks; the Reference's kinds are the starting point, `apfsck` the check, and a Mac-made container with snapshots (Julian's real disks read-only, the reader's fixtures, or a container made by the Mac run of §9.3) the confirmation. Until then the leak is the safe side: a block can stay allocated after its last snapshot is gone on a Mac, never be freed while a snapshot needs it. **A real disk that contradicts this is a stop-and-ask.**
- Volumes whose snapshot metadata tree fails the reader's checks are refused.

## §8 Platforms and devices (lane F)

- **Images**: raw images, partitions in them, fixed VHDs (`y3-ntfs-write.md` §8), and DMGs whose block map is raw chunks only (UDIF raw; X9 C6a left them read-only: F2 opens them for APFS and HFS both, the `koly` trailer and the plist never written). Sparsebundles and compressed DMGs stay read-only.
- **Windows**: Windows does not mount APFS, so a raw APFS partition goes through the helper's `OpenDeviceWritable` with the guard accepting GPT type `7C3457EF-0000-11AA-AA11-00306543ECAC` whose content is an APFS container (the same "no Windows volume on the disk" rule).
- **Linux**: as NTFS (`y3-ntfs-write.md` §8): refused while mounted (the linux-apfs module may have it), udisks2 or direct open.
- **macOS**: images only (macOS mounts and writes APFS disks itself).

## §9 Tests and the checkers

### 9.1 Our checker (`atlas_apfs::check`, public)

Over every checkpoint in the ring that is valid and the newest one in particular:

- every object's checksum, oid, xid ≤ the checkpoint's, type and subtype; the checkpoint map lists exactly the ephemeral objects;
- every B-tree: node structure, key order with the real comparator, index keys = first child key, toc and free lists inside the node and disjoint from the records, root info counts exact;
- the omaps: every virtual oid the fs trees use resolves; no two mappings share a block unless one belongs to a snapshot;
- space: the chunk bitmaps = every block the newest checkpoint reaches + every block the two newest checkpoints' rings hold + every block a snapshot reaches + the free queue entries; the chunk free counts and `free_count` exact; the internal pool likewise; each volume's `apfs_fs_alloc_count` = its blocks;
- the fs trees: every directory record names an inode, every inode but the root has a directory record in its parent (or its sibling links), `nchildren` and `nlink` exact, sibling links and maps paired, hashes recomputed (§5.4), dstream sizes covered by extents, extent references covering every extent with exact counts in the live tree, volume counters exact.

### 9.2 `apfsck` (WSL)

Lane F installs `apfsprogs` (0.2.1-4, Kali) as root in F0; `mkapfs` makes base containers (case-sensitive and case-insensitive, several sizes, block size 4096). The harness (an `#[ignore]` test per operation set, as X9 §8.2): base container in WSL `/tmp`, copied to the scratchpad, operations through our writer, then `wsl -d kali-linux -- apfsck <wsl path>` and our checker, both clean; **crash cuts** (a target that stops after N writes, for every N of a transaction): both clean, and the reader mounts the old or the new state. `apfsck` is GPL: we run it and read its output, never its code (spec §1 rule 8). Where `apfsck` does not check something (its README lists what it skips), our checker is the only check, and the progress file says so.

### 9.3 The Mac run (later, a hand-check line)

`tools/y3/mac-check.sh`: for each container in a folder, `hdiutil attach -readonly -nomount`, `fsck_apfs -n` on each volume, mount read-only, compare the file list and hashes with the `.expect.json` the harness wrote, detach. It also makes, on the Mac, containers with snapshots, clones and hard links for §7.3's measurement. Built in A7, run when Julian has a Mac. Until then APFS writing stays behind Experimental (§0).

### 9.4 Unit tests and fuzzing (lean)

- B-tree writer: a split at every record position of a full node, root growth and collapse, free list reuse, compaction, fixed and variable layouts; the omap rule with and without snapshots; the allocator over a full chunk, the internal pool's own growth, the free queue release; the hash against stored hashes; clone counts through split records; names at 255 bytes and one past.
- Crash cuts as §9.2 for every operation kind.
- `fuzz/fuzz_targets/apfs_write.rs`: random operation sequences (create, copy, clone, link, rename, xattrs, remove, overwrite, cancels) on an in-memory `mkapfs`-shaped base, commit, re-mount, check, re-read every file. Random disk bytes: the writable mount refuses or works, never panics.

## §10 The app

- "Enable writing…" on APFS volumes (behind Experimental) on writable images and Windows or Linux disks; greyed with the refusal reason otherwise. The confirmation: Disk Atlas will change this disk; back it up first; **"APFS keeps the last saved state if the disk is removed while writing: changes from the last second may be lost"**; **"Apple's own check (First Aid) has not yet signed off this writer"**; with snapshots, "Snapshots on this volume are kept unchanged".
- One writer per container: turning writing on for one volume of a container opens the container writer; the other volumes show "Writing on" only when turned on themselves. Turning the last one off closes the writer (commit, then read-only).
- Copies within one writable APFS volume are clones (instant), named "Copy" in the transfer window with "instant (shared until changed)". Delete goes to `.Trashes/<uid>` (Y2 H3's rule).

## §11 Units

| Unit | Lane | Builds | Checks |
|---|---|---|---|
| A1 | A | Measurements (§4.3 free queue release, §5.3 virtual node oids, §5.4 hash version) on `mkapfs` and Mac-made containers; the space manager writer and internal pool | Unit tests; measurements under "Changes during build" |
| A2 | A | The B-tree writer (both layouts, free lists, compaction), the object map writer with snapshot retention | Unit tests; a tree grown and emptied passes `apfsck` |
| A3 | A | Transactions, copy-on-write, the checkpoint rings and map, the commit order, the writable mount and its refusals, `check` | Crash cuts; `apfsck` on an empty transaction and a volume counter change |
| A4 | A | Create folder, copy in (streamed), rename, move, remove, overwrite, names and hashing, extent references | §9.2 harness on case-sensitive and case-insensitive containers |
| A5 | A | Hard links, symlinks, xattrs (embedded and stream), sparse files, the HFS+/APFS xattr carry | Harness; reader round trip |
| A6 | A | Clones and the transfer queue's clone path; snapshots kept (§7.3) with its measurement | Harness with a snapshot-bearing container; clone timing traced |
| A7 | A | Engine and app wiring (§10), `apfs_write` fuzz target, `tools/y3/mac-check.sh` | Screenshots; a write run through the UI on an image; 60 s fuzz |
| F2 | F | UDIF raw DMGs and fixed VHDs writable; the guard for the APFS partition type | Guard refusal tests |

Order and owners: `../y3-lanes.md`.

## Changes during build

(One line each, with the unit.)

- **A1, measurements on `mkapfs` 0.2.1 containers** (64 MiB, 1 GiB, 20 GiB sparse, case-insensitive and `-s`; each `apfsck` exit 0; no Mac-made image exists on this machine, `apfs-snap` needs the linux-apfs module, so **no populated free queue could be measured**):
  - **Space manager layout.** `sm_dev[0]` at 48 (same fields the reader uses). After `sm_ip_base` (176): `sm_fs_reserve_*` 184/192, three free queues at 200 (40 bytes each: count, tree oid, oldest xid, node limit), `ip_bm_free_head` u16 @320, `ip_bm_free_tail` u16 @322, then the three array offsets u32 @324/328/332 = 336/344/352. **The arrays hold what the offsets point at**: one u64 xid at 336 (the live pool bitmap's xid), the live ring slot at 344, `free_next[16]` u16 at 352, the CIB address array from `sm_dev[0].sm_addr_offset` = 384. (My first read took 336 for `sm_version`: wrong; the version field is not there.) `ip_bm_size_in_blocks` = 1, ring `ip_bm_block_count` = 16 (= `ip_bm_tx_multiplier`), live slot 0, free list 1..15. **The pool is sized 3 x (chunks + CIBs)**: 6 blocks (1 chunk, 1 CIB; 64 MiB), 27 (8 + 1; 1 GiB), 486 (160 + 2; 20 GiB), the same in `-s`: live homes, homes the previous transaction queued, and the new homes. In the 64 MiB container the main bitmap marks blocks 0..176 and the whole ring and pool (179..200) used and leaves 177 and 178 free. Chunk bitmaps and the pool bitmap are headerless raw blocks; chunks never touched have `ci_bitmap_addr` 0 and `free == blocks`; a partial last chunk's bitmap marks only real blocks. CIBs are physical objects (oid = paddr). `free_count` = bitmap popcount exactly.
  - **Pool ring (`apfsck` as the oracle).** Rotating the bitmap to a new slot passes (`a1-rotate*.img`, 1 and 3 rotations, wrapping) only when the slot taken from the head is removed from the list **and its `free_next` is set to 0xFFFF**; a live slot with a stale successor is reported "used bitmap marked as free". A slot both live and listed: "same bitmap used twice". A slot neither: "incorrect count of used blocks". A chunk bitmap and its CIB moved to new pool blocks pass (`a1-rewrite.img`) once the old homes are free in the pool bitmap (queued homes need A2's free queue trees to be checkable).
  - **Free queue trees** (empty ones, ephemeral oids 1028 and 1029): node flags 0x7 (root, leaf, fixed), subtype 0x9, `bt_flags` 0xC (**ghosts allowed**, ephemeral), node size 4096, key 16 (`xid`, `paddr`), value 8 (`count`), counts 0 / 1 node. A2 reproduces these. `sfq_tree_node_limit` is 1 (pool) and 4 (64 MiB main) or 116 (1 GiB): the limit scales with the device.
  - **§4.3 release boundary (decided, tested, not measured on a Mac-written queue).** A run queued in transaction `x` holds blocks that only checkpoint `x-1` and earlier reach, so it is released at the start of a transaction once `x` ≤ the xid of the older of the two newest checkpoints. Read as "older than" it holds one generation longer and the 6-block pool of a 64 MiB container would need 8; the code releases at ≤ and 119 consecutive commits on that layout never run out (test). `apfsck` judges this when A3 has queue trees. **Evidence for the boundary:** `mkapfs` sizes the pool at exactly 3 x (chunks + CIBs); with the release at ≤ the older fallback, dirtying every chunk in every transaction fits that pool for 13 transactions, with "older than" it fails on the fourth (test).
  - **§5.3 virtual node oids.** A fresh container has `nx_next_oid` = 1124; the ephemeral and virtual oids 1024 to 1029 (space manager, reaper, volume superblock, fs root, the two free queue trees) come from the one container counter, so new fs tree nodes take `nx_next_oid` and not `apfs_next_obj_id` (the volume's own, 16 on a fresh volume, counts file system objects). `om_tree_oid` and the volume superblock's `apfs_omap_oid` are physical block addresses.
  - **§5.4 hash.** Confirmed on the two names every `mkapfs` volume has (`private-dir` 0x2b29a3, `root` 0x2d9c79; identical case-insensitive and with `-s`, whose incompat flag is 8 instead of 1): CRC-32C (Castagnoli, reflected 0x82F63B78), initial value 0xFFFFFFFF, **no final complement**, over the UTF-32LE code points of the NFD (case-folded) name **without** the NUL, the low 22 bits; `name_len_and_hash` = hash << 10 | length with the NUL counted (`private-dir` = 12). Only lowercase ASCII is measured: **case folding, non-ASCII names and the Unicode version are unverified (A4; `apfsck` recomputes every hash).**
  - **Decisions.** `write` is `pub(crate)` and unreachable until A3 wires it, so the F, N and S lanes' builds are unaffected; `object::seal` lost its test-only gate (the writer needs it). The private bitmap helpers in `write/spaceman.rs` move to `atlas_fs_core::alloc::Bitmap` once F1 is on `dev` (A3's cleanup). A pool bitmap of more than one block (a pool above 32,768 blocks, about 10.9k chunks = 1.3 TiB at 4 KiB) is `Unsupported` for now (Open, A3). `free` refuses block 0, the ring, the pool, blocks that are free and blocks already queued; `alloc` skips them whatever the bitmap says (`reserve` takes the checkpoint rings from A3). The pool is sized for the worst case, so it never grows.
- **A2, measurements and decisions** (`atlas-apfs` commits `ba5980e` to `0e9f30f`; images `X:\disk-atlas-testing\y3-a\a2-*.img`, each `apfsck` clean):
  - **Fixed-layout table of contents.** A node of a fixed tree reserves room for every entry the node could hold, rounded up to 8 (`BTREE_TOC_ENTRY_INCREMENT`): `(4096 - 56 - 40) / (4 + key + value)` = 111 for 16/16 → 112 entries (448 bytes) and 142 for 16/8 → 144 (576 bytes), measured on the `mkapfs` omap and free queue roots. An **index** node's value is the 8-byte child id, so its table is sized for 16/8 (576 bytes in an omap tree); with 448 `apfsck` answered "B-tree node: block … is not sane" for the root of a two-level omap, with 576 it accepts it. A variable tree's table starts at 16 entries (the empty extent-reference and snapshot roots and the four-record fs root of a `mkapfs` volume all have 16, `bt_flags` 0x50: physical and non-aligned) and grows in steps of 8. Free lists are written as offset 0xFFFF, length 0, free space as measured (`off` = bytes of keys).
  - **`sfq_count` is the number of blocks queued, not of keys** (`apfsck`: "Spaceman free queue: wrong block count" for a count of runs). A run of one block is a ghost (no value), as `bt_flags` 0xC allows; both are accepted. Queue entries of the same transaction that touch merge into one run.
  - **`apfsck` accepted:** the container omap rewritten through `OmapWriter` (the volume superblock remapped to a copy, the omap tree and `omap_phys_t` in new blocks, the pool moved, one block on each queue at the checkpoint's own xid); the same with 400 added tombstone entries (a two-level tree, a root over 7 leaves) and with every other one removed again (a sparse tree); and the same grown and emptied again (all 400 removed: the tree collapses to one root leaf); and the volume's file-system tree (virtual, through the volume's object map) rewritten by replacing its first record with itself, so every node on the path moved. Design §5.3's "no merging of under-full nodes" is therefore accepted by `apfsck` on fixed trees. **Not checked by `apfsck`: a variable-layout tree of more than one node** (`mkapfs` fs trees are one leaf and a valid tree of real records needs A4's records); the multi-level variable case is tested against the reader and our own `check` only → A4.
  - **Queue node limits** (`sfq_tree_node_limit`, read from `mkapfs` 0.2.1 containers): the pool's queue is **1 node on every size** (64 MiB, 1 GiB, 20 GiB, case-insensitive), at most about 140 runs; the main queue 4 (64 MiB), 116 (1 GiB), 512 (20 GiB). The worst case this writer can make, every chunk of a 611-chunk container dirtied and one block freed in each, in every transaction for eight transactions, queues up to 1,232 pool blocks and 1,222 main blocks and **fits** (the pool's blocks merge into few runs; the main queue needs about 9 nodes of its 116). A transaction that would not fit makes `commit` fail with `NoSpace` ("free queue full") **before anything changes**; `SpacemanWriter::commit_fits` runs the same dry run, so A3 can commit early instead of failing a transaction whose operations all succeeded.
  - **Free queue trees are ephemeral, so they are rebuilt, not edited.** Design §5.3 listed them under the B-tree writer; they are written whole at each commit (§4.1) by `write::freequeue`: a root leaf, or a root over leaves with ephemeral oids from the caller (`commit_with`), at most `sfq_tree_node_limit` nodes (`NoSpace` before anything changes: the commit's worst case is built as a dry run first). `SpacemanWriter::load_with` reads them through the checkpoint map, so a container with queued frees now loads. A Mac-written queue of more than two levels or with more than the limit is refused.
  - **Root collapse.** A root with one child takes over the child's records only when they fit beside the tree info (§5.3 "replaced by that child"); otherwise the one-child root stays (valid: the reader accepts it).
  - **Object map.** `OmapWriter` reads `om_most_recent_snap` for the retention rule (no walk of the snapshot tree). An oid changed twice in a transaction keeps one entry and the first new block goes straight back; deleting an object whose older mappings a snapshot keeps leaves a tombstone (`OMAP_VAL_DELETED`) at the transaction's xid, so the old mapping does not show through at the present. A removed or replaced entry above the newest snapshot goes with its block. Snapshot retention is tested against a model; **no Mac-made container with snapshots exists here, so it is unverified against `apfsck`** (the Open list).
  - **Interface for A3/A4.** `TreeWriter::{open, create, get, last_le, scan, put(Insert|Replace|Upsert), remove, flush, end_transaction, check, root_id}` over `BlockIo` (read, alloc, free, xid, new_oid) and, for virtual trees, `VirtualMap` (`OmapWriter` implements it). A physical tree's root id changes at each transaction (the owner must store it); a virtual one's is constant. A record (key plus value plus table entry) must fit three to a node as an index entry and one to a node as a leaf record; larger is `Unsupported`.
- **A3, measurements and decisions** (`atlas-apfs` commits `5746976` and `aa0b02a` (block 0 dropped); images `X:\disk-atlas-testing\y3-a\a3-*.img`, and 1 GiB, 20 GiB, 2 TiB and `-s` images in WSL `~/a1/a3-*.img`; every `apfsck` run silent):
  - **Ephemeral objects carry the checkpoint's xid.** An object copied unchanged into the new checkpoint (the reaper, any object the writer does not know) keeps its bytes but gets `o_xid` = the new xid and a new checksum: `apfsck` answers "Ephemeral object: not part of latest transaction" for the old xid. Measured on the first empty transaction.
  - **The pool ring is per block (corrects A1's "slot" wording).** On a 2 TiB `mkapfs` container (16,384 chunks, pool 49,545 blocks): `sm_ip_bm_size_in_blocks` 2, `sm_ip_bm_block_count` 32 (ring *blocks*), the live bitmap is an array of `size` u16 ring indexes at `sm_ip_bitmap_offset` (`[0, 1]`), the free list runs over blocks (head 2, tail 31, next[i] = i + 1), and a bitmap block's home is `sm_ip_bm_base + index`. A new bitmap takes `size` blocks from the head of the list; the old ones join the tail. With `size` 1 this is A1's single slot. The writer handles any size up to 64 and writes the whole bitmap (the "pool bitmap of more than one block" item of A1 and A2 is closed; 2 TiB passes `apfsck` after 13 transactions).
  - **A stale block 0 is accepted.** With block 0 left at xid 1 and the newest checkpoint at xid 2, `apfsck` is silent and our reader mounts xid 2. Step 5 of §4.2 is therefore not needed for either checker; **Decision (Julian, e11300708519b6 and e1130071106295, 2026-11-30): drop step 5.** Block 0 is never rewritten: a torn write of it would make our reader fail (`Container::open` verifies block 0 before it looks at the ring), it only gives the geometry, which never changes here, and a reader takes the newest valid superblock from the ring. The commit order of §4.2 ends at step 4 (the ring superblock and its flush); crash cuts, `apfsck` and the 2 TiB, 20 GiB, 1 GiB and `-s` runs were repeated without it.
  - **Checkpoint placement.** One run of each ring per checkpoint, written without wrapping: after the newest checkpoint's region, else at index 0, never over the newest two. A *wrapping* region (a Mac may write one) is read, kept intact and replaced: a hand-built checkpoint (map at descriptor index 7, superblock at 0, objects at data indexes 158, 159, 0, 1) mounts, takes a commit, and passes `apfsck` before and after. The descriptor ring (8 blocks, 2 per checkpoint) wrapped about every 4 commits and the data ring (160, 4 per) about every 40: 65 commits on 64 MiB and 13 on each larger image pass. **The case where the new run does not fit before the ring's end and jumps to index 0 over a gap was never run** (8/2 and 160/4 divide evenly): it is covered by the placement unit test only.
  - **Release and queue entries at new xids.** 14 volume transactions (xid 2 to 15) and 45 empty ones on the 64 MiB image, `apfsck` after each: queue entries at xid ≥ 2, the release at ≤ the older fallback, pool rotation, `ci_xid`, the pool bitmap's xid, the omap at new xids all accepted. A2's and A1's "unverified at a new xid" items are closed by these runs; the `ip_bm`-ring and `sfq_count` counting hold.
  - **Crash cuts.** Every prefix of the event log of a volume transaction and of an empty one (writes and flushes, every cut) mounts at the old xid before the ring superblock and at the new one from it, passes our checker and `apfsck`, and takes a further commit. A cut after step 3 leaves maps and data at the next xid with no superblock; it is not counted as a newer checkpoint (only superblock-typed blocks are), and the next commit overwrites them.
  - **The changed field is `apfs_last_mod_time`** (a volume superblock written copy-on-write through the container object map): `apfsck` recounts every real counter, so only a field it does not recount can change without fs records.
  - **Not measured:** the reaper refusal keys on `nr_rlcount != 0`; no Mac-written reaper exists here and an idle Mac container may keep a list allocated, which would refuse it. The CAB rewrite against `apfsck` (the 2 TiB image has 131 CIBs and no CABs).
  - **Shape.** `write/checkpoint.rs` (map entries, regions, scan, `build`), `write/tx.rs` (`ContainerWriter`: open and refusals, `begin`, `edit_volume_superblock`, `commit`, `abort`, `commit_due`), `write/mount.rs` (`mount_writable`, `ApfsWrite`, `WriteVolume`, the volume refusals), `check.rs` (public `atlas_apfs::check::check`). Writers read through the target (never the reader's node cache). A failed commit poisons the writer; `abort()` reads the container again. Transactions commit on `commit()`, `commit_if_due()` (open for a second, or 64 MiB of metadata blocks) and `close()`. Object ids and xids stop 2^32 short of `u64::MAX`.- **A4, decisions and measurements** (`atlas-apfs` commits `89a3871`, `5fd3a3d`, `17bc5a6`, `28322c6`, `708d8e4`; images `X:\disk-atlas-testing\y3-a\a4-*.img` and WSL `~/a4`, `~/a1/a3-h8.img`; every `apfsck` run silent):
  - **Shape.** `write/fs.rs` (`VolState`, `Op`: the volume's trees and superblock copy inside the open transaction, create folder, rename), `write/files.rs` (extent reference tree, create file, overwrite, remove), `write/recs.rs` (record encoders, extended fields), `write/hash.rs` (name hash, fold, the order), `write/volume.rs` (`VolumeWrite`: `FileSystem` + `FileSystemWrite`; `ApfsWrite::volume(index)` gives one per writable volume). `check_records.rs` is the checker's file-system pass (`nlink`, `nchildren`, hashes, extent references against file extents, counters).
  - **Name hash with folding (§5.4).** `apfsck` recomputes every hash, so it was the oracle: the folded name is "NFD, full case fold, NFD" (variant `nfd-fold-nfd` of the experiment `real_fold_variants`). **Two ranges disagree and are refused, not hashed wrongly:** the polytonic Greek block U+1F00..U+1FFF on any hashed (case- or normalisation-insensitive) volume, where `apfsck` hashes U+1F80 as if its first part were not decomposed, and, on case-insensitive volumes, letters whose case folding is newer than the table macOS hashes with (Unicode 9 letters fold as the standard says; from U+A7B8 on, and U+1C89, U+1C90..1CBF, U+2C2F, U+2C5F, U+10D50..10D85, they do not). Both say "cannot be written to this volume yet" / "letters whose case macOS folds differently". Case-sensitive volumes take any name. **This contradicts §5.4's "any Unicode name"; Julian asked e1130122725967 (not blocking).** Open item, owner A5.
  - **Extent records.** A physical extent record in the extent reference tree has key type 2 (measured, commit `5fd3a3d`); `apfsck` recounts `apfs_fs_alloc_count`, the block counters and every record count, so the counters are updated in the transaction and written with the volume superblock at the commit.
  - **§3 "written by a newer macOS", as built.** The compound rule (a newer `modified_by` *and* an unknown feature in a rewritten object) is simplified to the unknown feature alone, which is the safer reading: a B-tree whose flags the writer does not know is `ReadOnly("Written by a newer macOS than Disk Atlas knows")` for the operation that opens it (file-system, extent reference and object map trees), an unknown volume feature refuses the volume at the mount. Unknown extended fields of an inode and unknown record types are kept byte for byte (test `what_the_writer_does_not_know_is_kept_…`). The writer stamps its own entry in `apfs_modified_by` (id `disk-atlas <version>`).
  - **Reserves.** `apfs_fs_reserve_block_count` (volume superblock offset 72) of **any** volume refuses writing in the whole container ("A volume of this disk reserves space for itself: write it on a Mac"); the quota (offset 80) is enforced per create. Reserve accounting (§5.1 `sm_fs_reserve_*`) is not built.
  - **`VolumeWrite` commits before every read.** A listing or a lookup after an operation first commits the open transaction (so a reader mounted on the newest checkpoint sees it), which is not one of §2's commit triggers. It costs a checkpoint per read-after-write; A7 decides whether the transfer queue's idle signal and a reader over the open transaction replace it (Open, A7).
  - **Space manager helpers swapped to `atlas_fs_core::alloc::Bitmap`** (A1/A3's carried item): range operations (`count_set`, `find`, `mark_used`, `mark_free`) replace the per-bit loops; the byte-identical re-emit tests, 119 commits, `apfsck` on every A1 and A2 image are unchanged.
  - **Checks that closed carried items.** Crash cuts of create file, create folder, remove, rename, overwrite: every cut is the old or the new listing, passes our checker and `apfsck`, and takes the same change again. The chunk-info address block rewrite: an 8 TiB `mkapfs` container has CABs (the 2 TiB one has none); after 13 transactions the CABs moved and `apfsck` is silent. An emptied chunk (three 150 MB files created and removed on 1 GiB): chunks back to all free with their bitmap block kept, `apfsck` silent. A checkpoint whose run does not fit before the ring's end and starts over at index 0 with a gap behind the newest (hand-built fixture, data indexes 154 to 157 of 160): placement jumps to 0, `apfsck` silent on the base and four commits. A variable-layout file-system tree of many nodes (600 folder entries with names of up to 230 bytes, then 533 removed, on both kinds of container): `apfsck` silent after both steps. A gap in the middle of the ring and a wrap are driven by the long-run test under `apfsck` too.
