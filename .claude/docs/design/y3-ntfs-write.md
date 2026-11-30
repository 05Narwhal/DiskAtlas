# Y3 N: writing NTFS

Spec: `y2-formats-tabs-drag.md` §0.2 (the answers marked Y3) and §8 A0. Plan: `../y3-lanes.md` lanes F, N and S. Written by the Opus lead in unit A0, 2026-11-28, from `atlas-ntfs` (read module by module), `x4-resident-media-ntfs.md` §5, `x9-hfs-write.md` (the writable interface and the HFS writer it proved), the public NTFS documentation (Microsoft's file system and security docs, the Flatcap / Linux-NTFS project documentation, ntfs-3g's manual pages) and Julian's answers below. A builder who finds this design wrong stops and writes it under "Changes during build" (design README rule 4).

**Bar.** Every written image passes our checker (§10.1), `ntfsfix -n` and the ntfs-3g tools in WSL, **and Windows' own `chkdsk` in read-only mode** on the image attached read-only, with Windows reading back the same bytes, streams and ACLs (§10.2). Writing stays behind Experimental and "Enable writing…" (Y2 H1). NTFS writing can leave Experimental once Julian has run it on real disks for a while: that is his call, not a unit's.

**Intent.** NTFS volumes that Windows does not have mounted (images, VHDs, raw unmounted partitions, unlocked BitLocker volumes, and every NTFS disk on macOS and Linux) become writable with everything a Windows user expects to survive: streams, links, compression, sparse files, the USN journal, 8.3 names, permissions and the Recycle Bin.

**Non-goals.** Writing records to `$LogFile` (Julian, A0: the log is reset, §4). Formatting, resizing or defragmenting. Creating or changing EFS-encrypted content. Transactional NTFS. Quota accounting (§6.9). NTFS 1.x and 3.0 volumes (read-only). Writing to a volume the host OS has mounted (Windows: through Windows, as today; macOS and Linux: unmounted first, §8).

## §0 Julian's answers

From Y2 (2026-11-28, kept for A0):

- The NTFS writer is used for images, raw unmounted volumes, and every NTFS disk on macOS and Linux. A Windows-mounted NTFS volume keeps going through Windows.
- "Full" for the first version: the core plus ADS, hard links, reparse points (symlinks, junctions), LZNT1 compressed and sparse files, `$UsnJrnl` records, 8.3 names, `$Secure` inheritance and ACL editing in Properties.
- Checked by Windows `chkdsk` on a VHD and by `ntfsfix -n` in WSL.
- Experimental off: foreign volumes are read-only and "Enable writing" is hidden.
- Foreign bin: the existing `$RECYCLE.BIN\<SID>` most recently used, else the disk's first user's.

From A0 (2026-11-28):

- **`$LogFile`: reset to a clean empty log when writing starts, the volume's dirty bit set while writing, crash-safe write order.** A crash means chkdsk on the next Windows mount, never corruption. Our own log records are a later stage, not Y3.
- **Unlocked BitLocker volumes are writable in Y3** (§9): `atlas-bitlocker` gets an encrypting target.
- **chkdsk:** lanes queue written images; Julian runs `tools\y3\check-ntfs.ps1` elevated at checkpoints (§10.2). Until a report exists, a unit is "done pending chkdsk".
- **WSL root** (`wsl -d kali-linux -u root`) is allowed for installs (apfsprogs, ntfs-3g upgraded from 2022.10 to 2026.9) and for loop devices.

From the Y2 manager review (2026-11-29):

- **A global Recycle Bin** like Windows Explorer's, in Y3 (§11.1, unit S4): the host bin plus every open disk's bin (read-only disks greyed), one merged list with a Drive column, Empty Recycle Bin empties all of them after one confirmation, and Mac deletes write Finder's put-back record so Restore knows the original folder.

## §1 Where the code lives (rule 10)

| Crate | Gets |
|---|---|
| `atlas-fs-core` | The interface additions of §2 (shared with APFS, built in lane F unit F1). `alloc::Bitmap`: a generic run allocator over a bitmap view with a bit order parameter (NTFS and APFS are LSB first). HFS keeps its own allocator: it works and is not touched. |
| `atlas-ntfs` | `write/` (new): `volume` (the writable mount, refusals, commit), `alloc` (clusters over `$Bitmap`), `mft` (record allocation, `$MFT` growth, `$MFTMirr`), `record` (the record encoder, attribute placement, attribute lists, fixups), `index` (the index B+ tree writer and its collations), `runs` (the mapping-pairs encoder), `data` (streaming into clusters, sparse, compressed), `lznt1` (the compressor), `names` (Win32 rules, 8.3 generation), `usn` (`$UsnJrnl` records), `logfile` (the clean check and the reset), `recycle` (the `$I`/`$R` format). `security` (new, lane S): the security descriptor model, `$Secure` reading and writing, inheritance. `check` (our checker). Readers gain what writing needs (`$Volume` information, `$LogFile` restart pages, `$Secure`, `$Extend` files). |
| `atlas-bitlocker` | `write`: `BitLockerTarget: BlockTarget`, the encrypting sector layer (§9). |
| `disk-atlas-lib` | `fs::writable` mounts NTFS (`Content::Ntfs`); NTFS joins `writable_formats()` (Y2 H1); `trash_dir`'s NTFS variant gets its writer (Y2 H3 left the choice rule and a test); the write guard accepts NTFS and BitLocker partitions (§8); fixed VHDs become writable images (§8). The platform device targets for macOS and Linux (§8, shared with APFS). |
| `disk-atlas-helper` | Nothing new in its protocol: `OpenDeviceWritable` already exists (X9 C6a). Its guard learns the new partition types through the engine's `check_write_range`. |
| `disk-atlas` (app) | NTFS in "Enable writing…", the confirmation text (§11), Properties' Permissions tab (§7.4), copy paths that carry streams, attributes, sparse ranges and links (§11). |

## §2 The interface additions (`atlas-fs-core`, lane F, unit F1)

X9's `FileSystemWrite` stays as it is. New methods are added **with default bodies that return `Error::Unsupported`**, so the HFS writers compile unchanged and the app asks `write_support` before it offers anything:

```rust
pub trait FileSystemWrite: Send + Sync {
    // X9: write_support, create_dir, create_file, overwrite, rename, remove, check_name, close.

    /// create_file with the facts a copy carries. Default: create_file, then set_attributes
    /// for what it can, and Unsupported if `holes` or `compress` asks for more.
    fn create_file_with(&self, parent: NodeId, name: &str, data: &mut dyn std::io::Read,
                        spec: &NewFile, progress: &mut dyn FnMut(u64) -> ControlFlow<()>) -> Result<NodeId>;
    /// Named streams (NTFS ADS, APFS and HFS+ extended attributes).
    fn write_xattr(&self, node: NodeId, name: &str, data: &mut dyn std::io::Read, len: u64,
                   progress: &mut dyn FnMut(u64) -> ControlFlow<()>) -> Result<()>;
    fn remove_xattr(&self, node: NodeId, name: &str) -> Result<()>;
    /// A hard link: one more name for `node`.
    fn link(&self, node: NodeId, new_parent: NodeId, name: &str) -> Result<()>;
    /// Removes one name of a node (the one the user reached it by). Default: `remove(node)`
    /// when the node has one name, else Unsupported. The app calls this instead of `remove`.
    fn remove_name(&self, parent: NodeId, name: &str) -> Result<()>;
    /// A symbolic link (and on NTFS, with `LinkKind::Junction`, a junction).
    fn create_link(&self, parent: NodeId, name: &str, target: &str, kind: LinkKind,
                   times: &NewTimes) -> Result<NodeId>;
    fn set_times(&self, node: NodeId, times: &SetTimes) -> Result<()>;
    /// Read-only, hidden, system, archive; on NTFS also compressed (rewrites the data).
    fn set_attributes(&self, node: NodeId, attrs: FileAttributes) -> Result<()>;
    /// Security: the raw self-relative descriptor (NTFS). APFS and HFS+ say Unsupported.
    fn set_security(&self, node: NodeId, descriptor: &[u8], apply: ApplySecurity) -> Result<()>;
    /// An instant copy that shares the data (APFS clones). NTFS says Unsupported.
    fn clone_file(&self, node: NodeId, new_parent: NodeId, name: &str) -> Result<NodeId>;
}

pub struct NewFile { pub len: u64, pub times: NewTimes, pub attributes: Option<FileAttributes>,
                     /// Byte ranges that are holes (sorted, disjoint, inside len). Data in them is not read.
                     pub holes: Vec<Range<u64>>,
                     /// None: as the parent folder says (NTFS: inherits the folder's compressed flag).
                     pub compress: Option<bool> }
pub struct SetTimes { pub created: Option<Timestamp>, pub modified: Option<Timestamp>,
                      pub accessed: Option<Timestamp>, pub changed: Option<Timestamp> }
pub enum LinkKind { Symlink { directory: bool }, Junction }
pub enum ApplySecurity { ThisItem, ThisItemAndInheritors }   // the second re-inherits below (§7.3)
pub struct FileAttributes(pub u32);  // the Windows FILE_ATTRIBUTE_* bits; other formats map what they have
```

`WriteSupport` gains `links: Allowed`, `streams: Allowed`, `security: Allowed`, `clone: Allowed` (all `No` by default). On the read side, `FileSystem` gains `fn security(&self, node) -> Result<Option<Arc<[u8]>>>` (default `Ok(None)`), the raw self-relative descriptor; `atlas_ntfs::security` parses it, and the app depends on that module for the Permissions tab.

New `Error` variants: none needed beyond X9's (`ReadOnly`, `NoSpace`, `AlreadyExists`, `InvalidName`, `NotEmpty`). `NoSpace.what` gains `"MFT full"`, `"index full"` and `"too many links"`.

## §3 Mounting writable, and the refusals

`atlas_ntfs::mount_writable(Arc<dyn BlockTarget>, WriteOptions) -> Result<NtfsWrite>`: the read mount first, then these checks, each a `ReadOnly { reason }` the UI shows. All are read-only checks and come **before any write**.

| Refused when | Reason shown |
|---|---|
| NTFS version is not 3.1 (`$Volume` `$VOLUME_INFORMATION` major.minor) | "This NTFS version (x.y) is read-only in Disk Atlas" |
| `$Volume` flags: dirty (0x0001), resize log file (0x0002), upgrade on mount (0x0004), delete USN underway (0x0010), chkdsk underway (0x4000) | "Windows marked this volume as needing a check: run chkdsk on Windows first" (or the specific flag) |
| `$LogFile` is not clean (§4.1) | "Windows did not shut this volume down cleanly. Open it on Windows and shut down fully" |
| `hiberfil.sys` in the root starts with `hibr` or `HIBR` (any case) | "Windows is hibernated or used Fast Startup on this volume. Start Windows, then shut down fully (Shift + Shut down)" |
| `$MFTMirr` differs from the first `$MFTMirr`-length records of `$MFT` (after fixups) | "The MFT and its mirror disagree: run chkdsk on Windows" |
| The backup boot sector (the volume's last sector) is missing or differs in the fields the reader uses | as above |
| `$UpCase` missing or not 65,536 units (the reader's `fallback` was used) | "This volume's case table is damaged" |
| `$Bitmap` marks free a cluster that a metadata file uses (`$MFT`, `$MFTMirr`, `$LogFile`, `$Bitmap`, `$Boot`, `$UpCase`, `$Secure:$SDS`, `$Extend` files). Checked over metadata files only, so the mount stays fast | "The free-space map is damaged: run chkdsk" |
| `$MFT:$BITMAP` marks free a record that is in use | as above |
| The target is shorter than the boot sector's sector count + 1 (the backup boot sector) | "The image is shorter than the volume" |
| Cluster or record geometry the writer does not handle: record size not 1024 or 4096, index block not 4096 | "Unusual volume layout: read-only" |
| `$Secure`, `$Extend` or `$Extend\$Reparse` missing (every NTFS 3.1 volume has them) | "This volume is missing system files: run chkdsk" |

Per item (`write_support` says why, the app shows it when the action runs):

- **EFS-encrypted files** (`$LOGGED_UTILITY_STREAM` `$EFS`, attribute flag 0x4000): rename, move and delete allowed; content, streams and overwrite refused.
- **Reparse points other than symlinks and junctions** (deduplication, WOF compression, cloud placeholders, WSL special files, AppExecLink): rename, move and delete allowed (delete also removes the `$R` entry); overwrite and streams refused, since the content lives elsewhere.
- **The metadata files** (records 0 to 23, `$Extend` and everything in it) and the root's `System Volume Information`: read-only. `$RECYCLE.BIN` is written only through the bin path (§7.5).
- **Folders with per-directory case sensitivity** (the WSL `setfattr` / `fsutil file setCaseSensitiveInfo` flag): read-only until N0 has measured where Windows stores the flag; if it can be read, writing into them uses binary name comparison.

## §4 Crash safety without the log

### 4.1 `$LogFile`: the clean check and the reset (`write::logfile`)

The reader parses the two restart pages (`RSTR`, or `CHKD` after chkdsk, at offset 0 and at the system page size), with fixups, and the restart area of the newer valid one: LFS version (1.1 or 2.0), `client_in_use_list`, `flags`. **Clean** is: the restart area's "volume is clean" flag (0x0002) is set, or no client is in use (`client_in_use_list == 0xFFFF`), or the whole log is the reset form below. Anything else, and any damage, is not clean (refusal in §3).

**The reset** is the first write of the first operation, before the dirty bit: the log becomes the form Windows itself treats as "empty, initialise on next mount". ntfs-3g's documentation describes filling the log with `0xFF`; Windows may also accept clean restart pages with the rest `0xFF`. **N0 measures which form Windows accepts without a repair**: a Windows-formatted VHD, each candidate written by a test tool, attached by Julian's check script, `chkdsk` read-only and a read-write mount followed by a second chkdsk. The accepted form is written down here under "Changes during build" and is the only one the writer uses. A log already in that form is not rewritten.

### 4.2 Dirty and clean

- The first operation, after the reset: set `VOLUME_IS_DIRTY` (0x0001) in `$Volume`'s `$VOLUME_INFORMATION`, write record 3 and its `$MFTMirr` copy, flush. Windows' boot-time autochk and the next mount then run chkdsk if we never clear it.
- `close()`: flush everything, clear the dirty bit (record 3 and the mirror), flush. As on HFS (X9 §3.4), the engine calls `close()` when the volume closes **and after 2 seconds with no operation**.
- A commit that fails part-way marks the writer failed (X9 C3a): every later operation and `close()` say `ReadOnly`, the dirty bit stays set.

### 4.3 The commit order

Every operation builds its changes in memory, then commits in one order:

1. File data into newly allocated clusters → flush.
2. `$Bitmap` and `$MFT:$BITMAP` with this operation's **allocations** only (frees withheld, as X9 C3b) → flush.
3. MFT records: new and extension records before the records that point at them (a file's record before its parent's index entry; extension records before the base record's attribute list); then index blocks, children before parents; then the `$Secure` streams and indexes, `$Extend` indexes (`$R`, `$O`), `$UsnJrnl` (§6.7) → flush.
4. If anything was freed: `$Bitmap` and `$MFT:$BITMAP` with the frees → flush.
5. `$MFTMirr` if records 0 to 3 changed → flush.

A crash at any point leaves at worst leaked clusters or records, an index entry without a file, or a file without an index entry, which chkdsk repairs. Never two files on one cluster. Rename adds the new index entry before removing the old (a crash leaves two names, chkdsk fixes the link count). Delete removes the index entries first, then frees the record, then the clusters.

Every multi-sector structure (records, `INDX` blocks, restart pages) is written with fresh fixups: the update sequence number goes up by one per write (skipping 0 and 0xFFFF), the last two bytes of each 512-byte stride go into the array, the number goes into the strides.

## §5 Building blocks

### 5.1 Clusters (`write::alloc`)

- Over `$Bitmap`'s data through `atlas-fs-core`'s `alloc::Bitmap` (LSB first), loaded lazily per 64 KiB piece, dirty pieces committed in §4.3 steps 2 and 4.
- Next-fit from a hint, one contiguous run first, else the largest free runs. Up front for the whole length, so `NoSpace` comes before any data.
- **The MFT zone** (the clusters after the `$MFT` data, an eighth of the volume, as Windows reserves) is avoided for file data until the rest of the volume is full, and used first for `$MFT` growth.
- Never hands out the boot sector, the backup boot sector or any metadata file's clusters even if the bitmap says free (§3 refuses such a volume anyway).
- Cap: 4,096 runs per attribute ("too fragmented"), which stays inside the attribute list limits of §5.3.

### 5.2 MFT records (`write::mft`)

- Free records from `$MFT:$BITMAP`. New files and folders get records **from 24 up**; records 16 to 23 are kept for `$MFT`'s own extension records, as Windows does.
- A reused record keeps its slot and gets **sequence number + 1** (wrapping past 0xFFFF to 1). References to it (`$FILE_NAME` parents, index entries, `$R`, `$O`, the USN records) carry that sequence number.
- **`$MFT` growth**: when no free record is left, `$MFT`'s `$DATA` grows by 64 records' worth of clusters (from the MFT zone first), `$MFT:$BITMAP` grows to cover them (resident to non-resident when it no longer fits), the new records are initialised as unused records with valid headers and fixups (N0 measures what `mkntfs` and Windows write there), and record 0 and its mirror copy are written in the same commit. If `$MFT`'s run list no longer fits in record 0, it continues in an extension record from 16 to 23 through record 0's attribute list; past that, `NoSpace "MFT full"`.

### 5.3 The record encoder (`write::record`)

- Header for NTFS 3.1: `FILE`, update sequence at 0x30, `$LogFile` LSN 0 (the log is reset), sequence number, link count, first attribute offset, flags (in use, directory, and 0x04/0x08 for `$Extend` index records), bytes used, bytes allocated, base record reference, next attribute id, the record's own number at 0x2C.
- Attributes **sorted by type, then name (by `$UpCase`), then value for `$FILE_NAME`** as Windows orders them, ids unique in the record, the end marker `0xFFFFFFFF`, every attribute 8-byte aligned.
- `$STANDARD_INFORMATION` in the 72-byte NTFS 3.x form: four times, attributes, owner id 0, **security id** (§7), quota charged 0, **USN** (§6.7).
- `$FILE_NAME`: parent reference, four times, allocated and real size, attributes (including 0x10000000 for folders), reparse tag when the file is a reparse point, name length, namespace (§6.6).
- **Resident or not**: `$DATA` and streams stay resident while the record has room after every other attribute plus 64 bytes of slack; past that they become non-resident and never move back. Folders: `$INDEX_ROOT` resident always; `$INDEX_ALLOCATION` and the index `$BITMAP` once the root overflows (§5.4).
- **Attribute lists**: when a record overflows, an `$ATTRIBUTE_LIST` is created (resident, non-resident past 1 KiB of list), and attributes move to extension records, the largest non-resident ones first; `$STANDARD_INFORMATION` and `$ATTRIBUTE_LIST` stay in the base. Every attribute, including those in the base, has a list entry. Extension records carry the base reference and the base's sequence number. The reader's `node::Ctx` already reads all of this; the writer keeps `MAX_EXT_RECORDS` and `MAX_LIST_ENTRIES` as its own limits.

### 5.4 The index B+ tree writer (`write::index`)

One writer for every NTFS index: `$I30` (folders), `$Secure:$SDH` and `$SII`, `$Extend\$Reparse:$R`, `$Extend\$ObjId:$O`. Generic over a collation:

| Collation | Used by | Order |
|---|---|---|
| `FILE_NAME` (1) | `$I30` | names by `$UpCase`, then by binary units for names equal under folding |
| `NTOFS_ULONG` (0x10) | `$SII` | 32-bit security id |
| `NTOFS_SECURITY_HASH` (0x12) | `$SDH` | hash, then security id |
| `NTOFS_ULONGS` (0x13) | `$R`, `$O` | the key as a sequence of 32-bit words |

- **Nodes**: the root in `$INDEX_ROOT` (resident in the record); below it `INDX` blocks of the index block size in `$INDEX_ALLOCATION`, allocated by the index's own `$BITMAP`. Entries in a node are in collation order; an entry with the "has sub-node" flag carries the VCN of the node of everything smaller; the last entry of every node is the end entry (no key, perhaps a sub-node). **Interior entries are real entries**, unlike HFS.
- **Insert** in the leaf where the key belongs. A full `INDX` block splits at its median entry, which moves up into the parent; a split of the root moves all root entries into a new `INDX` block and leaves the root with one end entry pointing at it (the "large index" flag 0x01 in the index header). The root grows inside its record until the record is full (§5.3), and only then is it pushed down.
- **Delete** from a leaf removes the entry. From an interior node, the entry is replaced by its predecessor (the largest entry of its left subtree), then that leaf entry is removed. An `INDX` block that becomes empty is freed: its pointer is removed from the parent (the parent's next entry, or end entry, takes the sub-node of the emptied side) and its bit cleared. A root with only an end entry pointing at one block collapses back to a small index when the block's entries fit the root. **No merging of under-full blocks** beyond that; chkdsk does not demand a fill level (N2 confirms with a fill test).
- **`$I30` entries duplicate the file's `$FILE_NAME`**: sizes, times and attributes. When a file changes (overwrite, `set_times`, `set_attributes`, a stream that changes the allocated size), the writer updates the `$FILE_NAME` in the record **and** every index entry of that file (one per name), as Windows does on close. A file whose name is both a Win32 and a DOS name has two `$FILE_NAME` attributes and two index entries (§6.6).
- Every node is validated as the reader validates it before the writer changes it, and the tree depth is capped at the reader's `MAX_INDEX_DEPTH`.

### 5.5 Runs (`write::runs`)

The mapping-pairs encoder, the exact inverse of `runs::RunList::extend`: per run a header byte (offset bytes, length bytes), the length, the **signed delta** of the LCN from the previous run in the fewest bytes, and no offset for a sparse run. Round trip against the reader's decoder for every run shape in its tests, plus random lists (fuzz). The attribute's allocated size, data size, initialized size (= data size for everything we write) and, for compressed and sparse attributes, the compressed size, are set from the runs.

### 5.6 Streaming data (`write::data`)

`create_file_with` and `write_xattr` for non-resident data: allocate all clusters up front (the holes excluded, §6.5), stream `data` straight into them in 1 MiB pieces through the target (rule 11: no temp file, no whole-file buffer), zero the last cluster's tail, report `progress`. On `Break` or an error: free the clusters, write no metadata, return `Cancelled` (X9 §3.6). Small data stays resident (§5.3) and is written with the record.

## §6 Features

### 6.1 Alternate data streams

A named `$DATA` attribute per stream; the name is up to 255 units, case-insensitive by `$UpCase` for duplicates, no `:` or NUL. `write_xattr` replaces a stream (new clusters, then the swap, then the old ones freed, as `overwrite`); `remove_xattr` removes it. A copy from the Windows host into a writable NTFS volume carries every stream (`FindFirstStreamW` in the app's copy path, §11); a copy between NTFS volumes carries them through `xattrs` / `read_xattr`. `Zone.Identifier` is copied like any other stream: Windows' own copy keeps it too.

### 6.2 Hard links

`link` adds a `$FILE_NAME` (the new parent and name) to the record and an `$I30` entry in the new parent, and raises the record's link count. NTFS allows 1,024 names per file: past that, `NoSpace "too many links"`. `remove` of a node with more than one name removes **the name it was reached by** (the app passes the parent: `remove` gets a parent-aware variant, `remove_name(parent, name)`, in F1) and lowers the count; the record and its data go only with the last name. Links to folders are refused (NTFS has none).

### 6.3 Reparse points: symlinks and junctions

- `create_link(Symlink)`: a file (or a folder, for a directory symlink) with `$REPARSE_POINT` tag `IO_REPARSE_TAG_SYMLINK` (0xA000000C): substitute name and print name, the "relative" flag when the target is relative. `create_link(Junction)`: a folder with an empty `$I30` and tag `IO_REPARSE_TAG_MOUNT_POINT` (0xA0000003) with an absolute `\??\X:\…` substitute name.
- Both set `FILE_ATTRIBUTE_REPARSE_POINT` (0x400) in `$STANDARD_INFORMATION`, the tag in the `$FILE_NAME` and the index entries, and add an entry (tag, record reference) to `$Extend\$Reparse:$R`. Delete removes the `$R` entry.
- Targets are stored as given and never followed (the reader's rule). The reader's `reparse::tests::symlink` builder becomes the real encoder.
- A host symlink or junction copied into the volume becomes one (the app reads the host's reparse data); a copy out of the volume is as today.

### 6.4 LZNT1 compressed files (`write::lznt1`, `write::data`)

- **When**: a new file in a folder that has the compressed attribute (0x800) is written compressed, as Windows does; `NewFile.compress` overrides it (a copy from a compressed NTFS file keeps compression). `set_attributes` adding or removing 0x800 rewrites the data. Compression needs a cluster size of 4 KiB or less (Windows' rule); otherwise the file is written plain and the flag is not set.
- **Units** of 16 clusters (the `$DATA` attribute's compression unit exponent 4, flag 0x0001). Each unit is compressed with the LZNT1 **compressor** (new, built from the format the decompressor's module notes describe: 4 KiB chunks, the flag-byte groups, the displacement/length split by position). A unit that does not shrink by at least one cluster is stored raw (all 16 clusters). A unit of zeros is a hole (no clusters). A compressed unit takes as many clusters as its chunks need and the rest of the unit is a sparse run, which is how the reader tells the three apart.
- The compressor needs no compatibility beyond "Windows and our reader decompress it to the same bytes": the test is the round trip through `lznt1::decompress_chunks`, `ntfscat` in WSL, and Windows reading the file in the check script (§10.2). Speed: a match finder with a hash chain bounded per position, on the writer's thread pool (one unit per task, written in order): the bar is 200 MB/s on this PC for typical files (traced), so compression never makes a copy feel slower than the disk.
- Overwrite of a compressed file writes compressed again.

### 6.5 Sparse files

`NewFile.holes` (from the source: the host's allocated ranges by `FSCTL_QUERY_ALLOCATED_RANGES` on Windows and `SEEK_DATA`/`SEEK_HOLE` elsewhere; a foreign source's extents) become sparse runs. The file gets `FILE_ATTRIBUTE_SPARSE_FILE` (0x200) and the attribute's sparse flag (0x8000), allocated size counts only real clusters, and data in the holes is not read. Holes are rounded inward to whole compression units of 16 clusters (Windows' sparse granularity on NTFS); the bytes between are written as zeros. A file whose holes are all smaller than that is written plain.

### 6.6 Names and 8.3 (`write::names`)

- **Win32 rules**, because the volume will be read by Windows: 1 to 255 UTF-16 units; no NUL, control characters 1 to 31, `\ / : * ? " < > |`; no trailing space or dot; not `CON`, `PRN`, `AUX`, `NUL`, `COM1`…`COM9`, `LPT1`…`LPT9` (with or without an extension, any case); not `.` or `..`. Refused names say which rule (`InvalidName`). The POSIX namespace is never written.
- Duplicates by `$UpCase` case-insensitive comparison over the folder's entries in every namespace. A case-only rename is allowed and rewrites the entry in place.
- **8.3 names**: generated only where the volume shows it makes them. At mount the writer samples the root and up to 64 folders for files whose long name is not a valid 8.3 name: if any carries a DOS name, the volume generates them (Windows' per-volume `8dot3name` setting is not stored on the volume, so its behaviour is the evidence). Then a new long name that is not 8.3-valid gets a DOS `$FILE_NAME` (namespace 2) beside the Win32 one (namespace 1); a name that already is a valid upper-case 8.3 name is one `$FILE_NAME` in namespace 3. The short name: the long name upper-cased by `$UpCase`, characters outside the 8.3 set dropped, dots but the last removed, first 6 characters + `~1` to `~4`, then first 2 characters + 4 hex digits of a hash of the long name + `~1`, unique in the folder. Windows' own hash is undocumented; chkdsk checks only that DOS names are valid and unique, which this satisfies. Rename regenerates the DOS name; delete removes both.

### 6.7 `$UsnJrnl` (`write::usn`)

- Active when `$Extend\$UsnJrnl` exists with `$Max` (maximum size, allocation delta, journal id, lowest valid USN) and `$J`. Without it the writer writes no records and leaves USN fields at 0.
- Each operation appends **`USN_RECORD_V2`** records (the format in Microsoft's documentation; V3 only if the volume's existing records are V3, which N0 checks) to the end of `$J`: one per reason Windows logs for that change, with the final `USN_REASON_CLOSE` record: create (`FILE_CREATE`), data (`DATA_EXTEND`, `DATA_OVERWRITE`, `DATA_TRUNCATION`), streams (`NAMED_DATA_*`, `STREAM_CHANGE`), rename (`RENAME_OLD_NAME` then `RENAME_NEW_NAME`), delete (`FILE_DELETE`), times and attributes (`BASIC_INFO_CHANGE`), links (`HARD_LINK_CHANGE`), reparse points, security, compression. Each record's USN is its byte offset in `$J`; the file's `$STANDARD_INFORMATION` USN field is set to its last record's USN.
- Records never straddle a 4 KiB page of `$J` (Windows pads to the page with zeros). When `$J`'s data passes maximum size + allocation delta, the start of the stream is turned into a sparse run in whole allocation-delta steps and the lowest valid USN in `$Max` moves up: the same trimming Windows does.
- Disk Atlas's own search index on that volume does not need these records (it is rebuilt when writing ends, X9 C6b); they are for Windows, backup tools and indexers that read the journal.

### 6.8 Object ids

A file with a `$OBJECT_ID` attribute (Windows' link tracking) has an entry in `$Extend\$ObjId:$O`. Delete removes it; copies do not carry object ids (Windows' own copy does not either).

### 6.9 Quotas

When `$Extend\$Quota` shows quota tracking on, the writer sets the quota "out of date" flag in its defaults record, so Windows rebuilds usage on the next mount instead of trusting our counts (N0 confirms the flag's place on a quota-enabled VHD). Our writes never refuse for quota.

## §7 `$Secure`, permissions and the Recycle Bin (lane S)

### 7.1 Reading `$Secure` (`security`)

- `$Secure` (record 9): `$SDS` (the descriptors, each 256 KiB block stored twice, the second copy at +256 KiB), `$SII` (security id → offset in `$SDS`) and `$SDH` (hash, id → offset). An `$SDS` entry header: hash, security id, offset, length, then the self-relative descriptor, entries 16-byte aligned. Both copies are read and compared; a mismatch is reported by the checker, the first valid copy is used.
- The descriptor model: owner and group SIDs, DACL and SACL with their ACEs (type, flags, mask, SID; the object ACE types read but shown as "special"), control bits (protected, auto-inherited). Every length and count checked (rule 2), ACE count capped at 1,820 (the 64 KiB ACL limit).
- `FileSystem::security` returns the raw descriptor for a node (from its `$STANDARD_INFORMATION` security id, through `$SII`).

### 7.2 Writing `$Secure`

- A descriptor is stored once: the writer hashes it (the documented hash: for each little-endian 32-bit word, `hash = hash.rotate_left(3) + word`), looks it up in `$SDH` (hash, then a byte compare of the candidates), and reuses its id. Else it appends an entry to `$SDS` (and its mirror copy), with id = the largest id in `$SII` + 1, and inserts the `$SII` and `$SDH` entries (§5.4). `$SDS` grows by 256 KiB pairs. Unused descriptors are never removed (Windows does not either).
- The file's `$STANDARD_INFORMATION` security id points at it.

### 7.3 Inheritance on create

A new file or folder gets the descriptor Windows would compute from its parent (Microsoft's documented ACE inheritance rules):

- From the parent's DACL (and SACL, if present), the ACEs with `OBJECT_INHERIT_ACE` (files) or `CONTAINER_INHERIT_ACE` (folders) are inherited, marked `INHERITED_ACE`. On a folder, an ACE that inherits to files only keeps `INHERIT_ONLY_ACE`; `NO_PROPAGATE_INHERIT_ACE` stops after one level. Generic rights are mapped to file rights (the documented generic mapping).
- `CREATOR OWNER` (S-1-3-0) and `CREATOR GROUP` (S-1-3-1) ACEs become ACEs for the new item's owner and group; on folders the creator ACE also stays as an inherit-only ACE.
- **Owner and group are the parent's** (there is no logged-on Windows user on the machine that writes). So a file copied into a user's folder belongs to that user when the disk goes back to their PC.
- A parent marked protected still passes its inheritable ACEs on (protection is about what it receives).
- Tests: the inheritance of a set of folder descriptors measured on a Windows VHD (the check script dumps `icacls` for folders it creates with Windows and for the same structure our writer creates; they must match).

### 7.4 ACL editing in Properties (app, lane S)

- A **Permissions** tab in Properties for items on NTFS volumes Disk Atlas reads (read-only when writing is off): owner, then the ACEs grouped by principal with the simple rights (Full control, Modify, Read & execute, List folder contents, Read, Write, Special) as Windows' Security tab shows them, inherited ACEs greyed with "Inherited from <folder>", and an **Advanced** view with every ACE raw (type, flags, mask in hex, applies to).
- With writing on: add a principal, remove one, change its allow/deny boxes, change the owner, **disable inheritance** (convert inherited to explicit, or remove them), **replace all child permissions** (`ApplySecurity::ThisItemAndInheritors`, a background walk with progress that re-inherits below, through the transfer queue). Each change is one `set_security` call, confirmed by the same modal as other writes when it touches more than one item.
- **Principals**: well-known SIDs by name everywhere (Everyone, Authenticated Users, Users, Administrators, SYSTEM, CREATOR OWNER, TrustedInstaller…, from Microsoft's well-known SID list); on Windows, `LookupAccountSidW` / `LookupAccountNameW` for the rest (the one new `unsafe` of lane S, behind `// SAFETY:`); on macOS and Linux, other SIDs show as `S-1-5-21-…` strings and a principal is added by SID string.
- Design per `ui-design.md` and the design-quality rules: dark and light, animated state changes, no clipped text at 640 px.

### 7.5 The NTFS Recycle Bin (`write::recycle`, the `trash_dir` NTFS variant)

- Y2 H3's `trash_dir` already chooses `\$RECYCLE.BIN\<SID>` (the most recently modified existing SID folder; else the owner SID of the root's first folder whose owner is a user SID `S-1-5-21-…`; else the local Administrators SID). Y3 writes into it.
- **Delete to bin**: the item is **renamed** (no copy) to `$R` + six random characters from `A-Z0-9` + its extension, inside the SID folder, and a file `$I` + the same six + extension is created with the Windows 10 layout: version 2 (u64), original size (u64), deletion time (FILETIME), path length in units including the NUL (u32), the original path in UTF-16. The original path's drive letter is the letter in the newest existing `$I` file of that bin (that PC's letter for the disk), else `D:`. Windows then lists and restores it.
- If `$RECYCLE.BIN` or the SID folder is missing, it is created as Windows creates it (hidden and system attributes; the SID folder's descriptor and its `desktop.ini`): N0's measurement VHD has one made by Windows, and S copies its layout exactly.
- Shift+Delete stays "delete permanently" with the modal (Y2).

## §8 Platforms, devices and images (lane F)

- **Images**: raw images and partitions in them (as X9), plus **fixed VHDs** (the data area before the 512-byte footer; the footer is never written), so the chkdsk harness and users' VHDs both work. Dynamic VHD, VHDX, VMDK and VDI stay read-only in Y3.
- **Windows disks**: an NTFS partition Windows has mounted keeps going through Windows (W1, unchanged). A raw write goes through the helper's `OpenDeviceWritable` (X9 C6a), whose guard (`check_write_range`) now also accepts a range that is exactly one partition of type GPT basic data (`EBD0A0A2-B9E5-4433-87C0-68B6B72699C7`) or MBR `0x07` **whose content is NTFS or BitLocker**, on a disk where no Windows volume has an extent (unchanged rule: fail closed). In practice: disks Windows has offline, and NTFS inside images. The helper's service description adds "and NTFS volumes Windows has not mounted".
- **macOS** (built from Apple's documentation, "not driven", a hand-check line): macOS mounts NTFS read-only. "Enable writing…" on an NTFS volume unmounts it first through DiskArbitration (`DADiskUnmount`, the same as `diskutil unmount`), in the confirmation's flow; then the raw device opens writable through **`authopen`** (`/usr/libexec/authopen -stdoutpipe -w -o O_RDWR /dev/rdiskNsM`: macOS's own authorised open, the descriptor comes back over a pipe, no helper of our own). "Turn writing off" closes and remounts (`DADiskMount`).
- **Linux**: a mounted volume (in `/proc/self/mountinfo`) is refused with "Unmount it first", with an Unmount button through udisks2 (`Filesystem.Unmount`). The device opens writable through **udisks2 `Block.OpenDevice("rw")`** (D-Bus, polkit asks for the password), or directly when the user can already open it (the `disk` group). Tested in WSL: the direct path on a loop device as root (`losetup`); the D-Bus path builds, and runs if WSL's systemd runs udisks2.
- These targets are shared with the APFS writer (`y3-apfs-write.md` §8) and are lane F's.

## §9 Writing through BitLocker (lane F, `atlas-bitlocker::write`)

- **First, proof of reading**: `atlas-bitlocker` says it is "not yet verified against a real Windows-made volume". Unit F4 reads the BitLocker VHD that `tools\make-bitlocker-test-vhd.ps1` makes (Julian runs it elevated once, X4 F1) for both AES-XTS 128 and 256 and AES-CBC 128 and 256 (the script gets a parameter per method), and every file's hash matches what Windows wrote. Writing waits for that.
- `BitLockerTarget` implements `BlockTarget` over the unlocked volume: per sector (the FVE sector size), encrypt with the FVEK (XTS: tweak = sector number; CBC: IV = the sector's byte offset encrypted with the FVEK), the exact inverse of the reader's decryption, with read-modify-write for partial sectors. Writes to the first sectors go to their relocated place ("volume header offset"), as reads do.
- **Refused** (the volume stays read-only): the elephant diffuser methods, Vista volumes, a volume whose encrypted size is less than its size or whose FVE state is not fully encrypted (conversion in progress or paused), and any write that overlaps one of the three FVE metadata blocks (an error that marks the writer failed). The NTFS writable mount through BitLocker also checks that those blocks' clusters are marked used in `$Bitmap`, and refuses if not (F4 measures where Windows accounts for them).
- Keys stay in `Zeroizing` buffers; the writer gets no new key type.
- Proof: our writer writes into the BitLocker VHD, the check script unlocks it on Windows (`Unlock-BitLocker` with the test password), runs chkdsk read-only, and compares hashes.

## §10 Tests and the checkers

### 10.1 Our checker (`atlas_ntfs::check`, public)

`pub fn check(source: Arc<dyn BlockSource>) -> CheckReport` (as X9 C3a: problems capped at 100, `is_clean()`). It checks:

- every in-use record: fixups, header, attribute order and ids, attribute lists both ways (every listed attribute exists, every attribute of an extension record is listed), link count = `$FILE_NAME` count;
- every index: node structure, collation order, sub-node pointers to allocated blocks, the index `$BITMAP` = reachable blocks, depth; every `$I30` entry names an in-use record with a matching `$FILE_NAME` (parent, name, namespace), every `$FILE_NAME` has its entry, DOS and Win32 pairs complete;
- space: `$Bitmap` = the union of every non-resident attribute's clusters plus the boot sectors, no cluster in two attributes; `$MFT:$BITMAP` = in-use records;
- `$Secure`: both `$SDS` copies equal, `$SII` and `$SDH` match `$SDS`, every security id in use exists;
- `$R` entries = the reparse points, `$O` entries = the object ids;
- `$MFTMirr` = the first records of `$MFT`; the backup boot sector; the `$Volume` flags after `close()` (not dirty), `$LogFile` in the reset or clean form.

### 10.2 The outside checkers

- **WSL** (kali-linux; lane F's F0 upgrades ntfs-3g to 2026.9 as root): `ntfsfix -n` (the log, the mirror, the dirty flag), `ntfsls -laR` (listing equals ours), `ntfscat` (content and streams, hashed), `ntfssecaudit` (the `$Secure` audit), `ntfsinfo`. Base images from `mkntfs` (with `-C` for a compressed root, `-c` per cluster size) and from Windows (below).
- **Windows, by Julian** (§0): `tools\y3\check-ntfs.ps1`, run elevated at checkpoints. Lanes write each image as a fixed VHD into `X:\disk-atlas-testing\y3-queue\` with `<name>.expect.json` (files, hashes, streams, attributes, links, expected `icacls` lines, expected USN reasons). The script, for each: `Mount-DiskImage -Access ReadOnly`, `chkdsk <letter>:` (read-only, no `/f`; fails on anything but "found no problems"), `Get-FileHash` and `Get-Item -Stream *` for every expected file, `icacls`, `fsutil usn readjournal`, `fsutil reparsepoint query`, then dismount, writing `<name>.report.txt` and a summary line to `y3-queue\summary.md`. With `-Make` it first creates the base VHDs Windows formats (4 KiB and 64 KiB clusters, a compressed folder, 8.3 on and off, USN journal on, quotas on, a `$RECYCLE.BIN` with an item, a few ACL'd folders, a BitLocker VHD per method). If read-only attach stops chkdsk from running, the script attaches a copy read-write instead (F0 decides, written here).
- A unit is **done pending chkdsk** until its images have a clean report; the progress file says which.

### 10.3 Unit tests and fuzzing (lean)

- Per building block, the hostile and boundary cases: an index split at every entry position of a full block, root push-down and collapse, a delete of an interior entry, an emptied leaf; the record encoder at exactly full and one byte past (attribute list created); runs round trip; the cluster allocator over a full bitmap, one-cluster holes and the run cap; LZNT1 round trip on random, zero, incompressible and 4 KiB-boundary data; 8.3 collisions past `~4`; names at 255 units and every forbidden form; a `$Secure` lookup that hits a hash collision.
- Crash cuts: a target that stops after N writes, for N over every write of an operation: our reader mounts the image, our checker reports only leaks or a missing name (never a shared cluster or a broken index), and `ntfsfix -n` runs.
- `fuzz/fuzz_targets/ntfs_write.rs`: random operation sequences on an in-memory base image, then re-mount, check and re-read every file. Random disk bytes: the writable mount refuses or works, never panics.

## §11 The app

- NTFS in "Enable writing…" (behind Experimental, Y2 H1) for volumes on writable images and disks, greyed with the refusal reason otherwise. The confirmation (Y2's modal): Disk Atlas will change this disk; back it up first; **"Disk Atlas does not use NTFS's log: if the disk is removed while writing, Windows checks it the next time it is connected"**; for BitLocker "the disk stays encrypted"; on macOS "macOS will unmount the disk while writing is on". Buttons: Cancel (default), Enable writing.
- The copy path into an NTFS volume carries streams, attributes (read-only, hidden, system, archive), times (all four), sparse ranges, compression (from an NTFS source) and links (host symlinks and junctions), through `create_file_with`, `write_xattr`, `create_link` and `link` (a hard-linked set in one copy keeps its links). A copy from HFS+ or APFS carries Finder info and resource forks as streams named `AFP_AfpInfo` and `AFP_Resource`, as Windows' Services for Macintosh did and as macOS's SMB client writes them (so a Mac reads them back over SMB): Julian may veto this at review.
- Properties: the Permissions tab (§7.4); Streams (exists) gains delete and "save as" with writing on.
- Delete on a writable NTFS volume goes to its bin (§7.5); everything else as for HFS (Y2).

### 11.1 The global Recycle Bin (lane S, unit S4; Julian, 2026-11-29)

Like Windows Explorer's Recycle Bin, which merges every drive's `$Recycle.Bin`, the sidebar's Recycle Bin view merges **every bin Disk Atlas can see**: the host bin (what `trash::os_limited::list` lists today) plus the bin of **every disk, image or partition open in Disk Atlas** whose format has one (`trash_dir`: HFS, HFS+, HFSX, NTFS; APFS once lane A's arm is on `dev`, with no change in S4). Julian's four answers:

1. **Which bins**: host + every open disk. A disk opened read-only shows its bin items **greyed**, with Restore and Delete disabled and the reason "Enable writing on <disk> to restore or delete". A disk that closes drops its rows; one that opens, or whose writing is turned on, adds or enables them (the view listens to the sources' events, no polling).
2. **Layout**: one merged list, like Explorer, with the usual bin columns (Name, Original location, Date deleted, Size, Kind) plus a new **Drive** column: "This PC" or the host volume (`C:`) for host items, the disk's sidebar name for the others. Drive sorts and groups like any column (the existing group-by).
3. **Empty Recycle Bin** empties every bin it can, after **one confirmation** that lists each bin with its item count and size ("This PC: 41 items, 2.3 GB · Mac Disk: 6 items, 120 MB · Archive.img: read-only, skipped"). Cancel is the default. Right-clicking a Drive group header (or the disk's sidebar row) offers "Empty this disk's bin" with the same confirmation for that one disk.
4. **Restore on Mac disks: write Finder's put-back record.** A delete to the bin on HFS+, HFSX (and APFS, through the same `move_to_trash` arm) also writes the item's put-back entry (`ptbL`, the parent folder's path from the volume root; `ptbN`, the original name) into the `.DS_Store` of the `.Trashes/<uid>` folder, as Finder does, so both Disk Atlas and a real Mac's "Put Back" restore it. Items binned before this change, or by a tool that left no record, restore to the volume's top folder (the view says "Original location: unknown").

**Engine** (`disk-atlas-lib` `fs/bin.rs`, beside `trash_dir`; blocking, `&self`, rule 3):
- `list_bin(fs) -> Result<Vec<BinEntry>>`: one entry per binned item: node, name in the bin, original name and folder (or unknown), deletion time (or unknown), size of a file or `None` for a folder (the view's folder size comes from the existing folder-size path). NTFS: each `$I` record (parsed by the existing `mac/trash.rs` `parse_recycle_record`, every length validated, rule 2) paired with its `$R` item; an `$I` without `$R` or an `$R` without `$I` is listed with what is known. HFS+/HFSX/APFS: the items of **every** `.Trashes/<uid>` folder, joined with that folder's `.DS_Store` put-back records (the existing `ds_store` reader); the deletion time is the put-back's if it has one, else the time the rename set on the item (S4 measures which field the rename changes on each format and writes it under "Changes during build"). Classic HFS: the `Trash` folder's items, origin unknown. Bounded: at most 100,000 entries per bin, then `Error::unsupported("the bin has more than 100,000 items")`.
- `restore_from_bin(fs, entries, on_clash)`: a rename back to the original folder (missing folders made again, as Finder and Windows do), then the `$I` file removed (NTFS) or the put-back entry dropped (Mac). A name already taken goes through the existing conflict flow (Y2 D3: Replace / Skip / Keep both). No copy, rule 11.
- `empty_bin(fs, entries)`: each item removed for good (recursive), then its `$I` file or put-back entry; streams progress like Delete. Both are writes: only on a volume open for writing, only after the confirmation (rule 1).
- **The `.DS_Store` writer** goes into a new crate **`atlas-dsstore`** (rule 10: it stands on its own), which takes the reader from `disk-atlas-lib` `mac/ds_store.rs` and adds the writer: it reads every record, adds or drops the `ptbL`/`ptbN` records, and writes a fresh file (header, buddy allocator, the B-tree as one leaf or more), never patching in place. Hostile-input tests on the reader as now; the writer round-trips every `.DS_Store` fixture, and our reader reads its output back. A Mac's Finder reading the record is a "not driven" line for Julian's hand-check (no Mac here).

**App** (the Recycle Bin view and `state/recycle.rs`, owner S):
- Each bin is listed on the background executor, host and disks in parallel, and the rows arrive in batches (rules 4 and 11). The first rows' time, with a 10,000-item host bin and two disk bins, is measured and written in the progress file (rule 5).
- Restore, Delete for good and Empty work across a mixed selection: each item goes to its own bin's path (host items through the existing host path, disk items through the volume's writer, under the same write lock as other disk writes). The toast and undo follow Delete's: a restore can be undone by binning the item again.
- Dark and light screenshots: the merged view with host rows, a writable disk's rows and a read-only disk's greyed rows, and the Empty confirmation.

## §12 Units

| Unit | Lane | Builds | Checks |
|---|---|---|---|
| F0 | F | WSL setup as root (ntfs-3g 2026.9, apfsprogs), `tools\y3\check-ntfs.ps1` and its queue format, the `-Make` base VHDs (Julian runs it once), the read-only-attach decision | Julian's first run of `-Make` and an empty check pass |
| F1 | F | §2 interface, errors, `alloc::Bitmap` in `atlas-fs-core`; `remove_name` | Unit tests; every atlas crate builds |
| N0 | N | Measurements (§4.1 log reset form, §5.2 new record form, §6.7 USN version, §6.9 quota flag, §3 case-sensitive folders), the `$Volume`, `$LogFile` and `hiberfil.sys` readers, the refusals of §3 | One test per refusal; the measurements written under "Changes during build" |
| N1 | N | Cluster allocator, runs encoder, record encoder, MFT record allocation and growth, attribute lists | Unit tests §10.3 |
| N2 | N | Index B+ tree writer with the four collations | Unit tests; the fill test against chkdsk |
| N3 | N | Writable mount, dirty bit and reset, commit order, names (Win32), create folder, copy in, rename, move, remove, overwrite, `check` | Crash cuts; WSL tools; queued for chkdsk |
| N4 | N | ADS, hard links, symlinks and junctions with `$R`, object ids, 8.3 names | WSL tools; chkdsk queue |
| N5 | N | LZNT1 compressor, compressed and sparse writes, `set_attributes` | Round trips; 200 MB/s traced; chkdsk queue with Windows reading the files |
| N6 | N | `$UsnJrnl` records and trimming; quota flag; `ntfs_write` fuzz target | `fsutil usn readjournal` in the queue; 60 s fuzz on seeds |
| S1 | S | `security`: the `$Secure` reader, the descriptor model, `FileSystem::security`; the Permissions tab, read-only | Unit tests; screenshot of the tab on a Windows-made VHD |
| S2 | S | `$Secure` writing, inheritance on create (wired into N3's create path), `set_security`, the editor and "replace all child permissions" (after N3 on `dev`) | `icacls` comparison in the queue; `ntfssecaudit` |
| S3 | S | The NTFS bin (`$I`/`$R`, missing bin created), the app's Enable writing for NTFS, the confirmation, the copy-path carry of §11 | Windows lists and restores the item (queue); screenshots |
| S4 | S | The global Recycle Bin (§11.1): `list_bin`, `restore_from_bin`, `empty_bin`; `atlas-dsstore` (reader moved, writer new) and the put-back record on HFS+ deletes; the merged view with the Drive column, greyed read-only rows, Empty with one confirmation (after S3) | Unit and hostile tests; restore and empty on an HFS+ image and an NTFS VHD (`fsck.hfsplus`, queue: Windows lists what is left); first-rows timing; screenshots |
| F2 | F | Fixed VHD images; the helper guard for NTFS and BitLocker partitions | Guard refusal tests (wrong type, mounted, unknown disk) |
| F3 | F | macOS `authopen` + DiskArbitration target (compile, "not driven"); Linux udisks2 + direct target | Loop-device run in WSL as root |
| F4 | F | BitLocker reading proven on Windows-made VHDs (4 methods), then `BitLockerTarget` and its refusals | Hashes match; writes through it pass chkdsk after `Unlock-BitLocker` |

Order and owners: `../y3-lanes.md`.

## Changes during build

(One line each, with the unit.)

- **F0 (2026-11-29), WSL tools:** kali-linux now has ntfs-3g 1:2026.9.28-2 (`ntfsfix` v2026.9.28, `ntfssecaudit` 1.5.0, `mkntfs`, `ntfsls`, `ntfscat`, `ntfsinfo`) and apfsprogs 0.2.1-4 from the Kali repository (`mkapfs`, `apfsck`; no source built, none read). Measured: `mkntfs -F -Q` on a plain file, then `ntfsfix -n` exits 0 ("processed successfully", volume 3.1), `ntfsinfo -m` works; `mkapfs` + `apfsck` on a 64 MiB file both exit 0. `ntfssecaudit` does not take a plain image: it says "Could not get the NTFS ACL, check whether file is on NTFS", so it audits files on an **ntfs-3g mount** (with `-o permissions` or a user mapping); N/S run it on a loop-mounted copy, not on the image file.
- **F0, read-only attach decision (§10.2):** `check-ntfs.ps1` attaches each queued VHD read-only and runs `chkdsk <volume>` without `/f`. Judged by exit code only (0 = clean), never by text. A nonzero exit with a full report is a failure. Only "chkdsk could not run" (exit 3 with under 8 lines of output) falls back to a read-write **copy** under `y3-queue\work\`, deleted afterwards; chkdsk never gets `/f`. The report names the path taken. The volume is addressed by letter if present, else its `\?\Volume{GUID}\` path (no dependence on drive letters). Queued VHDs need a GPT or MBR with one NTFS partition. Base VHDs from `-Make` go to `X:\disk-atlas-testing\y3-bases\` (not the queue). The schema of `expect.json` is in the script header. Not yet driven elevated (see the F0 Open block).
- **N0, where the crate work lives.** `atlas-ntfs` is its own git repo (`Libraries/Rust/atlas-ntfs`), so lane N builds in a sibling worktree `Libraries/Rust/atlas-ntfs-y3n` on branch `y3-n-ntfs` (its `../atlas-fs-core` still resolves to the real one, so F1 arrives on rebase). Julian's uncommitted version bump in `Cargo.toml` and `fuzz/Cargo.toml` is copied in and never committed, so `git -C atlas-ntfs merge --ff-only y3-n-ntfs` works over his dirty `main` (the X9 pattern).
- **N0, measured with `mkntfs` 2022.10 (ntfs-3g 2022.10; `ntfsinfo`, `ntfscat`, `xxd`) on 64 MiB / 4 KiB-cluster and 32 MiB / 1 KiB-cluster images (`X:\disk-atlas-testing\y3-n0\`):** `$LogFile` is 2 MiB of `0xFF` (the reset form, §4.1); unused MFT records are all zero (no `FILE` header, no fixups); `$VOLUME_INFORMATION` is 16 bytes: 8 reserved, version 3.1, flags 0; records 1024 bytes, index block 4096, `$MFTMirr` 4 records. Both images pass `preflight`. Re-measure on F0's Windows-made VHDs: the Windows forms may differ.
- **N0, not measurable without Windows (carried):** (a) the form of the log reset that Windows accepts without a repair (§4.1; provisional: all `0xFF`, the form `mkntfs` and `ntfsfix -l` write) -> N3, with the candidates attached through F0's `check-ntfs.ps1`; (b) the unused-record form Windows leaves in a grown `$MFT` (§5.2) -> N1, read from F0's `-Make` VHDs; (c) the `USN_RECORD` version on a journal Windows made (§6.7) and the quota "out of date" flag's place (§6.9) -> N6, from the same VHDs; (d) where Windows stores the per-folder case-sensitivity flag (§3) -> N3 (folders with it stay read-only until measured).
- **N0, preflight differences from §3.** (1) The `$MFT:$BITMAP` check reads the bitmap and probes only records the bitmap calls free, at most 65,536 probes, instead of every record: full coverage of the bitmap bytes, bounded reads. The full cross-check is N3's `check`. (2) `$UpCase` must also fold the ASCII letters like Windows' table (a 128 KiB table of zeros has the right size and would order every name the same). (3) The volume flag refusals each have their own text; 0x0008, 0x0020 and 0x8000 are not refusals. (4) The per-item restrictions (EFS, foreign reparse points, metadata files, case-sensitive folders) are not built in N0: they belong to the operations in N3. (5) `$MFTMirr` is compared over its first four records only (what the writer keeps in step, §4.3 step 5), with the update sequence number left out of the comparison.
- **S1 (2026-11-29):** `FileSystem::security` is already in `atlas-fs-core` (commit `c3def5c`, signature as §2, default `Ok(None)`); F1 does not add it again. S committed `atlas-ntfs` `768c7ab` (the `security` module, `StdInfo.security_id`, `Node.sii_*`, `index::lookup_view`, the secured test volume, the `ntfs_security` fuzz target) straight onto `main` of that repo, by pathspec over Julian's dirty version bumps, and `atlas-fs-core` `c3def5c` the same way. Lane N builds in its own worktree (the N0 note above) and meets both as a rebase of `y3-n-ntfs` onto `main` before its fast-forward; the likely overlaps are `lib.rs`, `node.rs`, `attr.rs` and `test_volume.rs` (S1 added one `pub mod secured;` line there).
- **S1:** Properties has no tabs (sections that fold), so §7.4's "Permissions tab" is the existing `Permissions` section, which now also shows the owner, group, inheritance, the entries and an Advanced group. Principals show as well-known names or `S-1-5-21-...` text until S2 adds `LookupAccountSidW`; greyed inherited rows and "Inherited from" come with S2's editor.
- **S1:** `$SDS` copies are accepted only when the entry header agrees with `$SII` (id, offset, length), the descriptor's hash is the stored one and it parses; the first valid of the entry and its mirror (+256 KiB) is used, else an error (no guessing).
- **F1 (2026-11-29), `remove_name` default:** §2 says the default calls `remove(node)` when the node has one name. The trait has no lookup for a node's name count, so the default returns `Unsupported` (documented) and the caller falls back to `remove` where `WriteSupport::links` is not allowed. A format with hard links (NTFS N4, APFS A5) implements `remove_name`. The app's delete path (`state/hfs_writer.rs`, which today walks nodes only) must call `remove_name(parent, name)` where `links` is allowed: carried to S3 (Open item of F1).
- **F1, `WriteSupport::all()`:** it now means the four basic operations only; `links`, `streams`, `security` and `clone` are `No("not supported for this format")` (`WriteSupport::no_extra()`) until a format opts in field by field. The two struct literals in `atlas-hfs` (commit 43c47c5) and `atlas-hfsplus` (commit f1f39f6) now end in `..WriteSupport::all()`; no other literal exists in the atlas crates, the app or the helper.
- **F1, trap for implementors:** wrappers that forward `FileSystemWrite` (`Forward` in `atlas-fs-core`, `Batch` in `atlas-hfsplus`) must forward every method with a default body, or the implementor's version is skipped. `Forward` does for all new ones (test `create_file_with_default_refuses_before_writing_then_sets_attributes` runs through `batch`). `atlas-hfsplus`'s `Batch` does not forward them yet; harmless while HFS+ implements none of them, a fix for whoever gives HFS+ a new method.
- **F1, `alloc::Bitmap`:** generic over `BitStore` (a slice or a piece-wise store with dirty-piece tracking) and `BitOrder` (`Lsb` for NTFS and APFS, `Msb` for HFS-style maps); `Request` has a window, exclusions, a run cap and next-fit with a hint; every call is range-checked and returns `NoSpace` (what: "volume full" / "too fragmented") or a `Corrupt` error, never panics.
- **N1, `alloc` is local (deviation).** `write::alloc` (`Bits`, `ClusterMap`) is built inside `atlas-ntfs` because F1's `atlas-fs-core` `alloc::Bitmap` is not on `dev` yet (N1 needs nothing from F). It has the shape that replaces it: lazy 64 KiB pieces, dirty pieces, a 64-bit word scan, withheld frees, savepoints, padding bits kept, protected ranges. N3 (after F1) swaps `Bits` for the shared type or keeps it. Timed (rule 5, release): one allocation of 600 clusters that has to find the only hole at the end of a full 32 MiB bitmap (268 million clusters) takes 17.7 ms, including loading all 512 pieces.
- **N1, measured on Windows-made volumes (`base-4k.vhd`, `base-64k.vhd` from F0's `-Make`, read only, never attached; test `measure_windows_unused_records`, env `Y3_N1_VHDS`; a fresh format stands in for a grown `$MFT`):** records are 1024 bytes on both (4 KiB and 64 KiB clusters). **4 KiB volume:** 256 records, `$MFT:$BITMAP` non-resident (4104 bytes), the 221 free records are **all zero** (no `FILE` header). **64 KiB volume:** 64 records, bitmap non-resident (8 bytes), the 29 free records are **valid `FILE` records with flags 0** (not in use), sequence number = the record number, a `$STANDARD_INFORMATION` in them (288 bytes used), update sequence 1. **On both, bits 16 to 23 are clear while those records are not in use.** Consequences: (1) the writer writes the new records of a grown `$MFT` **all zero** (Windows itself leaves that form, so chkdsk accepts it); (2) a slot from 16 to 23 is judged free by the bitmap **and** the record's header (`mft::RecordMap::alloc_low`), because the bitmap alone does not mark them; (3) a free record's sequence number is read from its old header if it has `FILE` (else 0) and goes up by one when the record is handed out (so the 64 KiB form's 43 becomes 44, a zeroed record gets 1). Carried item (b) of N0 is closed.
- **N1, placement rules the design did not spell out.** (1) `$MFT`'s `$DATA` extent at VCN 0 stays in record 0 (`Placement::pin_first_extent`), because the reader finds the extension records through it; the later extents go to 16 to 23. (2) A file that already has extension records gets them back first with their sequence numbers (`Placement::reuse`); the ones no longer needed come back in `Placed::freed`. (3) Attributes that share an extension record get fresh ids there. (4) A resident `$MFT:$BITMAP` becomes non-resident at the first growth (Windows keeps it non-resident on both measured volumes). (5) `flatten` merges a base and its extension records for `place`; the old list's clusters are the caller's to free.
- **S2 (2026-11-29), what is built and what waits.** N3 and F1 are not on `dev`, so S2 is split with Julian's answer (e1129174623661, "Resume S2 after N3"). Built now, pure and tested: `security::encode` (descriptor and ACL back to bytes, canonical order), `security::inherit` (`inherit` for create, `reinherit` below), `security::edit` (rows grouped by principal, set rights, remove, owner, disable and enable inheritance, `inherited_from`), `security::store` (the `$SDS`/`$SII`/`$SDH` plan: where an entry goes, its hash and id, `Secure::find` through `$SDH`). Waiting for N2's index writer, N3's mount and F1's `set_security`: the plan carried out on a volume, `Ntfs::set_security`, replacing N3's `SecurityFor` create hook, the re-inherit walk, the Properties editing controls.
- **S2, measured on Windows-made volumes (`acl-folders.vhd`, `recycle-item.vhd`, read only):** (1) the root directory (and so, probably, the system files) of a Windows-formatted volume has **no security id**: its `$STANDARD_INFORMATION` is the 48-byte form and the record holds a **`$SECURITY_DESCRIPTOR` (0x50) attribute** with the descriptor itself (228 bytes resident on the 4 KiB-cluster volume). `Ntfs::security` now falls back to it (resident only, parsed before it is returned); S1's read missed the root's permissions. A writer that changes the root's permissions has to cope with it: S2's `set_security` for such a node stores the new descriptor in `$Secure`, writes the id into a 72-byte `$STANDARD_INFORMATION` and removes the 0x50 attribute. **Julian decided this (e1129180357fc7, 2026-11-29): move to `$Secure` and upgrade the record**; that the result passes chkdsk is checked through the queue when N3's record editing exists. (2) `encode(parse(d))` returns the bytes Windows wrote for every descriptor of the five volumes read (acl-folders, recycle-item, base-64k, 8dot3-on, compressed-folder: 4 to 8 descriptors each). (3) `inherit(root, folder)` gives, ACE for ACE and in the same order, the inherited entries Windows put on the folder `shared` below the root: the split into an effective ACE (flag 0x10, mapped mask 0x1F01FF) and an inherit-only one (0x1B, generic mask 0x10000000), in the parent's order, after the explicit entries. Only two inherited children exist on these volumes (`shared`, and one folder on `recycle-item`), so the sample is small: the chkdsk queue and `icacls` (design §7.3, last line) still decide the rest, with more folder shapes (no-propagate, file-only entries, CREATOR OWNER on a file).
- **S2, Properties:** the Permissions section groups the allow and deny entries of one principal into one row, greys inherited rows and names the folder an entry came from by walking up to 32 ancestors (`edit::inherited_from`, the descriptors read on the background executor). Names of local and domain accounts come from `LookupAccountSidW` (`platform/accounts.rs`, the lane's one `unsafe`, with a `// SAFETY:` comment); other systems show the `S-1-5-21-...` text.
- **S2, the crate commit and lane N's rebase.** S committed `atlas-ntfs` straight onto `main` again (by pathspec, over Julian's version bumps). Overlaps for `y3-n-ntfs`: `lib.rs` (the `Ntfs::security` fallback), `node.rs` (`Node.sdh_root`, `sdh_alloc`, `own_security`), `attr.rs` (`attr::SECURITY_DESCRIPTOR`), `security.rs` (`pub mod` lines, `Secure.sdh`). `src/security/` is new and S's alone.
- **N2, the writer's shape (`atlas-ntfs` `write::index`, commits `fed6f0f` and `9a3269b` on `main` of that repo).** `IndexWriter<S: IndexStore>` holds the root node and the `INDX` blocks it touched in a lazy cache; reads go through `IndexStore::read_block(byte offset)`, validated by the reader's own `check_block`, `parse_root` and `parse_entry` (factored out of `index::Tree`, no second parser). `finish()` returns `Changes`: the dirty blocks **children before parents with fresh fixups, the root value, the index `$BITMAP`, `blocks_total` (what `$INDEX_ALLOCATION` must cover), the freed VCNs and the "large" flag**. N2 allocates no clusters: N3 grows `$INDEX_ALLOCATION` to `blocks_total`. Operations: `insert` (`Added`, `Exists`, `FoldCollision`), `replace`, `remove`, `get`, `find_folded`, `entries`, `check`, `fit_root`. A writer that returned an error is poisoned (every later call is `ReadOnly`): N3 drops it and reloads, nothing was written.
- **N2, write order (carried to N3).** The root lives in the MFT record and must be written **after** the new blocks it points at; read literally §4.3 step 3 writes records before index blocks, which would let a pushed-down root reach the disk before its block (a crash then drops every entry of the folder). N3 writes `Changes.blocks` first, then the record with `Changes.root`.
- **N2, interior entries and emptied blocks (departs from §5.4's wording).** §5.4 says an emptied block's pointer is removed from the parent and the next entry takes its sub-node. That leaves interior entries without a sub-node, which this design keeps out of every tree it writes: every entry of an interior node (the end entry too) has a sub-node and all leaves are at one depth (`check()` verifies it). An emptied leaf is instead freed together with its separator entry, and the separator goes back through the normal insert path (`pending`, after the delete). Deleting an interior entry replaces it by its predecessor; that can make the node larger (the predecessor is longer, and gains the 8-byte sub-node pointer), so the node splits or the root pushes down like after an insert (the model test counts that path: it ran). A root with only an end entry whose single block fits it again takes the entries back and frees the block. Loading refuses a node that mixes entries with and without sub-nodes (`Unsupported`).
- **N2, the file name order.** `FILE_NAME`: fold by the volume's `$UpCase`, then compare the binary units, as §5.4 says; ordering with the fallback folding is refused. So two names that fold equal have a fixed order (ntfs-3g stores `a` and `A` side by side in a POSIX folder; `posix_names_that_differ_only_in_case_stay_apart` writes such a folder and reads it back with the folding table). `get`, `remove` and `replace` match the **exact** name; `find_folded` matches by folding alone and gives N3 the stored name to remove by; an insert whose name folds equal to a different stored name is `FoldCollision` (N3 refuses it, §6.6). The view collations compare 32-bit words (`$R` key: tag, then the file reference as low word, high word; test: record 1 / seq 5 sorts before record 2 / seq 1).
- **N2, measured on Windows (`Y3_N2_VHDS=... cargo test --lib windows_indexes -- --ignored`: the root folder's `$I30` and `$Secure:$SDH`, `$SII` of F0's `base-4k`, `base-64k`, `acl-folders`, `compressed-folder`, `recycle-item`, `usn-on`, read only, never attached).** (1) Every index on all six volumes opens, `check()` is clean, and the writer's re-encoding of **every node is byte for byte what Windows wrote**, `$SDH`'s `II` tail and `$SII` included, except the padding after a name key, which Windows leaves stale (we write zeros). (2) **In a 4 KiB `INDX` block Windows starts the entries at 0x58** (index header entries offset 0x40), not at 0x40 as ntfs-3g does; the writer now does the same for blocks of 4 KiB and up (smaller blocks start after the update sequence array). (3) With 64 KiB clusters and 4 KiB blocks the VCN unit is 512 bytes and `$INDEX_ALLOCATION` is a whole cluster (16 blocks, one in use): `open` takes `blocks_total` from the attribute and the bitmap's 8 bytes, as measured. (4) `$SII` of the `usn-on`, `quota-on` and `8dot3-on` volumes has no `$INDEX_ALLOCATION` (a root-only index). Every measured Windows index has at most one leaf block, so deeper trees are not measured yet.
- **N2, rule 5 (release build, 4 KiB blocks, `index_speed`):** 200,000 sorted `$I30` inserts 267 ms (1.3 us each), `finish` 37 ms, 20,000 gets on a cold tree 60 ms, 100,000 removes 179 ms. A split of an entry added at the very end (or start) of a node keeps the old block full (6,265 blocks for the 200,000 names instead of 11,804 with a median split): copying a folder in name order is the common case.
- **N2, not decided by the design and left for N4:** the layout of `$R` and `$O` entries without data (data offset and length 0 in the header, or an offset past the key). The writer keeps the raw first eight bytes of a data-less view entry as it read them and writes zeros for a new one; the reader's `lookup_view` (`view_data`) rejects an offset of 0. N4 measures a Windows `$R` entry and settles both.
- **F2 (2026-11-29), where the image targets live (rule 10):** `atlas-vhd` gets `vhd::VhdTarget` and `atlas-dmg` gets `udif::UdifTarget` (both `BlockTarget`, each with a read-only `check`), committed on branch `y3-f2` of a sibling worktree (`atlas-vhd-y3f2`, `atlas-dmg-y3f2`, Julian's version bumps copied and not committed) and fast-forwarded into `main` (`atlas-vhd` `aaf8a54`, `atlas-dmg` `3fffc4f`); `atlas-sparsebundle`, which depends on `atlas-dmg`, still passes. `disk-atlas-lib` only picks the target by format: `fs::writable::image_write_check` (read-only look, the refusal reason) and `open_image_writable` (Raw, fixed VHD, raw UDIF; a refused image never gets a write handle). `preflight` in the app calls `image_write_check` (one line in S's `writing.rs`).
- **F2, fixed VHD (§8):** only disk type 2 with its footer at the end of the file, a checksum-valid footer, `current size` a non-zero multiple of 512 and no larger than the data in the file. The target exposes exactly `current size` bytes, so the footer (and any slack between the disk and the footer) is out of reach by construction and the footer's checksum and unique id are never rewritten. Dynamic and differencing disks: `ReadOnly` ("only a fixed VHD can be written").
- **F2, raw UDIF (APFS §8):** writable only when all hold: every chunk is raw (zero-fill, ignore and compressed chunks have no storage); the chunks cover the whole disk without a gap; no two chunks share a file byte and none touches the property list or the trailer; the data fork starts at 0 and no `mish` block has a data offset (how the two offsets add up is unsettled for real images, see `chunk_file_offset`: fail closed); and **no checksum is set** (koly data-fork type at byte 80, master type at 352, a `mish` block's type at byte 64). The property list and trailer are never written. Reason for the last rule: hdiutil-made DMGs carry CRC32 checksums and macOS verifies them when it attaches an image (from the `hdiutil` documentation, **not measured**: no Mac here), so a write would make the image refuse to attach. Julian decided (e1129181351731, 2026-11-29): **keep checksummed images read-only**; zeroing the checksum types on first write was offered and declined. So in practice only checksum-free raw DMGs (and test images) are writable.
- **F2, the helper guard (§8):** `check_write_range` takes the first 64 bytes of the range (`head`) and `MapEntry.apple_hfs` became `kind: WriteKind`. HFS stays by type alone. GPT basic data and MBR `0x07` need `NTFS    ` or `-FVE-FS-` at byte 3 (the type also holds FAT and exFAT); the GPT APFS type needs `NXSB` at byte 32; every other type, and any of these with a wrong or unread head, is refused. `check_writable` reads the head only when the range is exactly a partition of such a kind. Everything else (exactly one partition, no Windows volume on the disk or on an unknown disk, a damaged map refuses, sector alignment) is unchanged; a disk with no partition map stays HFS-only. The service description in `install.rs` names the new volumes. Accepting a kind in the guard does not make it writable: `writable_formats()` (the app's gate, checked before any device is opened) still lists HFS only until N3 and A3.
- **N3 (2026-11-29), the case-sensitive folder flag is measured** (Julian's `X:\disk-atlas-testing\y3-bases\case-sensitive.vhd`, read only, never attached; his answer e11291845287f8, option A): a per-folder case-sensitive folder has the u32 at offset 0x28 of its `$STANDARD_INFORMATION` (72-byte form; the "version number" field) set to 1, a normal folder has 0. N3 refuses to write into a folder with that field nonzero (`write_support` says why). Closes the §3 open question.
- **N3, `Bits` stays (deviation from §5.1).** `write::alloc::Bits` is not replaced by `atlas-fs-core`'s `alloc::Bitmap`: that type's bit count is fixed at `new` while `$MFT:$BITMAP` grows with the MFT, and `ClusterMap`'s savepoints and withheld frees are NTFS commit-order machinery that the shared type does not have. The shared type stays for APFS.
- **N3, the commit order of an index change (the N2 amendment).** Inside §4.3 step 3 the engine writes by priority: a new file's records first, then the index blocks and the record that holds `$INDEX_ROOT` of folders that gained entries (blocks before the root), then the modified records, then the folders that only lost entries (a rename adds the new entry before removing the old), then the freed records. Extension records go one priority before their base record; a non-resident attribute list goes before both.
- **F3 (2026-11-29), what is built (`disk-atlas-lib` `io/device/`).** `posix.rs` (shared Linux and macOS flow: refuse while mounted, read the disk **read-only**, the guard, only then a write handle; `FileExt` positional I/O, no `unsafe`), `linux.rs` (sysfs geometry, mounted / swap / holders check from sysfs, `/proc/self/mountinfo` and `/proc/swaps`, fail closed; write handle `O_EXCL | O_SYNC`), `udisks.rs` (zbus blocking: `Block.OpenDevice`, `Filesystem.Unmount`, `Filesystem.Mount`; used when the direct open is denied), `macos.rs`, `mounts.rs` (pure parsers, tested on every host). Public: `device::open` and `open_writable` now work on Linux and macOS, plus `mounted_volumes`, `unmount`, `mount`, `MountedVolume`. New dependency (rule 7): `rustix` 1.1.6 (unix; typed open flags, and the `SCM_RIGHTS` receive as an owned fd) and `zbus` (Linux only, the workspace dependency the portal already uses). The refusal of a mounted volume is `Error::ReadOnly` ("... unmount it first").
- **F3, deviation: `authopen` without `-w`.** §8 gave `authopen -stdoutpipe -w -o O_RDWR`. The `authopen(1)` manual page says `-w` "open[s] filename read/write **and truncate[s] it**" and that `-o flags` takes the flags **numerically**. Truncating a disk is exactly what must not happen, so the call is `authopen -stdoutpipe -o 2 /dev/rdiskN` (2 = `O_RDWR`, taken from `rustix`'s constant); a test pins the argument list (no `-w`, `-c`, `-a`). The descriptor comes back over a socketpair as `SCM_RIGHTS`, as the page and rpi-imager's use of it show. **Not driven**: no Mac.
- **F3, deviation: `diskutil` instead of DiskArbitration.** Unmount and mount call `diskutil unmount` / `diskutil mount` (the operation §8 names, `DADiskUnmount`/`DADiskMount`, which `diskutil` wraps) and geometry comes from `diskutil info -plist`: no FFI, no `unsafe`. Mounts are read from `mount(8)`. macOS **refuses an APFS partition on a device** (`check_writable_with(.., allow_apfs = false)`; macOS writes APFS itself, APFS design §8).
- **F3, Linux measurements (WSL kali, loop device, root, image under `/tmp/y3-f3`, `tools/y3/f3-loop-test.sh`):** an unmounted GPT-NTFS partition opens; a 512-byte write at 4096 reads back and no byte outside it changed; unaligned, short and past-the-end writes are refused; four wrong ranges and a partition node are refused (`ReadOnly`); with the partition mounted (ntfs-3g) `open_writable` is refused with "unmount it first" and `mounted_volumes` lists it. The kernel's `O_EXCL` claim was **not** tested apart from our own mount check (the check refuses first).
- **F3, the guard:** `check_writable` keeps its signature (all other callers unchanged) and calls the new `check_writable_with(.., allow_apfs)`. Writing to the disk while a partition other than the target is mounted is refused too (same rule as Windows: any volume on the disk).
- **F3, Julian's answer (e1129185927dd6, 2026-11-29):** S3 adds the app wiring for the new engine calls (`mounted_volumes`, `unmount`, `mount`: the Unmount button, the macOS unmount inside the confirmation, the remount on Turn writing off); Linux and macOS disk listing (`device::list`) stays with lane D.
- **N4 (2026-11-30), measured on Windows 11** (Julian made `X:\disk-atlas-testing\y3-n4\links-83on.vhd` and `links-83off.vhd` with `make-links-base.ps1`, 4 KiB clusters; read only, never attached; read with `write::measure_tests`, ignored tests `dump_records`, `links_match_windows_bytes`, `dos_names_match_windows`). Everything below is what Windows wrote; the encoders reproduce it **byte for byte** (the six reparse values, the `$R` root of six entries and the `$O` root of one).
  - **Namespaces (departs from §6.6).** 8.3 **on**: a name that is a valid 8.3 name **in any case** (`lower83.txt`, `UPPER83.TXT`, `target.txt`, `junction`) is **one** namespace-3 `$FILE_NAME` (§6.6 said upper case only); every other name is Win32 (1) + DOS (2) (`Long File Name Here.txt` + `LONGFI~1.TXT`). 8.3 **off**: **every name is namespace 0** (POSIX), also `UPPER83.TXT` and every folder; §6.6 said "the POSIX namespace is never written" and Win32 (1) for names without a DOS partner. N4 writes what Windows writes: `dos::NO_DOS_NAMESPACE = 0` for a name without a DOS partner, and **every hard link's name is namespace 0 with no DOS name even with 8.3 on** (`hard-b.txt`, `hard-c.txt`). Windows 11 reads and chkdsks its own namespace-0 names, so this is the safer choice (decided: keep what Windows writes. Julian's question e1130064847633 was put to Opus at his request, event e11300651593a0: in every Windows-made test image namespace 1 appears only beside a DOS twin, a name without a DOS name is always 0, and §6.6's "never POSIX" concerned name content, which the Win32 rules and `$UpCase` uniqueness still enforce; chkdsk on our first written image confirms it. `dos::NO_DOS_NAMESPACE` is the one constant to change); the names stay unique by `$UpCase` folding in the folder as before.
  - **Short names.** Equal to Windows' for `~1` to `~4` (`COLLID~1..4.TXT`), spaces dropped (`SPACE~1.TXT`), only the last dot kept (`TWODOT~1.GZ`), an extension-less name (`SYM-DI~1`), a leading rooted name (`SYM-RO~1.TXT`). **Non-ASCII characters are dropped, not turned into `_`** (`café-long-name.txt` gives `CAF-LO~1.TXT`; §6.6 said "dropped", and an earlier draft of the generator used `_`). The fifth and later names use two characters + four hex digits + `~1` (`CO5E00~1.TXT`, `CO7978~1.TXT`): the same shape, a different hash (Windows' is undocumented, ours is FNV-1a; chkdsk only needs valid and unique). The sampler (`dos::volume_makes_dos_names`: a DOS name in the root or the first 64 folders) says on for `links-83on` and the standard test volume, off for `links-83off` and every base VHD made with 8.3 off.
  - **Symbolic links.** `$REPARSE_POINT` value: tag, data length, reserved, then substitute offset and length, print offset and length, flags, **print name first, then the substitute name** (no NULs). Relative target (`target.txt`, `tdir`): both names equal, flag 1. Absolute with drive (`D:\target.txt`): print `D:\target.txt`, substitute `\??\D:\target.txt`, flag 0. **Rooted `\target.txt`: stored as a relative link (both names equal, flag 1)**; `/` becomes `\`. A file link has an **empty resident unnamed `$DATA`**, a directory link has an empty `$I30` root and no `$DATA`. `$STANDARD_INFORMATION` attributes: file link `0x420`, directory link and junction `0x400` (no 0x10); the **index entry** carries `0x420` / `0x10000000 | 0x400` and the tag, while the **record's own `$FILE_NAME`** still shows the creation-time attributes (`0x20`) and tag 0 on Windows. The writer fills both with the final values (consistent; Windows accepts either).
  - **Junctions.** Tag `0xA0000003`, **substitute name first, each name followed by a NUL that the lengths do not count** (`\??\D:\tdir`, NUL, `D:\tdir`, NUL; data length 0x30 = 8 + 22 + 2 + 14 + 2). Empty `$I30`, no `$DATA`, attributes `0x400`.
  - **`$Extend\$Reparse:$R` entries (answers the N2 carried item).** Entry length 0x20, key length 12 (tag, then the file reference with its sequence number), flags 0, **data offset 0x1c (= 0x10 + key length), data length 0**. Order: tag as a 32-bit word, then the reference as two words (junction `0xA0000003` first, then `0xA000000C` by record number). `write::index::Entry::view` now gives a data-less entry that offset; the reader (`index::view_data`) returns an empty slice for a length of 0 whatever the offset.
  - **`$Extend\$ObjId:$O` entries.** Key = the 16-byte object id, entry length 0x58, data offset 0x20, data length 0x38: file reference, birth volume id (zeros), birth object id (= the object id), domain id (zeros). The file's `$OBJECT_ID` attribute (0x40) is just the 16 bytes. N4 never creates object ids (copies do not carry them, §6.8), only removes the `$O` entry of a file that has one (`links::object_id`, key = the id).
  - **Hard links.** One record, `links` = 3 for three names; each name is its own `$FILE_NAME` (in the other folder with that folder's reference, `hard-c.txt` under `tdir2`); the names created later carry the real sizes, the first name's size fields stayed 0 (stale; ignored).
  - **Streams.** Named `$DATA` attributes, resident when small (`one`, 14 bytes), non-resident past the record's room (`two`, 5,002 bytes); the unnamed stream first.
  - **Attribute order of two `$FILE_NAME`s** is not by name on Windows (a DOS name before or after its Win32 name); our record sort stays as it is; chkdsk does not ask for an order.
  - **Pairing a DOS name with its long name** (`dos::belongs_to`, used when one name of a file is removed): the same extension and the first six (or two) cleaned characters. Two long names of one file in one folder that fit one DOS name are `Unsupported` (`remove_name` does not guess).
- **N4, what is not built (needs N3's engine, listed in the progress entry's Open block):** `link`, `remove_name`, `create_link`, `write_xattr`, `remove_xattr` on `NtfsWrite`, the `$R`/`$O` upkeep on `remove`, the `write_support` lines for streams and links, the refusal removal of N3's "files with a reparse point, an object id or several names" rule. The pieces they call are built and tested (`write::dos`, `write::links`).
