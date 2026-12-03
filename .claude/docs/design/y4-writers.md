# Y4 W: a writer for every file system, on every system

Written by the Opus lead on 2026-12-02 from Julian's list and four rounds of questions (§0). Plan, lanes and units: `../y4-lanes.md`. **Read §0, §1, §2 and only your unit's sections.** Lanes F (FAT, exFAT, platforms), E (ext), X (XFS, UDF, F2FS), B (Btrfs, SquashFS, cramfs, littlefs, AFFS). The crypto, image and archive units are in `y4-crypto-images.md`; the app in `y4-app.md`.

**Intent.** Every file system Disk Atlas can read, it can also write, the way a file explorer writes (create, overwrite, rename, move, delete, folders, and the format's own extras), on Windows, Linux and macOS, directly on the volume with no driver and no mount through the host. Each writer is proven by our checker *and* the format's own outside checker on engine-written images, including after a cut-off write. Then the app and the crates are released as 26.1.0-beta / 26.1.0-a.

**Non-goals.** Formatting a volume (one exception, Julian 2026-12-02: Burn on a blank disc lays down a new UDF volume, §10), making new images, partition editing, resizing, a `check` / "Check disk…" command in the app (Julian, 2026-12-02: not in Y4). Writing VHDX, VMDK or VDI. Writing archives. Writing compressed file data, except: NTFS LZNT1 (exists, stays), Btrfs (B7) and F2FS (X8) where the file or folder asks for compression (Julian, 2026-12-02); ext and APFS compression are read, and files written there are plain. Burning a disc image or audio as-is, and erasing a rewritable disc (§10).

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
4. **fstool gaps to close: "More file systems" and "More images and archives".** Not chosen: "Check and repair for all" and "Format, build, partition" (the blank-disc Burn of §10 is the one exception). So: F2FS, SquashFS, cramfs, littlefs, AFFS/OFS (read, and write as §8 defines); qcow2 read and write; writing compressed DMGs and sparse images and bundles; archive readers for cpio, ar, cab, lha, StuffIt (the last three: `y4-crypto-images.md`).
5. **Earlier answer superseded**: asked first, Julian said no extra kinds of writing were needed (images, archives, ISO, format). His later fstool answer brings in image writing for qcow2, compressed DMG and sparse images/bundles only. Still out: writing VHDX, VMDK, VDI, archives, ISO; Format (one exception, Julian 2026-12-02: Burn on a blank disc lays down a new UDF volume, §10).
6. **The release waits for every writer** (asked: "if one writer does not pass by the end of Y4?" — "Wait for every writer"). Z publishes after one "Publish" from Julian.
7. **Manager**: Sonnet low. **Lanes**: six at once. **Opus lead units**: none. **Admin**: every script under `tools/y4/` and `X:\disk-atlas-testing\y4-*\` runs without asking.

Lead decisions (Opus, 2026-12-02; Julian sees them in the draft review):

- **XFS v4** (the deprecated pre-2013 format, removed from Linux by 2030) is read as now and **not written**: the writer refuses v4 with "older XFS: write it on Linux" (**Julian: skip**, a Y5 candidate). v5 is written, including reflink, rmapbt, finobt, bigtime and inobtcount, which current `mkfs.xfs` turns on.
- **Btrfs**: single-device volumes only (data and metadata profiles SINGLE or DUP); multi-device and RAID profiles are refused for writing (**Julian: skip**, a Y5 candidate with mdraid reading). Compressed extents are read; B1–B4 write plain data, and B7 writes compressed extents where the file's or folder's `compression` property asks for it (**Julian: include**, §8.2).
- **UDF**: rewritable and random-access media and images (UDF 1.02–2.60, including the 2.50+ metadata partition). Write-once (VAT) and sparable (CD-RW packet) partitions are written on images too (**Julian: include**, X7, §7), and a burner writes discs, blank ones included, only when the user presses Burn (§10, F7 and F8).
- **ext4 casefold folders** and **fscrypt-encrypted folders**: casefold is written (the Unicode fold table, as A4 did for APFS); a folder with the fscrypt flag is refused for writing (per-file encryption was not chosen; **Julian: skip**, a Y5 candidate only if he asks).
- **F2FS**: written in place by its own log structure (new blocks, then a new checkpoint pack). Files with encryption or verity are refused for writing (**Julian**: fscrypt skipped; verity refused for good, as Linux itself refuses); compressed files are written in F2FS's cluster format (**Julian: include**, X8, §8.1); everything else is written.
- **Bins** (§2.3): native convention per format; for the formats every system uses (FAT, exFAT, UDF), the convention of the system the app runs on.

## §1 Where the code lives (rule 10)

| Format | Crate (Libraries\Rust) | Today | Y4 |
|---|---|---|---|
| FAT12/16/32 | `atlas-fat` | read | write (F2) |
| exFAT | `atlas-exfat` | read | write (F3) |
| ext2/3/4 | `crates/lib/src/fs/ext` → **new `atlas-ext`** (E0) | read (partial) | read complete, write (E1–E5) |
| XFS | `atlas-xfs` | read | write v5 (X1–X3) |
| UDF | `atlas-udf` | read | write (X4), VAT and sparable, new volumes for blank discs (X7) |
| F2FS | **new `atlas-f2fs`** | — | read (X5), write (X6), compressed files (X8) |
| Btrfs | `atlas-btrfs` | read | write (B1–B4), compressed writes (B7) |
| SquashFS, cramfs | **new `atlas-squashfs`, `atlas-cramfs`** | — | read, rebuild-write (B5) |
| littlefs, AFFS/OFS | **new `atlas-littlefs`, `atlas-affs`** | — | read, write (B6) |
| Optical burning | **new `atlas-optical`** | — | MMC burner layer, emulated drive (F7); in the app (F8) |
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

WSL (kali, as root): `dosfstools`, `exfatprogs`, `e2fsprogs`, `xfsprogs`, `btrfs-progs`, `udftools`, `f2fs-tools`, `squashfs-tools`, `util-linux` (`fsck.cramfs`), `cryptsetup`, VeraCrypt console, `qemu-utils`, `hfsprogs`, `ntfs-3g`, apfsprogs (Y3), `python3-littlefs` (or `pip install littlefs-python`), `cargo install fstool` (a reader and DMG verifier to measure against, binary only), `libfvde-utils` (`fvdeinfo`, `fvdemount`: C7's outside reader; running the binaries is allowed, reading libfvde's source is not, as with fstool).

| Format | Outside checker (from `tools/y4/check-linux.sh <format> <image>`) | Windows (`tools\y4\check-win.ps1`, admin) |
|---|---|---|
| FAT12/16/32 | `fsck.fat -n -V`, then `fsck.fat -n -V` after `mount -o loop` read of every file | `chkdsk` on the attached VHD |
| exFAT | `fsck.exfat -n` | `chkdsk` |
| ext2/3/4 | `e2fsck -fn` | — |
| XFS | `xfs_repair -n` (and `-o force_geometry` for tiny images) | — |
| Btrfs | `btrfs check --readonly` (and `--check-data-csum`) | — |
| UDF (and VAT, sparable, burned discs) | our check + `udfinfo`; Linux `mount -t udf -o ro` if the WSL kernel has it; reference VAT and sparable images from `mkudffs --media-type=cdr`, `cdrw`, `dvdr`, `bdr` | `chkdsk` (Windows checks UDF) |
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

Read today for 1.02–2.60. Write: the partition's unallocated space bitmap (or table), File Entries and Extended File Entries, File Identifier Descriptors (CS0 names, 8- and 16-bit), the 2.50+ metadata partition (metadata file, its mirror kept equal, the bitmap file), unique IDs from the Logical Volume Header Descriptor, the Logical Volume Integrity Descriptor set "open" at mount-writable and "close" with updated free space and counts at close, descriptor tags and CRCs. Refused for writing in X4: VAT (write-once) and sparable partitions (X7 writes them), strategy 4096. **Done when**: the release bar with our check and Windows `chkdsk` on images from `mkudffs` (1.02, 2.01, 2.50, 2.60) and Windows `format /FS:UDF`, and Linux reads them back if the WSL kernel has UDF.

**X7, write-once and sparable (Julian, 2026-12-02, limits #3).** On image files, the formats a burner needs (§10):
- **VAT** (UDF 1.50 VAT ICB and 2.00+ VAT file, whichever the disc has; measured on `mkudffs --media-type=cdr`, `dvdr` and `bdr` images): the virtual partition map, every change appended after the last written sector (new or changed file entries, directory and data blocks), then a new VAT and its ICB as the last sector of the track; the anchor rules of an unclosed disc (256 and the last recorded sector). Overwrite, rename and remove are appends too: the VAT entry moves, the old sectors stay used.
- **Sparable** (`mkudffs --media-type=cdrw`): the sparing tables (all copies kept equal) and packet-aligned writes (whole packets of the measured length); an image has no defects, so the remapping is read and kept, not exercised.
- **The append plan for a drive**: from a change list, `atlas-udf` yields the exact sectors to write from the disc's next writable address, as a stream (source data read once, never staged), so F7 streams it to the drive; on an image the same plan is written at the same offsets.
- **A new volume for a blank disc** (the formatting exception, §10): the layout `mkudffs --media-type=<cdr|dvdr|bdr>` makes for that media (volume recognition sequence, anchors, main and reserve descriptor sequences, integrity descriptor, file set descriptor, root folder, VAT), measured in X7, written as the first part of the plan.

**Done when**: the release bar with our check, `udfinfo` and a kernel mount if the WSL kernel has UDF, on `mkudffs` images for cdr, cdrw, dvdr and bdr and on new volumes X7 builds; a crash cut at every step leaves the disc opening at its last whole VAT.

## §8 The new and the copy-on-write formats

### 8.1 F2FS (lane X, units X5 and X6; new `atlas-f2fs`)

X5, the reader: superblock (two copies), the checkpoint packs (pick the valid newer one by version and CRC), NAT and SIT with their journals in the current segment summaries, node blocks (inode, direct, indirect), inline data and inline dentries, directories (multi-level hash table of dentry blocks), xattrs, compressed clusters read (LZO/LZ4/zstd as the volume says), the `casefold` and `encrypt` flags (encrypted files listed, not readable), fuzz target `f2fs_mount`.

X6, the writer: new node and data blocks appended to the current segments by type (hot/warm/cold node and data), NAT entries updated (in the summary journal while it has room, else NAT blocks in the other copy), SIT validity bitmaps and counts, then a new checkpoint pack written to the other slot with its CRC and the orphan inodes; free segments found from SIT; no garbage collection beyond reusing fully invalid segments (a volume with no free segment says `NoSpace { what: "F2FS needs cleaning on Linux" }`). Files with compression are refused by X6 and written by X8; files with encryption or verity are refused (Julian, 2026-12-02: fscrypt skipped, verity refused for good). **Done when**: the release bar with `fsck.f2fs --dry-run` and a kernel mount in WSL.

X8, compressed files (Julian, 2026-12-02, limits #4a): a file with the compression flag is written in F2FS's cluster format: clusters of `2^log_cluster_size` blocks, each compressed with the inode's algorithm (LZO, LZ4, zstd or LZO-RLE, the level as the inode says) behind its compressed-cluster header, the cluster's marker address, a cluster kept plain when it does not shrink, and the inode's compressed block count kept right. New files in a folder with the compression flag get it as the kernel gives it (measured in X0 with `chattr +c` and `lsattr`). A file whose compressed blocks were released (`F2FS_IOC_RELEASE_COMPRESS_BLOCKS`, immutable) is refused, as Linux refuses it. Compressors are dependencies (rule 7). **Done when**: the release bar with `fsck.f2fs --dry-run` and a kernel mount reading every compressed file equal, for each algorithm the WSL kernel supports.

### 8.2 Btrfs (lane B, units B1–B4)

B1, the tree writer: copy-on-write of tree blocks (a modified block is written to a new location with the transaction's generation, its parent updated up to the root), insert, delete, split and merge with the key order, the checksum type of the superblock (crc32c, xxhash64, sha256, blake2b), single-device logical-to-physical mapping through the chunk tree, DUP metadata written twice.

B2, space: the extent tree (EXTENT_ITEM / METADATA_ITEM, inline and keyed back-references, reference counts), the free-space tree (bitmaps and extents as the block group uses), block group used counts, new chunks (chunk item, device extent, block group item) when a group is full, the old free-space cache v1 refused for writing ("enable the free-space tree on Linux").

B3, commit and operations: the transaction (every changed tree's new root in the root tree, the superblock with the new generation, the root and chunk root pointers, written to every superblock copy after a flush; the log tree must be empty, else refused), the standard operations (inode items, inode refs, DIR_ITEM and DIR_INDEX with the crc32c name hash, file extent items inline and regular, the csum tree for data), `check()`, the app row, `btrfs_write` fuzz target. Crash safety is copy-on-write: a cut before the superblock leaves the old tree whole.

B4, sharing: extents shared by snapshots and reflinks (a write never changes a shared extent in place; back-references updated), subvolumes and snapshots listed and written (each subvolume's tree), compressed extents read and overwritten as plain data (compressed writes are B7), xattrs, hard links, symlinks. **Done when**: the release bar with `btrfs check --readonly --check-data-csum` and a kernel mount in WSL, on default, `-O ^free-space-tree` (refused, tested), `--csum xxhash`, with a snapshot, and with zstd-compressed files.

B7, compressed writes (Julian, 2026-12-02, limits #2b): data written to a file whose `btrfs.compression` property (or its folder's, inherited at create as the kernel does; measured in B0 with `btrfs property set` and `chattr +c`) asks for compression is written as compressed extents: zstd (level from the property, else 3) and zlib, in pieces of up to 128 KiB uncompressed, with the file extent item's compression type, disk size and ram size; LZO (Btrfs's per-sector segment format) only if a maintained, GPL-compatible LZO compressor crate exists (rule 7), else written plain and said so in the confirmation. A piece that does not shrink is written plain. **The first zstd or LZO extent sets the superblock's incompat bit (`COMPRESS_ZSTD`, `COMPRESS_LZO`) in the same commit**, or the kernel and `btrfs check` reject the volume. Files with `NOCOMPRESS` stay plain. **Done when**: the release bar with `btrfs check --readonly --check-data-csum` and a kernel mount reading every file equal, per algorithm, and `btrfs inspect-internal dump-tree` showing the extents compressed.

### 8.3 SquashFS and cramfs (lane B, unit B5; new `atlas-squashfs`, `atlas-cramfs`)

Readers: SquashFS 4.0 (gzip, xz, lzo, lz4, zstd, lzma as the superblock says; fragments, the id and export tables, xattrs), cramfs (zlib, both byte orders). Decompressors are dependencies (rule 7: licence and freshness checked, each recorded). "Write" for these read-only formats: Enable writing keeps a change list (built generic, not SquashFS-only: F8 adds the **Burn** action to the same list and bar, §10), and **Apply** rebuilds the image as `<name>.rebuild` beside the original, streaming unchanged file data from the old image (decompressed and recompressed only where the block layout changes), with the original's compression, block size and options, then replaces the original atomically and keeps nothing else. The confirmation says it rewrites the whole image. **Done when**: rebuilt images pass `unsquashfs -lls` / `fsck.cramfs` and every file compares equal.

### 8.4 littlefs and AFFS/OFS (lane B, unit B6; new `atlas-littlefs`, `atlas-affs`)

littlefs 2.0/2.1 from its published specification (`SPEC.md`, `DESIGN.md`: documentation, allowed): metadata pairs with their commit logs and CRCs, CTZ skip-lists, inline files, user attributes as xattrs; writing appends commits and compacts a pair when full; block size and count from the superblock entry or given by the user when the image has none. AFFS/OFS (`.adf`, `.hdf`): root and bitmap blocks, hash-table directories, OFS data blocks and FFS, international mode, checksums; DOS\6/DOS\7 (long names) read, written if measured simple, else refused. **Done when**: the release bar with `littlefs-python` and `fstool` as outside readers (both read every written file equal), and both formats' fuzz targets.

## §9 Linux and macOS: every writer on every system (lane F, unit F5)

What Y3 F3 left: on Linux and macOS `list()` returns no disks, and the write targets (udisks2 + direct on Linux, `authopen` + DiskArbitration on macOS) are not wired into the UI.

- **Linux listing**: `/sys/block` (and partitions, removable, size, model), `/proc/self/mountinfo` for mount state, `/dev/disk/by-*` for stable names, hot-plug by watching `/sys/block` (inotify) and udev's `/run/udev/data` when present. No libudev dependency.
- **Linux writing**: unmount through udisks2 `Filesystem.Unmount` when the session has a D-Bus system bus, else refuse with "unmount it first"; raw open through udisks2 `Block.OpenDevice` (polkit asks the user) or, when the app runs as root, directly; remount after close if it was mounted.
- **macOS**: listing through DiskArbitration (Y3's target), unmount through DiskArbitration, raw open through `authopen`; compiles (`cargo check --target aarch64-apple-darwin` and `x86_64-apple-darwin` where the toolchain allows), "not driven" in hand-check.
- **Driven in WSL**: the app's engine paths (not the window) on loop devices for every writer (HFS, HFS+, NTFS, APFS and all Y4 formats) with the outside checkers, and on a VHD attached with `wsl --mount --bare` (admin job: `tools\y4\wsl-mount.ps1`). If the app's window runs under WSLg, a screenshot of the Disks section listing the loop devices; if not, recorded as hand-check.
- The SD-card-shown-twice bug is Windows-only and lane U's (`y4-app.md` §1).

## §10 Burning optical discs (lane F, units F7 and F8; new `atlas-optical`)

Julian, 2026-12-02 (limits #3): "include burning, if the user has a burner, for burning only burn to the drive when clicking a burn button"; blank discs too; the release bar is met on an emulated drive, and a real burn is a hand-check line the release does not wait for.

**What the user gets.** With a burner and a disc in it, the disc's row says what it is ("Blank DVD+R", "DVD+R, 1.2 GB free, appendable", "CD-RW"). Enable writing on it (Experimental on, as every writer) starts a **change list**: copy in, new folder, rename, overwrite, delete are recorded, shown in the pending-changes bar, and **nothing reaches the drive until the user presses Burn** and confirms. A blank CD-R, DVD±R or BD-R gets a new UDF volume with the files (X7's new-volume plan); an appendable disc gets an appended session (X7's VAT plan); rewritable discs (CD-RW sparable, DVD+RW, DVD-RW restricted overwrite, BD-RE, DVD-RAM) get X4's or X7's writes, through the same Burn. The confirmation says what is written and that space on a write-once disc is used for good. "Finish disc" (close the session for good) is an option, off by default.

**Rules.**
- The change list holds references to the sources (paths and the volume they are on), never copies; at Burn the plan is streamed from the sources straight to the drive (rule 11, no temporary folder). A source that changed or went missing is listed before the burn starts; the user skips it or cancels.
- One change-list mechanism for the whole app: B5 builds it (SquashFS and cramfs **Apply**, §8.3); F8 adds the **Burn** action to it.
- Before the first write: exclusive access to the drive, with the disc dismounted from the host (Windows: lock and dismount the disc's volume; Linux: unmount through udisks2 as §9; macOS: DiskArbitration claim). The tray is locked during the burn (PREVENT ALLOW MEDIUM REMOVAL) and unlocked after.
- The burn: the drive's highest write speed (rule 11), buffer-underrun protection on, `SYNCHRONIZE CACHE`, close the track (and the session only for "Finish disc"), then **Verify** (on by default): read back every written file and compare to its source. Progress, speed and time left show at once; Cancel is possible and warns that a write-once disc keeps what was written.

**F7, `atlas-optical`** (new crate, rule 10): a `Transport` trait (one command block with data in or out, sense data back) with Windows `IOCTL_SCSI_PASS_THROUGH_DIRECT` on `\\.\CdRomN` (whether it needs administrator rights is measured, not assumed), Linux `SG_IO` on `/dev/sr*`, and macOS (IOKit's SCSI task interface; compiles, "not driven" in hand-check). The MMC commands from the T10 MMC-6 draft (documentation): INQUIRY, TEST UNIT READY, REQUEST SENSE, GET CONFIGURATION, GET EVENT STATUS NOTIFICATION, READ DISC INFORMATION, READ TRACK INFORMATION, READ CAPACITY, MODE SENSE and SELECT (write parameters page), RESERVE TRACK, WRITE (10) and (12), SYNCHRONIZE CACHE, CLOSE TRACK/SESSION, SET STREAMING and SET CD SPEED, PREVENT ALLOW MEDIUM REMOVAL. Every response is hostile bytes (rule 2); the ioctls are `unsafe` with `// SAFETY:` comments and advisor moment 3. Burners are marked in `io/device/*` listing (F owns it). **The emulated drive** (feature `testkit`): an image-backed drive that answers the same commands with each media's rules from MMC-6 (written sectors of a write-once disc cannot be written again, the next writable address, track and session states, closing, capacity, the sense codes for a wrong command), for CD-R, CD-RW, DVD-R, DVD+R, DVD+RW, BD-R and BD-RE. **No lane sends a write command to a real drive**; read-only commands (INQUIRY, GET CONFIGURATION, READ DISC INFORMATION) to a real burner are allowed for measuring.

**F8, in the app** (after X7 and B5 are on `dev`): the disc rows, Enable writing for discs on a burner, the Burn action in the pending-changes bar, the confirmation, the burn sheet (progress, speed, time left, Verify, Cancel, eject when done). Built with lane U's components; lane U checks the look (a line in `lane-u.md`), as C1 does for the unlock sheet. Driven on the emulated drive (a dev-only setting lists it as a burner), dark and light screenshots.

**Done when**: on the emulated drive, for each media above, blank and appendable: a burn of every operation kind gives an image that passes our UDF check and `udfinfo` (and a kernel mount if the WSL kernel has UDF), and reads back every file equal to its source; a cut at every step of a burn leaves a disc our reader opens at its last whole VAT (or, for a cut first burn, reports it as an unfinished disc); the MMC response parsers' fuzz target ran 10 minutes. A real burn on Julian's burner per media he has is a hand-check line (not waited for).

## Changes during build

(Lanes: one line per decision or measurement, with the unit, the date and how it was measured.)

- **B0, 2026-12-02, how measured:** WSL kali, kernel 6.18.58, btrfs-progs 7.3, squashfs-tools 4.6.1, util-linux 2.42.4, littlefs-python 0.19.1 (littlefs 2.11), amitools 0.10.0, fstool 0.5.4 (binary and README only). Scripts: `X:\disk-atlas-testing\y4-b\measure\` (rerunnable); outputs: `..\dumps\`; reference images: `..\images\` (Btrfs ones zstd-packed). Kernel: Btrfs and cramfs are modules, SquashFS is built in **without zstd**, **AFFS is absent**.
- B0, Btrfs defaults (`mkfs.btrfs -f` 1 GiB, `dump-super -f`, `dump-tree`): sector 4096, node 16384, data SINGLE, metadata and system DUP, crc32c; incompat 0x361 (MIXED_BACKREF, BIG_METADATA, EXTENDED_IREF, SKINNY_METADATA, NO_HOLES); compat_ro 0xb (FREE_SPACE_TREE, FREE_SPACE_TREE_VALID, **BLOCK_GROUP_TREE**). **B2: the block group tree is on by default**, so block group items live in tree 11, not in the extent tree, and both layouts must be written. Trees on an empty volume: root, extent, chunk, dev, fs, csum, uuid, free space, block group, data reloc. Smallest device 114294784 bytes (109 MiB); no mixed block groups from there up.
- B0, Btrfs variants (all pass `btrfs check --readonly`, filled ones with `--check-data-csum`): `--csum xxhash|sha256|blake2` (csum_type 1, 2, 3); `-m dup -d dup`; `-O block-group-tree` (already the default); `-O ^no-holes` (incompat 0x161, compat_ro 0x3: the block group tree goes too); **`-O ^free-space-tree` is still accepted** (compat_ro 0, cache_generation all ones until the first mount, then a number) and the kernel mounts it with `space_cache` v1: B4's refusal test input is `images\btrfs-nofst.img.zst`. Snapshot, read-only snapshot, subvolume and reflink: `btrfs-snap`.
- B0, Btrfs compression (`btrfs property set`, `chattr +c`, `getfattr`, `lsattr`, `dump-tree`): **setting the `zstd` or `lzo` property sets COMPRESS_ZSTD (0x10) / COMPRESS_LZO (0x8) at once, with no data written**; zlib sets no bit. `chattr +c` writes `btrfs.compression="zlib"` (the mount's algorithm under `compress=`) and inode flag 0x800 (COMPRESS). A level is accepted and stored as typed (`zstd:9`, `zlib:3`, `lzo:1`, even `zstd:99`: clamp on read); an unknown name is EINVAL. **New files and folders inherit the algorithm without the level** (parent `zstd:9`, child `zstd`) plus the flag. `none` gives inode flag 0x8 (NOCOMPRESS), which children inherit as the flag only, with no xattr. Data: 128 KiB pieces (compression 3, ram 131072, disk 4096); incompressible data written plain with the file's flag unchanged; a 1500-byte file is a compressed inline extent, 2- and 5-byte files plain inline.
- B0, SquashFS (`mksquashfs`, `unsquashfs -s/-lls`, kernel mount and `diff`): compressors gzip (default), lzo, lz4, xz, zstd, lzma, all listed by `unsquashfs` (zstd and lzma also read by fstool `ls`); **the WSL kernel cannot mount zstd or lzma** (the design's checker is `unsquashfs`, so no change). Defaults: 128 KiB blocks, exportable, fragments, xattrs, duplicates removed. Non-default compressor options (lz4 `-Xhc`, gzip level and window, xz BCJ filter and dictionary) are stored and shown by `unsquashfs -s`: B5's rebuild must carry them. Variants made: `-no-fragments`, `-no-xattrs`, `-b 4096|1M`, `-exports`/`-no-exports`, `-always-use-fragments`, uncompressed (`-noI -noD -noF -noX`).
- B0, cramfs (`mkfs.cramfs`, `fsck.cramfs`, kernel mount): **`fsck.cramfs` has no `-x`**; §3 and §8.3 mean `fsck.cramfs --extract=<dir>`, with `-b <size>` for a non-4096 block size (without it the 8192 image fails with `data block too large`). **It refuses `-z` (explicit holes) images** (`unsupported filesystem features`) which the kernel mounts: B5 checks those by kernel mount and compare. Magic 0x28cd3d45 in the volume's byte order; `-N big` passes fsck (and fstool lists it) but the kernel refuses it (`wrong endianness`); `-p` puts the superblock at 512. gid is truncated to 8 bits; a hard link comes out with link count 1.
- B0, littlefs (littlefs-python, raw superblock bytes, fstool `ls`/`cat`): the superblock entry (magic `littlefs` at byte 8 of **both** blocks 0 and 1 in these images) carries version, block_size, block_count, name_max 255, file_max 0x7fffffff, attr_max 1022. `disk_version` forces 2.0 (0x00020000) or 2.1 (0x00020001); default 2.1. Images: block sizes 128, 512, 4096, 65536, one with `inline_max` off; fstool reads both versions with equal bytes.
- B0, AFFS (xdftool `format DOS0`..`DOS7`, fstool, `xdftool fsck`): xdftool makes **all of DOS\0–DOS\7** (880 KiB ADF 901120 bytes; 10 MB HDF as DOS\3) and its `fsck` calls DOS1, DOS4 and DOS7 clean. fstool reads DOS\0–DOS\5 and the HDF with equal bytes and **refuses DOS\6/\7**; it also creates DOS\2/\3 volumes xdftool reads. So `xdftool` (list, read, fsck) is a second outside reader for AFFS, and the only one for DOS\6/\7 (B6 decides write or refuse).
- **F0, 2026-12-02, WSL tools** (`tools/y4/setup-wsl.sh`, kali-linux, kernel 6.18.58.1-microsoft-standard-WSL2; versions as printed by the script): dosfstools 4.2, exfatprogs 1.4.5, e2fsprogs 1.47.4, xfsprogs 7.2.0, btrfs-progs 7.3, udftools 2.3, f2fs-tools 1.16.0, squashfs-tools 4.7.5, util-linux-extra 2.42.4 (`mkfs.cramfs`, `fsck.cramfs`), cryptsetup 2.8.9, qemu-utils 11.1.2, hfsprogs 540.1, ntfs-3g 2026.9.28, apfsprogs 0.2.1, libfvde-utils 20240502, VeraCrypt console 1.26.31 (its own release package, PGP signature checked), littlefs-python 0.19.1 and amitools (AFFS image maker) in `/opt/y4-venv`, fstool 0.5.4 (`~julian/.cargo/bin/fstool`, binary only). The kernel mounts vfat, exfat, ext4, xfs, btrfs, udf, f2fs, squashfs, cramfs; **not hfsplus, not ntfs3** (NTFS is read through ntfs-3g; HFS and HFS+ through fstool).
- **F0, 2026-12-02, the checkers proven** (`tools/y4/check-linux-selftest.sh`): for fat, exfat, ext, xfs, btrfs, udf, f2fs, squashfs, cramfs, littlefs, affs, hfsplus, ntfs and apfs an image from the format's own maker is CLEAN and the same image with one damaged metadata piece is FAILED. Measured on the way: `xfs_repair -n` needs `-o force_geometry` for tiny images and `xfs_db` refuses to write an invalid AGF; fstool 0.5.4 reads AFFS (`ls`, `cat`) and creates udf, f2fs, squashfs, cramfs, xfs, hfs+ and apfs.
- **F0, 2026-12-02, UDF from `mkudffs`** (udftools 2.3, `--blocksize=2048`, 300 MiB files): `hd` and `cdrw` give 2.01 and mount as they are; the write-once `cdr`, `dvdr` (2.01) and `bdr` (2.50) volumes mount only with `-o lastblock=<last written block>` on a loop device with 2048-byte sectors, and `udfinfo` needs `--vatblock` (it exits 0 with "udfinfo: Error:" without it). `--udfrev=2.50` and `2.60` are refused for `hd`: for X0's 2.50/2.60 images use `bdr` or Windows `format /FS:UDF /R:2.50`.

**Lane X, unit X0 (2026-12-02).** Scripts, images and dumps: `X:\disk-atlas-testing\y4-x\` (`README.md` there). WSL: kernel 6.18.58.1-microsoft-standard-WSL2, xfsprogs 7.2.0, udftools 2.3, f2fs-tools 1.16.0; the kernel has xfs, udf and f2fs.

- X0, XFS defaults (`mkfs.xfs -f`, `measure-xfs.sh`): v5, 4 KiB blocks, 512 B sectors, inodes 512 B, 4 AGs at every size from 300 MiB to 1 TiB, `crc finobt sparse rmapbt reflink bigtime inobtcount nrext64 exchange parent` all on, `metadir`, realtime, rtgroups and zoned off. Smallest volume 300 MiB. Internal log 16384 blocks (64 MiB) up to 100 GiB, 131072 blocks at 1 TiB; log version 2, record size 32 KiB, `logsunit` 1 (4096 with `-s size=4096`), a fresh log is one unmount record plus mkfs's own records. `xfs_repair -n` clean on default, `reflink=0`, `rmapbt=0`, `finobt=0,rmapbt=0` and `-s size=4096` images after a kernel mount and fill.
- X0, XFS feature bits (toggling one option, `sb 0`, `measure-xfs2.sh`): incompat default 0xeb = ftype 0x1, sparse 0x2, bigtime 0x8, nrext64 0x20, exchange 0x40, parent 0x80; ro_compat default 0xf = finobt 0x1, rmapbt 0x2, reflink 0x4, inobtcount 0x8. versionnum 0xb4b5 (0xb4a5 with `parent=0`, the ATTR bit), features2 0x18a.
- **X0, XFS parent pointers and exchange-range are default and not in §6.1's list. Julian (e12022047390b4): write both (X2/X3).** Measured form: one attribute per link in the child's attr fork with the parent flag, name = the entry's name, value 12 bytes (parent inode u64, parent generation u32); three hard links give three; shortform in the inode usually, leaf form with the same flag. Their leaf hash and placement are not measured yet (X2).
- X0, XFS forms (`xfs_db` prints in `xfs/*.inodes.xfsdb.txt`, `d.xfsdb.txt`): directory shortform (3 entries), block `XDB3` (40), leaf `XDD3` + leaf1 0x3df1 at 32 GiB offset (150 and 250 entries of 13 chars), node: da node 0x3ebe at 32 GiB + free blocks `XDF3` at 64 GiB (600); data fork local, extents, BMBT (`BMA3`); attr fork shortform, leaf 0x3bee, node 0x3ebe, remote value blocks `XARM`. AG: `bnobt AB3B`, `cntbt AB3C`, `inobt IAB3` with holemask, rmapbt `RMB3` (2 levels on the filled AG 0), refcountbt `R3FC` records `[start,len,refcount,cow]` after `cp --reflink`. AGFL slots: 119 at 512 B sectors, 1015 at 4 KiB; no wrapped AGFL was produced (X1 tests the wrap on its own images).
- X0, UDF with mkudffs 2.3 (`measure-udf.sh`, `measure-udf2.sh`): revisions by media: hd, dvd, dvdram, cd 1.02–2.01; dvdrw, cdrw 1.50–2.01; **cdr and dvdr 1.50–2.60; bdr 2.50 and 2.60** (all write-once VAT). No rewritable 2.50/2.60 from mkudffs; `--media-type=bdre` does not exist. `bdr --udfrev=2.60` reports udfrev 2.50, write rev 2.60. `dvd` makes a read-only access type (the kernel will not write it); hd 1.02/2.01, cdrw, dvdrw and dvdram mount read-write and `udfinfo` stays `integrity=closed` after use.
- X0, UDF from Windows `format /FS:UDF /R:<rev> /Q` on a 128 MiB MBR VHD (`make-udf-ref.ps1`, admin): 1.02, 1.50, 2.00, 2.01, 2.50 made and `chkdsk` exit 0; **2.60 fails** (exit 4). 512 B blocks; VRS 64, main VDS 96, LVID 128, AVDP 256, N-257 and the last sector, partition from 288, reserve VDS at N-32; space bitmap; File Entries for 1.02/1.50, Extended File Entries from 2.00. 2.50 has a `*UDF Metadata Partition` map: metadata file at partition block 64, mirror 2144, bitmap 65, allocation unit and alignment 32, flags 0. Linux mounts all five read-only with every file equal.
- **X0, UDF 2.50/2.60 references: Julian (e1202205201946): "Yes, use those references"** — X4 tests rewritable writing on the Windows 2.50 volume; 2.60 only on mkudffs write-once images (X7). §7's "mkudffs (… 2.50, 2.60)" reads so.
- X0, UDF sparable (mkudffs): cdrw packet length 32, 2 sparing tables (312 B) at 160 and 32736, spare space 1024 blocks at 288; dvdrw packet 16, tables (568 B) at 112 and 32752, spare space at 272 (64 MiB image).
- X0, UDF VAT (mkudffs): `*UDF Virtual Partition` type 2 map; the image must be cut to `vatblock`+1 sectors (cdr 299, dvdr 287, bdr 319 on a 64 MiB image) before `udfinfo` or the kernel finds the VAT. Then `udfinfo` reads all, and the kernel mounts read-only cdr 2.00/2.01, dvdr and bdr; it refuses read-write. **cdr 1.50 VAT does not mount in WSL** ("No fileset found"): X7 uses `udfinfo` and our check there. Descriptor positions per image: `udf/desc/`.
- X0, F2FS default (`mkfs.f2fs -f`, 256 MiB, `dump.f2fs`): features 0, 4 KiB blocks, 512 blocks per segment, 1 segment per section; segment0 512, CP 512 (2 segments), SIT 1536 (2), NAT 2560 (2), SSA 3584 (1), main 4096 (120 of 127 segments); reserved 13, overprovision 18; compacted summaries; checkpoint CRC offset 4092. 32 MiB formats. Kernel mounts and `fsck.f2fs --dry-run` clean on default, `extra_attr,inode_checksum,flexible_inline_xattr,inode_crtime,sb_checksum` (0x968), `compression` (0x2008 with extra_attr), `encrypt` (0x1); `casefold` (0x1000) needs `-C utf8`.
- **X0, the WSL kernel has `CONFIG_F2FS_FS_COMPRESSION` off and no `CONFIG_UNICODE`** (`/proc/config.gz`; `chattr +c` fails, casefold does not mount), and `sload.f2fs -c` refuses every algorithm in this build. §8.1 X8's "each algorithm the WSL kernel supports" would be none. The outside kernel check for X8 and casefold is instead **Kali's stock kernel 7.2.15 in QEMU** (`qemu-run.sh`, no KVM, boots in seconds), which has all of lzo, lz4, zstd, lzo-rle and Unicode. Asked of Julian (e1202205944c2a). **Julian: "Use the QEMU kernel"** (received in X1, 2026-12-02): X6's and X8's kernel check is Kali 7.2.15 in QEMU through `qemu-run.sh`, and §8.1's "each algorithm the WSL kernel supports" means that kernel.
- X0, F2FS compression (QEMU, `compress_mode=fs,compress_chksum`, 1 MiB file, `dump.f2fs -i`): `i_flags` 0x4, `i_log_cluster_size` 2, `i_compress_algrithm` lzo 0, lz4 1, zstd 2, lzo-rle 3, the next field (`i_compress_flag`, printed as `i_padding`) 1 = checksum, upper byte the level (zstd default 1: 0x101); each compressed cluster is `0xfffffffe`, the compressed block address(es), then `0xffffffff` up to 4 slots; `i_blocks` unchanged (257), `i_compr_blocks` 192 = blocks saved. `chattr +c` on a folder: new files and subfolders get `c`, files made before it do not. `chattr +F` (casefold) on an empty folder of a casefold volume makes lookup case-insensitive.
- **F0, 2026-12-02, `check-win.ps1` proven** (elevated, admin runner): wrapped `mkfs.fat` 12/16/32, `mkfs.exfat` and `mkudffs` (hd, 512 B) images (`tools/y4/wrap-vhd.py`) are CLEAN; a FAT16 copy with its chains freed FAILS (chkdsk exit 3, file unreadable 0x80070570); a wrong `format`, `shortName` and a missing file each FAIL. **The queue contract**: a fixed VHD (MBR or GPT, one partition) or a VHDX, with `<name>.expect.json` giving `name` and `format`; run it with `ask.ps1 -Kind admin -Script tools/y4/check-win.ps1`.
- **F0, 2026-12-02, checker limits**: `fsck.hfs` 540.1 `-n` does not report a wrong free-block count in a classic HFS MDB (exit 0); it does fail on a damaged catalog node (exit 8). `--replay` runs clean on fresh ext4, XFS, Btrfs, F2FS and NTFS images and leaves the input unchanged.
- **F0, 2026-12-02, Windows references** (`tools/y4/make-ref.ps1` → `X:\disk-atlas-testing\y4-bases\`: VHD or VHDX, `expect.json`, `dir-x.txt`, `fsutil.txt`, `boot.bin` after dismount; all nine CLEAN): `ref-fat12` (3 MiB VHD, 1.9 MiB volume: Windows' tools did not need the design's 2 MiB), `ref-fat16` 4 KiB clusters, `ref-fat32` 4 KiB clusters, `ref-fat32-small-clusters` 512 B, `ref-fat32-4kn` (4096-byte sectors, VHDX by Hyper-V's `New-VHD`; 1 sector per cluster, FSInfo sector 1, backup boot 6, 770 reserved), `ref-exfat-4k`, `ref-exfat-128k`, `ref-udf201`, `ref-udf250`. After a dismount the volumes are clean: BPB state byte 0, FAT[1] 0xFFFF / 0xFFFFFFFF, exFAT `VolumeFlags` 0 (0x2, VolumeDirty, while mounted writable), `PercentInUse` 0. MBR partitions start at sector 128 (64 with 4 KiB sectors).
- **F0, 2026-12-02, Windows' short names** (from `ref-fat32`: `dir /x` and the on-disk entries): a name in one case per part gets no long entry and the NT case bits in byte 12 (`lower.txt` 0x18, `lowerbas.TXT` 0x08, `UPPERBAS.txt` 0x10); mixed case (`MiXed.Txt`) gets a long entry and the alias `MIXED.TXT` with byte 12 = 0. Colliding names get `LONGFI~1`…`~4`, then `LO` + four hex digits + `~1`; `a b.txt` (two characters left of the base) gets the hashed form at once (`AB5079~1.TXT`), `a+b.txt` → `A_B~1.TXT`, `.hidden` → `HIDDEN~1`, `two.dots.txt` → `TWODOT~1.TXT`. **Check in F2 before assuming CP437**: on this PC (OEMCP 437, ACP 1252) the alias of `Ünïcode name ✓.txt` is stored as bytes `DC 4E CF 43 4F 44 7E 31` — the CP1252 / Unicode values of Ü and Ï, not CP437's.
- **F0, 2026-12-02, the Linux checker on the Windows references**: exFAT (both) and UDF 2.01 / 2.50 are CLEAN with every file read back (the kernel needs `-o unhide` to list UDF's Hidden files); the 4 KiB-sector FAT32 is checked from its raw dump (`ref-fat32-4kn.img --sector-size 4096`; `qemu-img` 11.1.2 cannot open the VHDX). `fsck.fat -n` rejects all five Windows FAT volumes, which chkdsk calls clean, for two things: **the label** is only in the root folder's label entry (Julian, e12022124016be: **accept this finding**; `check-linux.sh` accepts it only when it is the whole verdict), and **FAT32's FSInfo is stale**: Windows left the free count and next-free of a fresh format (75503 / 3 with about 100 clusters used) after writing and dismounting. That one stays a failure: F2 treats both FSInfo values as unvalidated hints and writes the real ones at close; with only the free count patched, the label is `fsck.fat`'s sole remaining finding.

**Lane E, unit E0 (2026-12-02/03).** Scripts and images: `X:\disk-atlas-testing\y4-e\e0\` (`make.sh`, `fixtures.sh`, `fuzz.sh`). WSL kernel 6.18.58.1-microsoft-standard-WSL2; e2fsprogs 1.47.2 at the first run, 1.47.4 later the same day (upgraded during the unit).

- E0: `ext4-view` is gone. `atlas-ext` is an own reader (path-addressed wrappers cannot carry a writer). No source of any other implementation was opened (nor `vendor/ext4-view`'s while writing the crate). It was written from the model's knowledge of the on-disk format and then measured: **no documentation page was fetched in this unit**, and some details the kernel documentation does not spell out (the htree hashes' word packing and the legacy hash's constants, the non-v3 journal tag size) came from that prior knowledge and are proven only by the measurements below (`debugfs dx_hash` vectors, kernel-written and `debugfs`-written journals). **Julian (e120309313121a): "Acceptable: verified by measurement is enough".** The app keeps no `fs/ext.rs`: `fs/mod.rs` re-exports the crate as `fs::ext`, as the other readers do. A node id is now the inode number (root 2).
- E0, mkfs.ext4 defaults (`dumpe2fs -h`): compat has_journal ext_attr resize_inode dir_index orphan_file; incompat filetype extent 64bit flex_bg metadata_csum_seed; ro_compat sparse_super large_file huge_file dir_nlink extra_isize metadata_csum; 256 B inodes, 64 B descriptors, half_md4, signed_directory_hash. A kernel-written journal then has `journal_64bit journal_checksum_v3`; ext3 journals have no features. E1–E5 must keep orphan_file and metadata_csum_seed volumes writable.
- E0, incompat decisions: read = filetype, recover, meta_bg, extents, 64bit, mmp, flex_bg, ea_inode, csum_seed, largedir, inline_data, encrypt (encrypted files and folders are an error), casefold (encoding 1 only). Refused at mount = compression, journal_dev, dirdata and unknown bits. Unknown ro_compat bits read, and `Ext::unknown_write_features()` gives them to E5.
- E0, hashes: all six (legacy, half-MD4, TEA, signed and unsigned) equal `debugfs dx_hash` and index every name of e2fsck -D built folders. `dx_hash -c` alone hashes the name as given; **`-c -e utf8` hashes the folded name** (NFD, full case folding, default ignorables removed, Unicode 12.1, then canonical ordering), which equals ours (`tools/gen_casefold.py`).
- **E0, the WSL kernel cannot mount casefold ext4** (`CONFIG_UNICODE` not set). E0 checked casefold against `mke2fs -d` + `debugfs` (the folder flag) + `e2fsck -fyD`. E3 and E5 need Kali's stock kernel in QEMU, as lane X uses (`y4-x\qemu-run.sh`), for the kernel check.
- E0, reader result: the manifest of `examples/walk` (names, kinds, sizes, content SHA-256, link targets, user xattrs, modes, a lookup of every name) equals the kernel's on 16 images of about 6 000 entries: ext4 defaults 4 KiB and 1 KiB, ext2 and ext3 (block maps, triple indirect), uninit_bg without metadata_csum, no 64bit, inline_data, casefold (against the source tree), meta_bg, six hash variants, and an unreplayed journal (2 transactions, 1 895 blocks). About 180 ms a volume including every content hash. Fuzz: the crate's `mount` target (a walk of everything reachable), 601 s, 31 983 runs, no finding.
- E0, not done by the reader: external journals (read without replay, `NotReplayed`), fast-commit blocks (the last full commit is shown), POSIX ACLs are returned in the on-disk form (E5 converts if the copy path needs the Linux form).
- **B1, 2026-12-02, the tree writer** (`atlas-btrfs` `src/write/`: `node.rs` edits a block's bytes in place, `txn.rs` copies on write and splits and joins, `check.rs` is the structural walk B3's `check` starts from). Decisions: a transaction holds its new blocks in memory and edits them there; addresses come from an `Allocator` and every block taken or given up is an `Event` (`Added`, `Replaced`, `Dropped`) that **B2 applies to the extent tree** (shared blocks and their children's references are B2's and B4's); a key added at the end of a leaf starts a new leaf; blocks under a quarter full join a neighbour; an edit that fails part way refuses the whole transaction. **All four checksum kinds are now verified on read** (before, only crc32c): recomputed on every tree block of the B0 `csum-xxhash`, `csum-sha256`, `csum-blake2`, default, dup, nnh, snap and zstd images.
- B1, 2026-12-02, measured with `X:\disk-atlas-testing\y4-b\b1\` (`check.sh` as julian, then `kernel.sh` and `mirror.sh` as root, `rebuild.sh` and `rebuild-ref.sh` as julian; kernel 6.18.58, btrfs-progs 7.3; logs beside them), on images whose fs tree and root tree the writer changed (1200 xattrs added, 600 removed, 150 grown) and whose superblock a test then pointed at them: the kernel mounts all eight read-only with every file and stat equal, all 600 xattrs read back and no error in its log; `dump-tree` lists them; both DUP copies of every new block are equal at the offsets of btrfs-progs' chunk tree, and with every first copy damaged the kernel reads all from the second. `btrfs check` itself needs the extent items (B2): without them it reports the back references and "root dir 256 not found". After `btrfs check --repair --init-extent-tree` rebuilt them, `check --readonly --check-data-csum` is clean on default, sha256 and snap; that rebuild fails on the **untouched** `^no-holes` image too ("failed to commit transaction: Read-only file system"), so it says nothing there.
- B1, 2026-12-02, tool notes: `btrfs inspect-internal dump-tree` exits 0 after a checksum failure (read its output); `btrfs-map-logical` finds only blocks that have an extent item (take offsets from `dump-tree -t chunk`).

**Lane X, unit X1 (2026-12-02/03).** The space layer is `atlas-xfs` `src/write/` (crate-private until X3). Scripts: `X:\disk-atlas-testing\y4-x\x1-*.sh`, `measure-xfs4-agfl.sh`; crate fixtures `src/fixtures/make_write_fixtures.sh`.

- X1 went ahead of F1: it uses none of F1's pieces (no `FileSystemWrite` method, no app row). X3 is the first unit that rebases on F1.
- X1, counters (computed from every AGF of default, reflink0, rmapbt0, finobt0, sect4k, d and the churned image): `sb_fdblocks` = Σ(`freeblks` + `flcount` + `btreeblks`); `agf_btreeblks` = (bnobt blocks − 1) + (cntbt − 1) + (rmapbt − 1); refcount tree blocks are ordinary allocations (owner `OWN_REFC`) counted in `agf_refcount_blocks` only.
- X1, wrapped AGFL (§6.1, carried from X0): kernel churn (`measure-xfs4-agfl.sh`, 400 rounds) leaves AG 0 with `flfirst` 113 > `fllast` 1 of 119 slots, `flcount` 8: `xfs\churn.img`. The crate's `w_churn` is the same made again (all four trees two levels), `w_repaired` is its copy with the AG trees rebuilt by `xfs_repair` phase 5, `w_forks` holds kernel-made unwritten, attr fork, BMBT and shared mappings.
- X1, rmapbt keys carry the attr-fork and BMBT flags and never the unwritten flag: our audit compares every node's lowest and highest key on the kernel's trees, and the kernel's `FS_IOC_GETFSMAP` answered 300 of 300 narrow ranges right on trees the engine split.
- X1, the kernel refuses an rmap record whose owner is not a possible inode number of the volume (`xfs_rmap_check_irec`; seen with test data).
- X1, the kernel's per-AG reservation at mount (`xfs_db -c agresv`): with rmapbt and reflink 632 of 32768 blocks, 373 of 19200, 5139860 of 268435455 (about 1/52); reflink0 435, rmapbt0 231, finobt0 197 of 32768. The writer keeps 1/48 of each AG free (metadata) and 1/32 (file data).
- X1 decisions: the AGFL is filled before each operation to (bno levels + 1) + 2 × (cnt levels + 1) + (rmap levels + 1), at most half the list, and trimmed above that + 6 (the kernel took lists of 12 to 18); new tree blocks carry the AGF's LSN until X3 logs (kernel mounts without an LSN complaint); file data is never put in blocks freed in the open transaction; a freed metadata block is remembered (`Buffers::stale`) for X3's cancel records.
- X1, refused at open: v4, unknown incompat or ro_compat bits, any log_incompat bit, a realtime section, **quotas on** ("quotas are on: write it on Linux", a lead decision X3 may revisit), an external log, a bad superblock checksum, blocks under 1 KiB. The dirty-log refusal is X3's.
- X1, the outside checks and what they show: (1) after random allocate/share/free that returns to the start state, `xfs_repair -n`, a kernel mount reading every file equal, more kernel churn and `xfs_repair -n` again are clean on default, reflink0, rmapbt0, finobt0, sect4k, churned, 1 KiB blocks and a changed UUID (`sb_meta_uuid`); (2) on images left with two-level trees and a wrapped AGFL, the kernel churns with an empty `dmesg` and `xfs_repair -n` says only `unknown block state` (blocks of made-up inodes) and `Incorrect reference count` where a real shared record is grown by their blocks. The `unknown block state` count is 1500 on every held image (1499 on churn, where two of them touch), the number of made-up single blocks still held, so the filter hides no leaked block. Both checks also pass on a volume with a short last AG (`mkfs.xfs -d agsize=21000b`: last AG 13800 blocks), worked in that AG (`XFS_STRESS_LAST_AG`, `x1-short.sh`, `OWNER_MIN=884832` for its range lookups).
