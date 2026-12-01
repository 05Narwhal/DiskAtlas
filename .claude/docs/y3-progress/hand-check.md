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
| 21 | `platform/host_facts.rs` builds on macOS: Z3 compiled it and its tests for `x86_64-apple-darwin` (stub crate with `xattr` and `rustix`, clippy `-D warnings` clean, the `mac_streams` branch included), so only the whole app on a Mac is left. The 60-byte `AFP_AfpInfo` layout matches Samba's `vfs_fruit` notes (size 0x3c, signature and version big-endian, backup date 0x80000000 as of Z3) but was never read on a Mac (see 14 to 15b). |

## Linux (**not driven**)

| # | Check |
|---|---|
| 22 | udisks2 path (`OpenDevice` with `O_SYNC \| O_EXCL`, `Unmount`, `Mount`), unmount before writing and remount on turning off and on quit (a running job may keep the device busy). |
| 23 | The kernel's `O_EXCL` refusal for a mounted partition, and the access-denied path for a non-root user. |
| 24 | The app builds on Linux with `platform/host_facts.rs`: the file was compiled and clippy-checked for `x86_64-unknown-linux-gnu` in a stub crate (Z3); the whole app was not. |

## Repository

| # | Check |
|---|---|
| 25 | The `atlas-ntfs` version bump to 26.0.3-a is uncommitted, so a committed `atlas-ntfs` does not resolve the committed `atlas-fs-core`. |
| 26 | Z3 drove in the running app (dark, scratch profile, scratch image copies): Enable writing on an NTFS volume, a host folder pasted in (streams, hard link, symlink, junction), delete to the volume's bin, the merged Recycle Bin view, Restore, "Empty this disk's bin" (scoped confirmation: 1 item, the host bin untouched), Turn writing off. Windows' check of each result is CLEAN with event 55: 0 (`z3-app-copy`, `z3-bin-delete`, `z3-bin-restore-empty`). Still not seen: a long idle (the idle timer that turns writing off) and the bin of the real host (Empty on it was left alone on purpose). |
| 27 | Z3 drove the BitLocker flow in the app (dark): wrong password message, unlock, Enable writing with its confirmation ("The disk stays encrypted"), the password asked again, two files pasted in, Turn writing off keeps the volume unlocked. `z3-bitlocker` is CLEAN in Windows (file stage with a stream), event 55: 0. Light: the same flow, `z3-bitlocker-light` CLEAN (the password strip's words were cut before Z3: fixed). |
| 28 | Z3 drove the Permissions editor in the app (dark): add by typed name (Everyone), Make owner (Administrators), Apply, the push-down confirmation, "Changed the permissions of 10 items", the Properties window at 360 and 640 px (no `)` wrap, no clipping), the editor and Properties in light. `z3-app-copy` is CLEAN in Windows with `icacls` showing `Everyone:(OI)(CI)(RX)`. The editor at 360 px and its keyboard path (typed name + Enter) were driven in light. Not driven: cancel of a running walk (needs a tree large enough to catch). |
| 29 | Merged Recycle Bin: driven at the default width (dark) with a writable disk's rows: restore, empty this disk's bin. Also driven in light and at a 640 px window (the headers wrapped before Z3, one line now). Not driven: the clash prompt; the bin of 10,000 items (first rows' time) needs a big bin and was not built on your real one. |
| 30 | Seen once: the sidebar row of a volume with writing on shortens to "Writin…" and "N…" / "AP…" at the default sidebar width. Decide if that is acceptable. |
| 31 | Not measured: `` with `` on a volume, the journal cost per operation, the mount cost of the free-record probe on a big old volume, and an attribute list on the fragmented-file image as chkdsk sees it (no such image is in the queue). |
| 32 | `check-ntfs.ps1` only looks for `icacls` lines, not that old entries are gone after a permission walk; compare `icacls` before and after by hand (row 6). |

