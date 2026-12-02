# Y4 W: a writer for every file system, on every system

Written by the Opus lead on 2026-12-02 from Julian's list and four rounds of questions (§0). Plan, lanes and units: `../y4-lanes.md`. **Read §0, §1, §2 and only your unit's sections.** Lanes F (FAT, exFAT, platforms), E (ext), X (XFS, UDF, F2FS), B (Btrfs, SquashFS, cramfs, littlefs, AFFS). The crypto, image and archive units are in `y4-crypto-images.md`; the app in `y4-app.md`.

**Intent.** Every file system Disk Atlas can read, it can also write, the way a file explorer writes (create, overwrite, rename, move, delete, folders, and the format's own extras), on Windows, Linux and macOS, directly on the volume with no driver and no mount through the host. Each writer is proven by our checker *and* the format's own outside checker on engine-written images, including after a cut-off write. Then the app and the crates are released as 26.1.0-beta / 26.1.0-a.

**Non-goals.** Formatting a volume, making new images, partition editing, resizing, a `check` / "Check disk…" command in the app (Julian, 2026-12-02: not in Y4). Writing VHDX, VMDK or VDI. Writing archives. Writing compressed file data (NTFS LZNT1 already exists and stays; Btrfs, F2FS, ext and APFS compression are read, and written files are plain). Burning optical media.

**Anti-goals.** A write that is reachable while "Experimental features" is off or before the user pressed Enable writing and confirmed. A raw write to a volume the host has mounted. A file staged through a temporary folder (the one allowed exception is the SquashFS/cramfs rebuild, §8.3, which writes the new image beside the old one). Reading the source code of any other implementation (`y4-lanes.md` "Clean room").

## §0 Julian's answers (2026-12-02)

Items are numbered as in his list; the images (`y4-images/<n>.png`) belong to `y4-app.md`.

| # | Item (his words, shortened) | Where |
|---|---|---|
| 2 | "add full read & write support for essential formats like exFat, FAT12, FAT16, FAT32, ext2, ext3, ext4 ..." | here |
| 4 | "check the features of the atlas-\* crates vs fs-tool and check the missing features then plan on adding them" | here §8, crypto §7–§9 |
| 6 | Docs, GitHub, crates updated and the first experimental crate release once the minimum tests prove writing works; app **26.1.0-beta**, crates **26.1.0-a** | `y4-lanes.md` Unit Z |

His answers, in the order given:

1. **fs-tool** is KarpelesLab/fstool (0.5.4, MIT). Compare against its README and docs.rs feature list only, never its source.
2. **The "..." in item 2**: "Every format with a reader and also every format that has intended write support added to it in the sense of a file explorer." So: FAT12, FAT16, FAT32, exFAT, ext2, ext3, ext4, XFS, Btrfs, UDF, and the readers added from the fstool gaps (F2FS, SquashFS, cramfs, littlefs, AFFS/OFS).
3. **"All of those I want to be read and write on all 3 systems."** HFS, HFS+, NTFS and APFS have writers (X9, Y2, Y3) but were driven only on Windows; Linux and macOS listing and device access was left unfinished (Y3 F3: `list()` returns no disks there). §9 finishes it. **Test systems: WSL only, no Mac** (macOS compiles and is a "not driven" hand-check line until Julian has a Mac, "in a couple of months").
4. **fstool gaps to close: "More file systems" and "More images and archives".** Not chosen: "Check and repair for all" and "Format, build, partition". So: F2FS, SquashFS, cramfs, littlefs, AFFS/OFS (read, and write as §8 defines); qcow2 read and write; writing compressed DMGs and sparse images and bundles; archive readers for cpio, ar, cab, lha, StuffIt (the last three: `y4-crypto-images.md`).
5. **Earlier answer superseded**: asked first, Julian said no extra kinds of writing were needed (images, archives, ISO, format). His later fstool answer brings in image writing for qcow2, compressed DMG and sparse images/bundles only. Still out: writing VHDX, VMDK, VDI, archives, ISO; Format.
6. **The release waits for every writer** (asked: "if one writer does not pass by the end of Y4?" — "Wait for every writer"). Z publishes after one "Publish" from Julian.
7. **Manager**: Sonnet low. **Lanes**: six at once. **Opus lead units**: none. **Admin**: every script under `tools/y4/` and `X:\disk-atlas-testing\y4-*\` runs without asking.

Lead decisions (Opus, 2026-12-02; Julian sees them in the draft review):

- **XFS v4** (the deprecated pre-2013 format, removed from Linux by 2030) is read as now and **not written**: the writer refuses v4 with "older XFS: write it on Linux". v5 is written, including reflink, rmapbt, finobt, bigtime and inobtcount, which current `mkfs.xfs` turns on.
- **Btrfs**: single-device volumes only (data and metadata profiles SINGLE or DUP); multi-device and RAID profiles are refused for writing. Compressed extents are read; new data is written uncompressed (the `compression` property is ignored on write, noted in the confirmation).
- **UDF**: rewritable and random-access media and images (UDF 1.02–2.60, including the 2.50+ metadata partition). Write-once (VAT) and sparable (CD-RW packet) partitions are read only.
- **ext4 casefold folders** and **fscrypt-encrypted folders**: casefold is written (the Unicode fold table, as A4 did for APFS); a folder with the fscrypt flag is refused for writing (per-file encryption was not chosen).
- **F2FS**: written in place by its own log structure (new blocks, then a new checkpoint pack). Files with F2FS compression, encryption or verity are refused for writing; everything else is written.
- **Bins** (§2.3): native convention per format; for the formats every system uses (FAT, exFAT, UDF), the convention of the system the app runs on.

## §1 Where the code lives (rule 10)

| Format | Crate (Libraries\Rust) | Today | Y4 |
|---|---|---|---|
| FAT12/16/32 | `atlas-fat` | read | write (F2) |
| exFAT | `atlas-exfat` | read | write (F3) |
| ext2/3/4 | `crates/lib/src/fs/ext` → **new `atlas-ext`** (E0) | read (partial) | read complete, write (E1–E5) |
| XFS | `atlas-xfs` | read | write v5 (X1–X3) |
| UDF | `atlas-udf` | read | write (X4) |
| F2FS | **new `atlas-f2fs`** | — | read (X5), write (X6) |
| Btrfs | `atlas-btrfs` | read | write (B1–B4) |
| SquashFS, cramfs | **new `atlas-squashfs`, `atlas-cramfs`** | — | read, rebuild-write (B5) |
| littlefs, AFFS/OFS | **new `atlas-littlefs`, `atlas-affs`** | — | read, write (B6) |
| Shared traits | `atlas-fs-core` | X9 + Y3 `FileSystemWrite` | Unix metadata, test kit (F1) |

The app side of each writer is one row in `fs/writable.rs`, one probe line, the bin rule (F1 does all of them), the format's lines in `state/sources/writing.rs` (after F4), and nothing else: the copy path, the conflict dialog, Enable writing and the transfer queue already work through `FileSystemWrite`.

## §2 Shared pieces (lane F, unit F1; first to `dev`)

### 2.1 `atlas-fs-core` additions

Default bodies return `Error::Unsupported`, as in Y3, so every existing writer compiles unchanged.

```rust
pub trait FileSystemWrite {
    // X9 + Y3 methods unchanged.
    /// POSIX mode bits (the permission and set-id bits; the type bits are ignored). ext, XFS, Btrfs, F2FS,
    /// HFS+ and APFS have them; FAT, exFAT, UDF without its permissions say Unsupported.
    fn set_mode(&self, node: NodeId, mode: u32) -> Result<()>;
    /// Owner and group ids. Same formats as set_mode.
    fn set_owner(&self, node: NodeId, uid: u32, gid: u32) -> Result<()>;
    /// The format's own consistency check over what this writer touched and the structures it depends on
    /// (the same check the crate's tests run). Default: Unsupported. Never writes.
    fn check(&self) -> Result<CheckReport>;
}
pub struct NewFile { /* Y3 fields */ pub unix: Option<UnixMeta> }
pub struct UnixMeta { pub mode: u32, pub uid: u32, pub gid: u32 }
pub struct CheckReport { pub problems: Vec<CheckProblem>, pub checked: u64 }   // empty problems = clean
```

`WriteSupport` gains `unix: Allowed`. The copy path carries `UnixMeta` from a source that has it to a target that has it; from Windows sources new files get mode 0644 (folders 0755) and uid/gid from Settings › Disks and writing › "Owner for new files on Linux formats" (default 1000:1000; one new row, built by F4 in `state/sources/writing.rs` with the row component lane U owns, or its plain toggle style if U has not changed it).

### 2.2 `fs/writable.rs` as a table

One `const WRITERS: &[WriterRow]` with `{ format, open_writable, experimental_note }` per format, so each lane adds one row in one rebased commit and conflicts stay one-line. F1 moves the existing HFS, HFS+, NTFS and APFS arms into rows without changing behaviour (tests prove it).

### 2.3 Bins (`fs/bin.rs` `trash_dir`)

| Format | Bin |
|---|---|
| NTFS | `$RECYCLE.BIN\<SID>` (Y3) |
| HFS, HFS+, APFS, CoreStorage | `.Trashes/<uid>` (Y2/Y3) |
| ext2/3/4, XFS, Btrfs, F2FS | freedesktop `.Trash-<uid>/files` + `info/*.trashinfo` at the volume root, uid from the setting in §2.1 |
| FAT, exFAT, UDF | the host's convention: Windows `$RECYCLE.BIN\<SID>` with `$I`/`$R` pairs (as NTFS), Linux `.Trash-<uid>`, macOS `.Trashes/<uid>` |
| littlefs, AFFS, SquashFS, cramfs | no bin: delete asks "Delete permanently?" |

The merged Recycle Bin (Y3 S4) lists and restores all of them.

### 2.4 The test kit (`atlas-fs-core`, feature `testkit`)

The release bar (`y4-lanes.md` "Rules") as code, so every lane proves it the same way:

- `CutDevice`: a block device wrapper that accepts the first N writes and fails or drops the rest (`Fail`, `DropSilently`, `TearSector`).
- `run_crash_cuts(make_image, op, check)`: runs `op` once to count its writes W, then for every N in 0..=W (sampled to at most 64 cuts, always including 0, 1, W-1, W) re-runs on a fresh image cut at N, reopens and runs `check` (our `check()` and, where the lane has it, the outside checker through `tools/y4/check-linux.sh`).
- `ops::standard()`: create file (0 B, 1 B, one block, 3 blocks + 1 B, 64 MiB streamed), create folder, overwrite (grow, shrink), rename in place, move across folders, remove file, remove empty folder, plus a 10 000-file folder for directory growth.
- Each writer's tests call these with its own image maker; the outside checker runs in the lane's WSL step, not in `cargo test` on Windows.

## §3 Tools and checkers (lane F, unit F0)

WSL (kali, as root): `dosfstools`, `exfatprogs`, `e2fsprogs`, `xfsprogs`, `btrfs-progs`, `udftools`, `f2fs-tools`, `squashfs-tools`, `util-linux` (`fsck.cramfs`), `cryptsetup`, VeraCrypt console, `qemu-utils`, `hfsprogs`, `ntfs-3g`, apfsprogs (Y3), `python3-littlefs` (or `pip install littlefs-python`), `cargo install fstool` (a reader and DMG verifier to measure against, binary only).

| Format | Outside checker (from `tools/y4/check-linux.sh <format> <image>`) | Windows (`tools\y4\check-win.ps1`, admin) |
|---|---|---|
| FAT12/16/32 | `fsck.fat -n -V`, then `fsck.fat -n -V` after `mount -o loop` read of every file | `chkdsk` on the attached VHD |
| exFAT | `fsck.exfat -n` | `chkdsk` |
| ext2/3/4 | `e2fsck -fn` | — |
| XFS | `xfs_repair -n` (and `-o force_geometry` for tiny images) | — |
| Btrfs | `btrfs check --readonly` (and `--check-data-csum`) | — |
| UDF | our check + `udfinfo`; Linux `mount -t udf -o ro` if the WSL kernel has it | `chkdsk` (Windows checks UDF) |
| F2FS | `fsck.f2fs --dry-run` | — |
| SquashFS / cramfs | `unsquashfs -lls` / `fsck.cramfs -x` and a byte compare of every file | — |
| littlefs | `littlefs-python` mount and walk | — |
| AFFS/OFS | `fstool ls -R` + `fstool cat` compare | — |
| HFS / HFS+ / NTFS / APFS on Linux (§9) | `fsck.hfs -n` / `fsck.hfsplus -n` / `ntfsfix -n` / `apfsck` | as Y3 |

`check-win.ps1` generalises `tools\y3\check-ntfs.ps1`: same queue (`X:\disk-atlas-testing\y4-queue\`), same `.expect.json`, a `-Format` switch, attach read-only, `chkdsk` without `/f`, the event-log scan for the file system's corruption events, and `summary.md`. `make-ref.ps1` makes Windows-formatted reference VHDs (FAT12 on a 2 MiB VHD, FAT16, FAT32 with 512 B and 4 KiB sectors, exFAT with 4 KiB and 128 KiB clusters, UDF 2.01 and 2.50 via `format /FS:UDF`) with a fixed file set, and saves `dir /x` and `fsutil` output beside each as measurements.

## §4 FAT and exFAT (lane F)

### 4.1 FAT12/16/32 (`atlas-fat`, unit F2)

**Measure first (F2, from F0's reference VHDs and `mkfs.fat`)**: Windows' 8.3 alias generation (`~1`…`~4`, then the hashed form) and when it writes none (names that fit 8.3 in one case use the NT case bits, byte 12, 0x08 base lower / 0x10 extension lower); the FSInfo values Windows leaves; the "clean shutdown" and "no I/O error" bits in FAT[1] (FAT16 0x8000/0x4000, FAT32 0x08000000/0x04000000).

**Build**: cluster allocator over the FAT (next-free hint from FSInfo, both FAT copies written, `ActiveFat`/mirroring flags of FAT32 `ExtFlags` respected), chain grow and truncate, directory entry sets (LFN entries with their checksum, the 8.3 entry, the NT case bits), directory growth (a FAT12/16 root is fixed: `NoSpace { what: "root folder full" }`), timestamps (local time with 2 s resolution; created 10 ms field; accessed date only; the app's time zone), attributes (read-only, hidden, system, archive through `set_attributes`), names (the OEM code page from the volume: CP437 default, CP850 if measured; invalid characters per the spec).

**Crash order** (no journal): mark dirty (clear the clean bit) at mount-writable; allocate clusters in the FAT before writing data; write data; write the directory entry last, so a cut leaves lost clusters (fsck repairs by freeing), never a cross-link. Remove: mark the entry 0xE5 first, then free the chain. Rename within a folder: rewrite in place when the entry count fits, else new entries first, then mark the old ones 0xE5. FSInfo free count set to 0xFFFFFFFF (unknown) at mount-writable and the real value at close; clean bit restored at close.

**Done when**: the release bar with `fsck.fat -n` and Windows `chkdsk`, on FAT12, FAT16 and FAT32 images from `mkfs.fat` and from Windows; a Windows-made volume written by us lists the same in Explorer (`dir /x` equal to the expected aliases); fuzz target `fat_write`.

### 4.2 exFAT (`atlas-exfat`, unit F3)

**Build**: allocation bitmap allocator, FAT chains and `NoFatChain` contiguous files (keep a file contiguous while it can be; switch to a chain when it cannot and write the chain), directory entry sets (File, Stream Extension, File Name entries, the SetChecksum, the name hash from the up-case table), directory growth, `VolumeFlags.VolumeDirty` set at mount-writable and cleared at close (outside the boot checksum, so the checksum region is never rewritten), `PercentInUse` updated at close, timestamps with 10 ms and the UTC offset fields, attributes. TexFAT (`NumberOfFats` = 2) is refused for writing.

**Crash order**: as FAT (bitmap and FAT before data, data before the entry set, entry set before freeing on remove), with `VolumeDirty` as the dirty flag.

**Done when**: the release bar with `fsck.exfat -n` and `chkdsk`, on images from `mkfs.exfat` (4 KiB, 32 KiB, 128 KiB clusters) and Windows; the camera's own card is never written (Julian's disks are read-only).

### 4.3 In the app (unit F4)

The rows (§2.2), Enable writing and the confirmations for FAT and exFAT ("FAT has no journal: if the disk is pulled out during a write, files being written can be lost; Windows' check repairs the rest"), the bins (§2.3), the copy carry (attributes; a name that is too long or has characters FAT cannot store goes to the conflict dialog's rename, as for HFS), eject flushes and clears the dirty flag. **BitLocker To Go**: `y4-crypto-images.md` §5.

## §5 ext2, ext3, ext4 (lane E)

### 5.1 `atlas-ext` and the reader (E0)

Move `crates/lib/src/fs/ext` into `Libraries\Rust\atlas-ext` (git history not kept; the app keeps a thin `fs/ext.rs` glue), then complete the reader against `mkfs.ext2/3/4` variants and `debugfs`'s output: block groups with and without `flex_bg`, `64bit`, `metadata_csum` (crc32c, verified on read; a bad checksum is an error, not a panic), extent trees at every depth, ext2/3 indirect blocks, htree directories (half-MD4, TEA, legacy; signed and unsigned per `s_flags`), `inline_data`, xattrs in the inode and in blocks, `casefold` names, fast and slow symlinks, the orphan list, and **journal replay on read** (when `needs_recovery` is set, read through an in-memory overlay of the committed JBD2 transactions, as the HFS+ reader does with its journal; never written back unless writing is enabled). Refuse to open unknown `incompat` features; refuse writing on unknown `ro_compat`.

### 5.2 Allocation (E1)

Block and inode bitmaps, group descriptors (with `bg_checksum` / crc32c, the `BLOCK_UNINIT`/`INODE_UNINIT` flags cleared as groups are first used, `itable_unused` kept), free counts in groups and the superblock, flex_bg placement (inode tables and bitmaps where they are; new file data near the parent's group, a simple Orlov-like spread for new folders), reserved GDT blocks untouched. Bitmap checksums.

### 5.3 Inodes and data (E2)

Inode writer (`extra_isize`, nanosecond times, `i_version`, checksum), extent tree insert, split and grow (depth 0 to N), indirect blocks for ext2/3 files, `huge_file`, sparse holes (no blocks for holes), inline data (a small file stays inline when it fits, moves to extents when it grows), the 64-bit block numbers.

### 5.4 Directories (E3)

Linear directories and htree (`dir_index`): insert, delete with entry merging, leaf split with hash order, growing the tree's depth (two levels; `largedir` three), the checksum tail (`metadata_csum`), the `filetype` byte, casefold lookups.

### 5.5 The journal (E4)

JBD2 metadata journaling in ordered mode: file data written first, then one transaction per operation (descriptor blocks with tags, the metadata blocks, revoke blocks for freed metadata, the commit block; v2/v3 checksums when the journal has them; `needs_recovery` set while a transaction is in the journal), then checkpoint (write the blocks home), then advance the journal's start and clear `needs_recovery`. The commit order is the crash-safety model: a cut before the commit block leaves the transaction ignored; after it, replay (ours on read, e2fsck, the kernel) finishes it. ext2 (no journal): `s_state` not clean while writable, clean at close.

### 5.6 Operations and the app (E5)

The standard operations, hard links (`dir_nlink`), symlinks (fast and slow), xattrs (`user.*`, `trusted.*` read, POSIX ACLs `system.posix_acl_*` kept on copy within ext), `set_mode`, `set_owner`, `set_times`, orphan-list use for removing open-ended operations, `check()`, the app row, `ext_write` fuzz target. **Done when**: the release bar with `e2fsck -fn` on ext2, ext3 and ext4 images (default, `^has_journal`, `^metadata_csum`, `64bit`, `inline_data`, `casefold`, 1 KiB and 4 KiB blocks), and the Linux kernel in WSL mounts the image and reads every file equal.

## §6 XFS (lane X)

### 6.1 Measure (X0)

`mkfs.xfs` defaults of the installed xfsprogs (v5, crc, finobt, sparse inodes, rmapbt, reflink, bigtime, inobtcount, nrext64 if present), `xfs_db` prints of every structure the writer touches, log size and sector size.

### 6.2 Space (X1)

AG headers (AGF, AGI, AGFL with its wrap), the free-space B+trees by block and by size, the reverse-mapping B+tree and the refcount B+tree kept exactly in step with every allocation and free (reflink: shared extents are never freed while referenced; a write to a shared extent copies it), the AGFL refilled as the trees need blocks, per-AG and superblock counters (lazy counters as the superblock says).

### 6.3 Inodes and names (X2)

Inode allocation (inode B+tree and free inode B+tree, sparse inode chunks), the data fork in local, extent-list and B+tree (BMBT) forms, the attribute fork (shortform, leaf; node form read and refused on write if measured rare), directories in all four forms (shortform, block, leaf, node) with their hash, the v5 headers (CRC, owner, UUID, LSN).

### 6.4 The log and the operations (X3)

**Real log transactions**: each operation is logged as one checkpoint in the on-disk log (log record headers with cycle numbers and CRC, the transaction header, buffer and inode log items for exactly the changed ranges, the commit record), flushed, then the metadata is written in place, then an unmount record marks the log clean at close. A cut before the commit record loses the operation; after it, `xfs_repair` (which needs a clean log, so it is run after our replay or the kernel's mount) and the kernel replay it. The writer refuses a dirty log on open ("mount it on Linux once"). Then the standard operations, links, symlinks, xattrs, `set_mode`/`set_owner`/`set_times`, `check()`, the app row, `xfs_write` fuzz target. **Done when**: the release bar with `xfs_repair -n` and a kernel mount in WSL reading every file equal, on default, `reflink=0`, `rmapbt=0` and `crc=1,finobt=0` images and a 4k-sector one.

## §7 UDF (lane X, unit X4)

Read today for 1.02–2.60. Write: the partition's unallocated space bitmap (or table), File Entries and Extended File Entries, File Identifier Descriptors (CS0 names, 8- and 16-bit), the 2.50+ metadata partition (metadata file, its mirror kept equal, the bitmap file), unique IDs from the Logical Volume Header Descriptor, the Logical Volume Integrity Descriptor set "open" at mount-writable and "close" with updated free space and counts at close, descriptor tags and CRCs. Refused for writing: VAT (write-once) and sparable partitions, strategy 4096. **Done when**: the release bar with our check and Windows `chkdsk` on images from `mkudffs` (1.02, 2.01, 2.50, 2.60) and Windows `format /FS:UDF`, and Linux reads them back if the WSL kernel has UDF.

## §8 The new and the copy-on-write formats

### 8.1 F2FS (lane X, units X5 and X6; new `atlas-f2fs`)

X5, the reader: superblock (two copies), the checkpoint packs (pick the valid newer one by version and CRC), NAT and SIT with their journals in the current segment summaries, node blocks (inode, direct, indirect), inline data and inline dentries, directories (multi-level hash table of dentry blocks), xattrs, compressed clusters read (LZO/LZ4/zstd as the volume says), the `casefold` and `encrypt` flags (encrypted files listed, not readable), fuzz target `f2fs_mount`.

X6, the writer: new node and data blocks appended to the current segments by type (hot/warm/cold node and data), NAT entries updated (in the summary journal while it has room, else NAT blocks in the other copy), SIT validity bitmaps and counts, then a new checkpoint pack written to the other slot with its CRC and the orphan inodes; free segments found from SIT; no garbage collection beyond reusing fully invalid segments (a volume with no free segment says `NoSpace { what: "F2FS needs cleaning on Linux" }`). Files with compression, encryption or verity are refused for writing. **Done when**: the release bar with `fsck.f2fs --dry-run` and a kernel mount in WSL.

### 8.2 Btrfs (lane B, units B1–B4)

B1, the tree writer: copy-on-write of tree blocks (a modified block is written to a new location with the transaction's generation, its parent updated up to the root), insert, delete, split and merge with the key order, the checksum type of the superblock (crc32c, xxhash64, sha256, blake2b), single-device logical-to-physical mapping through the chunk tree, DUP metadata written twice.

B2, space: the extent tree (EXTENT_ITEM / METADATA_ITEM, inline and keyed back-references, reference counts), the free-space tree (bitmaps and extents as the block group uses), block group used counts, new chunks (chunk item, device extent, block group item) when a group is full, the old free-space cache v1 refused for writing ("enable the free-space tree on Linux").

B3, commit and operations: the transaction (every changed tree's new root in the root tree, the superblock with the new generation, the root and chunk root pointers, written to every superblock copy after a flush; the log tree must be empty, else refused), the standard operations (inode items, inode refs, DIR_ITEM and DIR_INDEX with the crc32c name hash, file extent items inline and regular, the csum tree for data), `check()`, the app row, `btrfs_write` fuzz target. Crash safety is copy-on-write: a cut before the superblock leaves the old tree whole.

B4, sharing: extents shared by snapshots and reflinks (a write never changes a shared extent in place; back-references updated), subvolumes and snapshots listed and written (each subvolume's tree), compressed extents read and overwritten as plain data, xattrs, hard links, symlinks. **Done when**: the release bar with `btrfs check --readonly --check-data-csum` and a kernel mount in WSL, on default, `-O ^free-space-tree` (refused, tested), `--csum xxhash`, with a snapshot, and with zstd-compressed files.

### 8.3 SquashFS and cramfs (lane B, unit B5; new `atlas-squashfs`, `atlas-cramfs`)

Readers: SquashFS 4.0 (gzip, xz, lzo, lz4, zstd, lzma as the superblock says; fragments, the id and export tables, xattrs), cramfs (zlib, both byte orders). Decompressors are dependencies (rule 7: licence and freshness checked, each recorded). "Write" for these read-only formats: Enable writing keeps a change list, and **Apply** rebuilds the image as `<name>.rebuild` beside the original, streaming unchanged file data from the old image (decompressed and recompressed only where the block layout changes), with the original's compression, block size and options, then replaces the original atomically and keeps nothing else. The confirmation says it rewrites the whole image. **Done when**: rebuilt images pass `unsquashfs -lls` / `fsck.cramfs` and every file compares equal.

### 8.4 littlefs and AFFS/OFS (lane B, unit B6; new `atlas-littlefs`, `atlas-affs`)

littlefs 2.0/2.1 from its published specification (`SPEC.md`, `DESIGN.md`: documentation, allowed): metadata pairs with their commit logs and CRCs, CTZ skip-lists, inline files, user attributes as xattrs; writing appends commits and compacts a pair when full; block size and count from the superblock entry or given by the user when the image has none. AFFS/OFS (`.adf`, `.hdf`): root and bitmap blocks, hash-table directories, OFS data blocks and FFS, international mode, checksums; DOS\6/DOS\7 (long names) read, written if measured simple, else refused. **Done when**: the release bar with `littlefs-python` and `fstool` as outside readers (both read every written file equal), and both formats' fuzz targets.

## §9 Linux and macOS: every writer on every system (lane F, unit F5)

What Y3 F3 left: on Linux and macOS `list()` returns no disks, and the write targets (udisks2 + direct on Linux, `authopen` + DiskArbitration on macOS) are not wired into the UI.

- **Linux listing**: `/sys/block` (and partitions, removable, size, model), `/proc/self/mountinfo` for mount state, `/dev/disk/by-*` for stable names, hot-plug by watching `/sys/block` (inotify) and udev's `/run/udev/data` when present. No libudev dependency.
- **Linux writing**: unmount through udisks2 `Filesystem.Unmount` when the session has a D-Bus system bus, else refuse with "unmount it first"; raw open through udisks2 `Block.OpenDevice` (polkit asks the user) or, when the app runs as root, directly; remount after close if it was mounted.
- **macOS**: listing through DiskArbitration (Y3's target), unmount through DiskArbitration, raw open through `authopen`; compiles (`cargo check --target aarch64-apple-darwin` and `x86_64-apple-darwin` where the toolchain allows), "not driven" in hand-check.
- **Driven in WSL**: the app's engine paths (not the window) on loop devices for every writer (HFS, HFS+, NTFS, APFS and all Y4 formats) with the outside checkers, and on a VHD attached with `wsl --mount --bare` (admin job: `tools\y4\wsl-mount.ps1`). If the app's window runs under WSLg, a screenshot of the Disks section listing the loop devices; if not, recorded as hand-check.
- The SD-card-shown-twice bug is Windows-only and lane U's (`y4-app.md` §1).

## Changes during build

(Lanes: one line per decision or measurement, with the unit, the date and how it was measured.)
