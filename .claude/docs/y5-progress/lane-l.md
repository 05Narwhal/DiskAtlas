# Y5 lane L progress

## A1 gap list for lane L (generated from the capability descriptions, 2026-12-15)

**Tier 1 data risk (a write path that is partial or unproven)**

- ext2, ext3 and ext4, write side, CrashSafety: partial (a torn write of the 1 KiB superblock on a one-group volume has no backup and cannot be repaired (as for the kernel))
- F2FS, write side, CrashSafety: partial (140 old cut images judged by fsck exit code only; the stricter gate ran on 27 images and the casefold cuts)

**Tier 2 write contract (A2 builds verify-after-write; each lane the repair rows)**

- ext2, ext3 and ext4, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- XFS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- Btrfs, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)
- F2FS, write side, RepairInWrite: not supported (contract in Y5 A1, engine work later)

**Tier 3 missing feature or limit**

- ext2, ext3 and ext4, read side, Acls: partial (POSIX ACLs are extended attributes, readable raw)
- ext2, ext3 and ext4, read side, Encryption: not supported (fscrypt folders are not opened)
- XFS, read side, Journal: not supported (mount() does not replay the log; a volume that was not unmounted cleanly may show the state before its last changes)
- XFS, read side, Xattrs: not supported (extended attributes are not read by the read-only mount)
- XFS, read side, Encryption: not supported
- Btrfs, read side, Snapshots: partial (subvolumes and snapshots are folders of the default subvolume; no snapshot list or read-only view)
- Btrfs, read side, Xattrs: not supported (reading extended attributes)
- Btrfs, read side, MultiDevice: not supported (one device only; RAID0, RAID5, RAID6, RAID10 profiles)
- Btrfs, read side, Journal: not supported (log tree replay: a volume not unmounted cleanly may show the state before its last changes)
- Btrfs, read side, Encryption: not supported
- F2FS, read side, Encryption: not supported (encrypted files do not open; names list as base64)
- F2FS, write side, MultiDevice: not supported (several devices stay read-only)


## From A2 (2026-12-15): replay and detect, read from the refusal sites

- unverified: XFS refuses a log with changes only Linux can replay (`atlas-xfs write/log.rs:262`) and replays its own log on mount (`write/mount.rs:117`); no test shows a dirty volume refused; the read side does not replay (cell above) -> L3
- unverified: Btrfs refuses a non-zero log root on commit (`atlas-btrfs write/commit.rs:84`); no test found -> L2
- unverified: ext refuses at `mount_write.rs:83` (test `writable.rs:999`); F2FS at `write/engine.rs:175` (test `writable.rs:1031`)

## From A4 (2026-12-15): the P5 additions (unit L6)

fs-core has new defaulted `FileSystem` methods (`link_count`, `volume_uuid`, `health`, `capabilities`) and the rule that a state that forbids writing is `Error::ReadOnly`. Your part is unit L6 (row in the plan).

- missing: `capabilities()`, `volume_uuid()`, `link_count()` (lift the inherent method of xfs, btrfs, f2fs) and `health()` for ext, Btrfs, XFS and F2FS -> L6
- missing: Btrfs (`write/commit.rs:84`) and F2FS (`write/engine.rs:175`) refuse a not-clean volume with `Unsupported`; the rule says `ReadOnly` -> L6
