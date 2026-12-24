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

- A cancelled or failed move to another drive left a partial copy with no undo step. It is now a step while the original is whole, and never once the original has started to go.
- A Replace cancelled or failed before the new file was in place left the old one in the Recycle Bin. It now comes straight back.

**Fixed, on disk images:**

- A change of case could not be renamed on FAT, exFAT, NTFS, HFS+ or UDF. UDF also refused it in the engine (`atlas-udf` 6259e8e, on its `main`).
- Pasting onto HFS+, HFSX (and APFS, same rule) a folder holding both spellings of an accented letter failed half way with "already exists", leaving a partial copy.

**Checked:** every image writer except APFS (no Linux tool makes one) ran copy-in, rename, new folder, copy within the volume, bin, restore, delete, empty bin, and a paste from ext4 with awkward names, on scratch images made in WSL. `fsck.fat`, `fsck.exfat`, `e2fsck`, `xfs_repair -n`, `btrfs check`, `fsck.f2fs`, `fsck.hfsplus`, `ntfsfix -n` and `udfinfo` were clean, except HFSX, where a fresh `mkfs.hfsplus -s` image gets the same folder-count complaint. `chkdsk` (read-only, admin job 20261224-035649-c4d) was clean on the FAT12, FAT16, FAT32, exFAT, NTFS and UDF images, before and after the writes. The host tests also pass inside a case-sensitive NTFS folder. The harness is `X:\disk-atlas-testing\y5-e\e1_harness.rs` with `mk.sh` and `fsck.sh`.

**Left as specified or harmless:** a folder pasted into itself on a disk image is copied once (`y3-apfs-write.md` section 10; kept, the manager's decision). A paste onto HFSX numbers "case" beside "Case" although the volume could hold both.

**Open.**

- unverified: copy, move, replace and rename through the running app (the test pipe cannot paste) -> Z
- unverified: APFS writes by an outside checker (no Linux tool makes an APFS image) -> Z
