# Changelog

All notable changes to Disk Atlas are listed here, newest first. Versions are `YY.minor.patch` with
an optional pre-release tag. The release workflow uses the section whose heading matches the tag as
the release notes.

## [Unreleased]

### Fixed

- **FAT: items two or more folders deep could not be changed.** On a FAT12, FAT16 or FAT32 volume with writing on,
  renaming, deleting, replacing or re-dating a file or folder that deep could fail with "node does not exist" once a
  folder above it had been read. Nothing was written. Disk Atlas 26.1.0-beta has this fault.
- **F2FS: files written by Linux could become unreadable.** After Disk Atlas replaced the content of a file that Linux
  had written, Linux could fail to read it ("Structure needs cleaning") or could read other data once the old space
  was used again. Disk Atlas 26.1.0-beta has this fault. It no longer leaves the old cached extent behind; a volume
  already written that way is repaired by `fsck.f2fs` on Linux, and Disk Atlas's check now reports it.
- F2FS: deleting an uncompressed file Linux had reserved space for (`fallocate`) left the volume's used-space count too high until
  `fsck.f2fs` repaired it (no file data affected), and the check wrongly reported such files as damaged.

### Changed

- Btrfs filesystems that span several disks are put together and listed as one set, which says when a member is
  missing or out of date. Disk Atlas reads them; it does not write them.
- An XFS volume inside LUKS can be given its realtime device, so its realtime files open.
- A volume whose saved `fsync` changes cannot be written back now says so when writing is asked for, not at the
  first change.
- Most F2FS volumes that lost power or were unplugged can be written. Files saved by `fsync` after the last
  checkpoint are first written into a checkpoint of their own, and files deleted while still open are given back.
  A volume that fails its check has to be mounted on Linux first.
- ext4: attribute values kept in inodes of their own (`ea_inode`) are written, volumes whose journal uses fast commits
  can be written (those that lost power included, unless a pending change is to a file kept inside its inode), and new
  files and folders take their folder's default ACL.
- XFS: files with more extended attributes than fit in one block can have them changed.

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
  and Mac OS Extended (Journaled, Encrypted), unlocked with a password or recovery key and written through. LVM and Linux RAID inside
  LUKS (how Ubuntu and Debian encrypt a disk) are opened too, and written on raw images.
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

### Fixed

- **Windows: a name ending in a dot or a space is no longer taken for its neighbour.** With `notes.` beside
  `notes`, opening, copying or moving `notes.` to the Recycle Bin could act on `notes`. The named file is now
  used, and the Recycle Bin refuses such a name, which Windows cannot put there.
- A tab keeps its search when you switch away and back.
- A CSV cell holding a line break no longer draws over the rows around it.
- Quick Look gives a picture's own size in pixels, not the size it was drawn at (SVG files and large pictures).

### Known problems

- Classic HFS has no journal: a power cut while Disk Atlas writes one can leave a volume that Apple's `fsck.hfs` cannot always repair (it repaired 153 of 168 test cuts). The app says so before writing.
- The writers have not been tried on a Mac, and burning is refused on macOS; no real burner was available for testing (the burn code ran against an emulated drive).
- Windowed video can still show a rare repeated picture; it comes from the way GPUI presents frames.
- Windows on Arm and Linux arm64 are not built. macOS packages are built only by the release
  workflow and have not been run by the author.
- Nothing is signed with a paid certificate; see the README for how to open the app on each system.
