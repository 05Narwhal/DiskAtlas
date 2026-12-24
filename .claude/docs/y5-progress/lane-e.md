# Lane E: write bug hunt (overnight, 2026-12-24)

## E1: copy, move, rename, new folder, delete, duplicate, undo, paste between volumes

**Fixed, on this computer** (`ops/`, each with a test):

- Undo and redo of a change of case only ("report.txt" to "Report.txt") always refused.
- A rename could land on another item's case variant where case matters (Linux, case-sensitive folders) and destroy it.
- Replace on a pasted or moved top-level file did not record the old file: undo removed the new one and left the old in the bin.
- Replace binned a whole folder for a file of its name, or anything holding the incoming item. The item now arrives beside it, as in a merge.
- The source's own folder reached through a junction or link was taken for another one: Replace binned the source.
- Shift+Delete of a junction or folder link failed.
- A folder numbered for a clash lost its name shape ("v1.2" became "v1 (2).2").

**Fixed, on disk images:**

- A change of case could not be renamed on FAT, exFAT, NTFS, HFS+ or UDF. UDF also refused it in the engine (`atlas-udf` 6259e8e, on its `main`).
- Pasting onto HFS+, HFSX (and APFS, same rule) a folder holding both spellings of an accented letter failed half way with "already exists", leaving a partial copy.

**Checked:** every image writer except APFS (no Linux tool makes one) ran copy-in, rename, new folder, copy within the volume, bin, restore, delete, empty bin, and a paste from ext4 with awkward names, on scratch images made in WSL. `fsck.fat`, `fsck.exfat`, `e2fsck`, `xfs_repair -n`, `btrfs check`, `fsck.f2fs`, `fsck.hfsplus`, `ntfsfix -n` and `udfinfo` were clean, except HFSX, where a fresh `mkfs.hfsplus -s` image gets the same folder-count complaint. `chkdsk` was not run. The harness is `X:\disk-atlas-testing\y5-e\e1_harness.rs` with `mk.sh` and `fsck.sh`.

**Open.**

- No pass through the running app: the changes are in the operations, not the views, and the pipe cannot paste. Owner: manager, for the next verification round.
- APFS images were not exercised or checked from outside (no Linux tool makes one). Owner: manager, next testing round.
- `chkdsk` was not run on the FAT, exFAT, NTFS or UDF images. Owner: manager, next testing round (needs the admin runner).
- The rename fix for names that differ only in case is untested on a case-sensitive folder or on Linux. Owner: manager, next testing round.
- A folder pasted into itself on a disk image is copied once, as `y3-apfs-write.md` section 10 says; on this computer it is refused. Refusing on images too would change specified behaviour. Owner: Julian (scope).
- A paste onto HFSX numbers "case" beside "Case" although the volume could hold both. Owner: manager, unassigned.
- A cancelled or failed move to another drive leaves the partial copy at the destination with no undo step. Owner: manager, unassigned.
- A Replace cancelled or failed half way through the new file leaves the old one in the Recycle Bin with no undo step. Owner: manager, unassigned.
