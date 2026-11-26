# Changelog

All notable changes to Disk Atlas are listed here, newest first. Versions are `YY.minor.patch` with
an optional pre-release tag. The release workflow uses the section whose heading matches the tag as
the release notes.

## [26.1.0-beta] - unreleased

The first public release: the app that has been used daily by its author, with a tag for every
platform and the repository opened.

### Added

- **Disks Windows cannot read:** HFS, HFS+ and HFSX, APFS, ext2/3/4, Btrfs and XFS, alongside NTFS,
  FAT12/16/32, exFAT, ISO 9660 (Joliet, Rock Ridge) and UDF. Partition maps: GPT, MBR and Apple
  Partition Map. Journals are replayed in memory; nothing is written.
- **Disk images opened without mounting:** DMG (UDIF), sparse images and sparse bundles, Disk Copy
  4.2, VHD and VHDX, VMDK, VDI and raw images.
- **Encrypted volumes:** BitLocker and LUKS1/LUKS2, unlocked with a password or recovery key.
- **Archives as folders:** ZIP, TAR, 7z and RAR.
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

- Foreign filesystems and images are read-only; the writers are not built yet.
- Windowed video can still show a rare repeated picture; it comes from the way GPUI presents frames.
- Windows on Arm and Linux arm64 are not built. macOS packages are built only by the release
  workflow and have not been run by the author.
- Nothing is signed with a paid certificate; see the README for how to open the app on each system.
