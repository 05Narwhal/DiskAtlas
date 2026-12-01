# Y3 hand-check (Julian)

**Final (unit Z2, 2026-12-01).** Screens seen on scratch images in dark and light: the NTFS and APFS confirmations, "writing on", and Properties with the Permissions section (width 422 px). Everything that needs several steps in the running app is a line below.

All writing stays behind Settings → Experimental features: off, foreign volumes are read-only and "Enable writing" is hidden. Never check writing on a disk you care about: use images and scratch disks. Check screens in dark and light.

## NTFS on Windows (on a VHD)

| # | Check |
|---|---|
| 1 | Make a scratch VHD, take its volume offline for Disk Atlas, Enable writing: the confirmation reads well (it says a volume whose `$LogFile` is all `0xFF` shows no files on a read-only attach until Windows mounts it read-write). |
| 2 | Copy files and folders in: Windows lists them with the same sizes, hashes and all four dates; a sparse file stays sparse. A file that is both sparse and compressed lacks Windows' sparse attribute (known, not measured). |
| 3 | Streams, hard links, symlinks, junctions written by Disk Atlas open correctly in Windows (chkdsk and the file stage are clean on the six `z-*` images and on `z-app-copy`, which the app's copy path wrote from a host folder with streams, links and a hard-linked set; look at them in Explorer once). |
| 4 | Compressed folder and compressed files: Windows shows them as compressed and reads them. Not seen on a Windows-made volume: attribute flag `0x0001` on a small file inside a compressed folder. |
| 5 | Delete: the item shows in Explorer's Recycle Bin and restores from there, and the size shown for a binned folder is sensible. |
| 6 | Permissions tab: names and rights match `icacls`; the editor's changes and "replace all child permissions" leave only the new entries. |
| 7 | The USN journal: Windows tools read our records (`fsutil usn readjournal`). Journal trimming and page padding follow the documentation; no Windows journal here was long enough to compare. |
| 8 | 8.3 names: short names exist on an 8.3-on volume. Windows' hash for the 5th and later short names is not reproduced (valid and unique). |
| 9 | Global Recycle Bin: items from every open disk, the Drive column, Empty with one confirmation. |

## BitLocker (on a Windows-made VHD)

| # | Check |
|---|---|
| 10 | Unlock, Enable writing, write, turn off; Windows unlocks the volume and reads the files. |
| 11 | Not measured: 64 KiB clusters, 4Kn disks, used-space-only encryption, Windows older than 11, BitLocker To Go, a recovery-password unlock. |
| 12 | Writing a BitLocker partition of a physical disk: never done. Use a scratch USB stick only. |

## Disks and images

| # | Check |
|---|---|
| 13 | The write guard against a real offline NTFS, BitLocker or APFS partition on a physical scratch disk (only pure and in-memory tests so far). |
| 14 | A checksummed DMG stays read-only; a raw DMG written by Disk Atlas attaches on a Mac (`hdiutil attach`). |

## macOS NTFS and the Mac run (**not driven**)

| # | Check |
|---|---|
| 15a | Copy a file with a Finder tag or a resource fork from a Mac into an NTFS volume: it arrives with `AFP_AfpInfo` and `AFP_Resource` streams (the 60-byte layout is from documentation); a Mac reading the volume over SMB sees the tag. Not compiled on macOS. |
| 15b | Copy a symbolic link and a hard-linked pair from Linux or macOS into NTFS (relative targets only, `/` becomes `\`). Compiled and unit-tested on Linux only. |
| 15 | NTFS writing on macOS (`authopen`, `diskutil`, unmount, mount again on quit): type-checked only, never run. |
| 16 | APFS: run `tools/y3/mac-check.sh` on a Mac. **APFS writing stays Experimental until that run is clean.** |
| 17 | Mac-made APFS containers, never available here: reaper refusal, name hashes of non-ASCII names, snapshots and the records macOS writes for them, free-queue trees of more than one level, `om_snapshot_tree_oid` (physical or virtual), object-map retention, the checker's record checks, the reserve refusal. |
| 18 | A container with two volumes under write: eject and quit close both; the same-name refusal. |
| 19 | The checkpoint's flush cost on a real USB disk (every number is ext4 in WSL). |
| 20 | Finder reads the put-back record and the `.DS_Store` Disk Atlas wrote. |
| 21 | `platform/host_facts.rs` builds on macOS. |

## Linux (**not driven**)

| # | Check |
|---|---|
| 22 | udisks2 path (`OpenDevice` with `O_SYNC \| O_EXCL`, `Unmount`, `Mount`), unmount before writing and remount on turning off and on quit (a running job may keep the device busy). |
| 23 | The kernel's `O_EXCL` refusal for a mounted partition, and the access-denied path for a non-root user. |
| 24 | The app builds on Linux with `platform/host_facts.rs` (only a stub crate was run). |

## Repository

| # | Check |
|---|---|
| 25 | The `atlas-ntfs` version bump to 26.0.3-a is uncommitted, so a committed `atlas-ntfs` does not resolve the committed `atlas-fs-core`. |
| 26 | Not seen: a long idle in the NTFS app flow (the idle timer that turns writing off), copy in through the app's UI, delete to the bin, restore, empty (all ran through the engine and the queue images, never driven by clicks on a window). |
| 27 | Not driven: the BitLocker flow in the app (unlock, the offer, the confirmation, Enable writing, write, turn off), dark and light. Its images (`s5-app-bitlocker-*`) are CLEAN in Windows. |
| 28 | Not driven: the Permissions editor's push-down job, add by typed name, owner change, cancel a running walk, keyboard path, and the Properties window at 360 px and at 640 px (the window opened at 422 px; the ) of a bracketed name never wrapped in the rows seen). |
| 29 | Not driven: the merged Recycle Bin with a writable disk's rows (restore, delete, empty, the clash prompt) and at 640 px; the bin of 10,000 items (first rows' time) needs a big bin and was not built on your real one. |
| 30 | Seen once: the sidebar row of a volume with writing on shortens to "Writin…" and "N…" / "AP…" at the default sidebar width. Decide if that is acceptable. |
| 31 | Not measured: `` with `` on a volume, the journal cost per operation, the mount cost of the free-record probe on a big old volume, and an attribute list on the fragmented-file image as chkdsk sees it (no such image is in the queue). |
| 32 | `check-ntfs.ps1` only looks for `icacls` lines, not that old entries are gone after a permission walk; compare `icacls` before and after by hand (row 6). |

