# Changelog

All notable changes to Disk Atlas are listed here, newest first. Versions are `YY.minor.patch` with
an optional pre-release tag. The release workflow uses the section whose heading matches the tag as
the release notes.

## [Unreleased]

### Changed

- F2FS: files deleted while still open are given back when a volume that lost power is written.
- ext4: a volume that uses fast commits and lost power can be written, unless a pending change is to a file
  kept inside its inode.
- Hop: two copies of this version agree on a post-quantum hybrid key exchange (X25519 with ML-KEM-768), so a
  transfer recorded today stays unreadable to a future quantum computer. With an older copy (26.2.0-beta) the
  transfer is encrypted and paired as before, but is not post-quantum. Nothing has to be paired again.
- An XFS volume inside BitLocker, VeraCrypt or Core Storage is offered its realtime device too, and a realtime
  device that is encrypted itself can be picked once it is unlocked.
- An ext2, ext3 or ext4 volume that keeps its journal on another device can be given that device (right-click,
  Journal device). What waits in the journal then shows, and the volume can be written.
- A sidebar row shows its folder even while its disk page covers it.

### Fixed

- Writing is not turned on for a volume while a copy is reading from it, so a delete or a new write cannot
  take blocks the copy has not read yet and hand it another file's bytes.
- F2FS: removing or replacing a compressed file that Linux had preallocated (`fallocate`) no longer leaves
  the volume's block count wrong, and such a volume is no longer called damaged.

## [26.2.0-beta] - unreleased

This release fixes faults in 26.1.0-beta that can lose data or show file names to other users. Please update.

### Security

- **Windows: the index service showed every file name to any signed-in user.** With a "For everyone"
  install, any user of the PC could get the names of all files on its fixed NTFS drives. The service now
  sends a user only the names that user may list, takes only users signed in at this PC and runs with
  fewer rights. **A "For everyone" install of 26.1.0-beta stays open in this way until it is updated.**
- **A disk image could send Windows to another computer or to a disk.** A VHD, VHDX or qcow2 image can
  name a parent or backing file by path. An image naming a network share made Windows send your sign-in
  details to that server when the image was opened, and one naming a device reached a raw disk. Network
  shares other than the image's own, and device paths, are no longer followed.

### Added

- **Hop:** send files and folders to another computer on your local network. Devices are found by
  themselves, paired with a six-digit code and talk over an encrypted connection; an interrupted transfer
  can be resumed. Hop is off until you switch it on in Settings.
- **More disks and images:**
  - Linux RAID (read RAID 0, 1, 4, 5, 6 and 10; write 0, 1 and 10 in disk images) and LVM2 (read; write
    plain and striped volumes in disk images), also inside LUKS.
  - Windows Dynamic Disks (read; write simple, spanned and striped volumes in disk images).
  - Windows Storage Spaces (read only: simple, mirror, parity, tiered and thin spaces).
  - Fusion Drives (read only).
  - ZFS pools are listed with their disks and what is missing. The files on them are not read yet.
  - Btrfs file systems that span several disks are put together and read, with a note when a disk is
    missing or out of date.
  - EROFS and Windows Imaging (WIM) files, read only, and Android sparse images.
- **Creating archives:** TAR and TAR.XZ join ZIP, 7z, TAR.GZ and TAR.ZST. Any of them can be split into
  volumes (`.001`, `.002`, …), and a split set opens directly.
- **Command palette** (Ctrl+Shift+P), **Filter this folder** (Ctrl+Shift+F), **Select by pattern** and
  **Invert selection** (Ctrl+Alt+I).
- A **Folders first** sort option, and a choice between the bottom bar and a window for transfers.
- **Sidebar:** close, rename, reorder and hide sections, make your own, and see recent folders.
- **Column view** has a preview column, and each column can be given its own width.
- The storage bar opens into a list of kinds with their sizes, and drives on This computer show their size.
- **Calculate size** on a folder's menu. Properties of a folder or of several items shows their size and
  what they hold; Properties of a disk can show its identifier, its journal and whether it can be written.
- **Windows:** a setting for what happens when a drive or phone is connected (nothing, unless you choose).
  "Show in folder" from another program selects the file when Disk Atlas already shows that folder.
- **Encrypted files on NTFS (EFS)** can be copied out with the owner's certificate (Settings, Disks and
  writing).
- If the app freezes for a few seconds, it writes a short record of what it was doing to its log folder.
  The record stays on your computer.

### Changed

- **Copy directly from one disk to another** by paste or drag, also onto a disk in the sidebar or a tab.
  Copies keep NTFS permissions and file attributes where the target can hold them, and say what was left
  behind.
- Files copied onto a disk or image are read back and compared (except NTFS on Windows). **Verify every
  write** in Settings adds NTFS.
- Before a copy, names the target cannot store are listed once, to be renamed or skipped.
- **APFS writing is experimental.** It has never been checked on a Mac.
- Writing to more volumes:
  - Damage that the system's own check tool would fix without asking can now be repaired as part of your
    first change, with the old bytes saved first (FAT, exFAT, NTFS, HFS, HFS+, ext, XFS; less than the
    tool repairs on some of them).
  - HFS+: files with several names (hard links) can be renamed and removed, and a journal that no Mac has
    used yet is accepted.
  - ext4: large attribute values, volumes whose journal uses fast commits, and default permissions (ACLs)
    for new files.
  - XFS and F2FS: permissions (ACLs); XFS also files with many attributes.
  - F2FS: most volumes that lost power or were unplugged. One with files deleted while still open, or one
    that fails its check, has to be mounted on Linux first.
- Reading volumes that were not closed cleanly: NTFS, XFS, Btrfs, ext4 and F2FS show what their logs hold,
  without writing to the disk. A damaged or unknown log is reported.
- Btrfs: data checksums are checked when reading, and snapshots open read only.
- An XFS volume inside LUKS can be given its realtime device; other XFS realtime files are picked from the
  volume's menu.
- LUKS volumes with 192-bit AES keys or the SHA-384 or RIPEMD-160 hashes unlock.
- On Windows, a volume in a format Disk Atlas cannot fully handle yet is read through Windows if Windows
  has it mounted. With Experimental features on, Disk Atlas reads it itself.
- A volume that carries ZFS labels is not opened for writing.
- Text fields copy, cut, paste and select all, and text in Quick Look and the side preview can be selected
  and copied.
- 3D models are drawn by a separate process, so a fault in the graphics driver does not take the app down.
- A network share, disc or phone that stops answering is reported instead of leaving the app waiting.
- Removable drives are not measured while "Network and removable drives" is off.
- Disk Atlas writes far less to your disk. The saved search index of a drive is no longer rewritten whole every five
  minutes: what changed is added to it. The saved folder sizes of a large drive are written less often. The first
  start after updating builds each saved index once more.

### Fixed

Faults that could lose or damage data:

- **NTFS: a volume could stop mounting.** When creating very many files made the volume's file table grow
  on fragmented free space, part of the table's own index was not saved, and the volume did not mount
  again. Disk Atlas 26.1.0-beta and the published 26.1.x `atlas-ntfs` crates have this fault.
- **NTFS: a power cut could lose files from a large folder.** Cut off while names were added to or removed
  from a large folder, the volume could lose names that were already there or be left with a damaged folder.
  Disk Atlas 26.1.0-beta and the published 26.1.x `atlas-ntfs` crates have this fault.
- **NTFS: creating very many files stopped with "MFT full"** after a few hundred thousand files, on a disk
  with plenty of room. Disk Atlas 26.1.0-beta and the published 26.1.x `atlas-ntfs` crates have this fault.
- **F2FS: files written by Linux could become unreadable.** After Disk Atlas replaced the content of a file
  that Linux had written, Linux could fail to read it ("Structure needs cleaning") or could read other data
  once the old space was used again. Disk Atlas 26.1.0-beta and the published 26.1.x `atlas-f2fs` crates
  have this fault. A volume already written that way is repaired by `fsck.f2fs` on Linux, and Disk Atlas's
  check now reports it.
- **FAT: items two or more folders deep could not be changed.** Renaming, deleting, replacing or re-dating
  them could fail with "node does not exist". Nothing was written. Disk Atlas 26.1.0-beta and the published
  26.1.x `atlas-fat` crates have this fault.
- **Windows: a name ending in a dot or a space was taken for its neighbour.** With `notes.` beside `notes`,
  opening, copying or moving `notes.` to the Recycle Bin could act on `notes`. The named file is now used,
  and the Recycle Bin refuses such a name, which Windows cannot put there. Disk Atlas 26.1.0-beta has this
  fault.
- F2FS: a volume that had lost power could be written over files that had been saved just before.
- APFS: while a volume was being written, an open snapshot, a folder listing or an open file could fail or
  show other files' data.
- Deleting from a volume while a copy was reading from it could put wrong bytes in the copy.
- UDF: a damaged volume where two files share the same space was accepted for writing.
- A rename could replace another file whose name differs only in case, where case matters.
- **Replace** could move a whole folder to the Recycle Bin for a file of the same name, or move the source
  itself there when it was reached through a junction or link.
- A move to another drive that failed or was cancelled can now be undone, and a failed Replace gives the
  old file back.

Other fixes:

- Opening a second window could hang the app. Several windows or instances no longer overwrite each other's
  settings, tabs, pins and labels.
- A change of case only can be renamed on FAT, exFAT, NTFS, HFS+ and UDF, and undone on your computer.
- Shift+Delete works on a junction or folder link, and a copy says which links it left out.
- Pasting a folder with two spellings of one accented name onto HFS+ or APFS no longer stops half way.
- A tab keeps its search when you switch away and back.
- A password prompt stays with its window and closes when you leave the volume, and names the disk.
- Searching an opened image no longer waits for a drive to finish being indexed.
- A volume that cannot be read no longer says "Indexing…" for ever.
- The rename box stays on its own item when the folder changes under it.
- Some file types no longer come up without an icon.
- Btrfs: some small compressed files written by recent Linux did not open.
- F2FS: deleting a file that had space reserved for it left the used-space count too high.
- TAR.XZ and TAR.ZST archives whose first file does not compress no longer show as a single file, and hard
  links in TAR archives read as files.
- A damaged CAB archive could crash the reader.
- A CSV cell holding a line break no longer draws over the rows around it.
- Quick Look gives a picture's own size in pixels, not the size it was drawn at.
- Settings and Quick Look show their text in full in narrow windows.

### Known problems

- NTFS: on a volume with no room for a second copy of a folder's index blocks, removing a file updates the
  index in place and is not safe against a power cut.
- NTFS: a folder listing held open while later writes make that folder's index grow can end in an "out of
  bounds" error. Reload the folder.
- APFS writing is experimental, and no writer has been tried on a Mac.
- Windows: on a drive whose names come from the index service, search results show a size of 0 B and no
  dates, and searches by size or date there are wrong.
- Windows: uninstalling can leave the "Disk Atlas Hop" firewall rule behind, and installing for everyone
  can fail to make it, when the PC is busy.
- Classic HFS has no journal: a power cut while Disk Atlas writes one can leave a volume that Apple's
  `fsck.hfs` cannot always repair (it repaired 153 of 168 test cuts). The app says so before writing.
- Linux RAID, LVM, ZFS, Storage Spaces and Fusion Drive support has been tried on test images only, not on
  real disks. Dynamic Disks were tried with images made by Windows Server 2003 R2 and 2008 R2.
- Hop has not been tried between two physical computers. Many small files send at about half the speed of
  a plain copy, and a retry within 15 seconds of a crashed sender is told the receiver is busy.
- WIM files with solid (`.esd`) compression are not read.
- Burning is refused on macOS, and no real burner was available for testing (the burn code ran against an
  emulated drive).
- Windowed video can still show a rare repeated picture; it comes from the way GPUI presents frames.
- Windows on Arm and Linux arm64 are not built. macOS packages are built only by the release
  workflow and have not been run by the author.
- Nothing is signed with a paid certificate; see the README for how to open the app on each system.

## [26.1.0-beta] - unreleased

The first public release: the app that has been used daily by its author, with a tag for every
platform and the repository opened.

### Added

- **Disks Windows cannot read, and their writers:** HFS, HFS+ and HFSX, APFS, ext2/3/4, Btrfs, XFS and F2FS,
  alongside NTFS, FAT12/16/32, exFAT, UDF, littlefs, Amiga FFS/OFS, SquashFS and cramfs; ISO 9660 (Joliet,
  Rock Ridge) is read only. Partition maps: GPT, MBR and Apple Partition Map. Disk Atlas reads and writes
  these itself, with no drivers: writing needs an explicit Enable writing and a confirmation, every writer
  was checked against the format's own tools on images it wrote, and a journal or intent log is kept right
  at every point of a crash.
- **Disk images opened without mounting:** DMG (UDIF, written compressed too), sparse images and sparse
  bundles, qcow2, Disk Copy 4.2, VHD and VHDX, VMDK, VDI and raw images.
- **Encrypted volumes:** BitLocker and BitLocker To Go, LUKS1/LUKS2, VeraCrypt and TrueCrypt, APFS Encrypted
  and Mac OS Extended (Journaled, Encrypted), unlocked with a password or recovery key and written through.
- **Burning:** a UDF disc on a CD, DVD or Blu-ray burner (Windows and Linux), only when you press Burn.
- **Archives as folders:** ZIP, TAR, 7z, RAR, cpio, ar, CAB, LHA and StuffIt.
- **Quick Look** (Space): images, video and audio with subtitles, PDFs, text and code, Markdown, CSV,
  Office documents and 3D models, with a full-screen mode.
- **Instant search** over whole drives from a name index built in the background and saved between
  runs.
- **Folder sizes and a storage bar**, Properties, Settings, light and dark themes.
- **Copying out** of foreign disks with Mac resource forks and metadata kept where possible.
- **iPhone** storage and photos over USB.
- **Packages for every platform:** Windows installer and portable zip, macOS `.dmg` (Apple silicon and
  Intel), Linux AppImage, `.deb` and `.tar.gz`, each with a SHA-256 in `SHA256SUMS.txt`.

### Changed

- Quick Look skip arrows are two chevrons that light one after the other, without a circle.
- Video playback paints on the display's frame clock and takes its pictures from the audio clock, so
  motion is even.
- The Details tab and the Properties header wrap long names inside their panel.
- Full-screen Quick Look puts a black strip under the window's last row so the taskbar stays hidden.

### Known problems

- Classic HFS has no journal: a power cut while Disk Atlas writes one can leave a volume that Apple's `fsck.hfs` cannot always repair (it repaired 153 of 168 test cuts). The app says so before writing.
- The writers have not been tried on a Mac, and burning is refused on macOS; no real burner was available for testing (the burn code ran against an emulated drive).
- Windowed video can still show a rare repeated picture; it comes from the way GPUI presents frames.
- Windows on Arm and Linux arm64 are not built. macOS packages are built only by the release
  workflow and have not been run by the author.
- Nothing is signed with a paid certificate; see the README for how to open the app on each system.
