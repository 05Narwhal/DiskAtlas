# Disk Atlas

**A fast file explorer that opens the disks your computer can't.**

[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![CI](https://github.com/05Narwhal/DiskAtlas/actions/workflows/ci.yml/badge.svg)](https://github.com/05Narwhal/DiskAtlas/actions/workflows/ci.yml)
[![Status: Beta](https://img.shields.io/badge/Status-Beta-yellow.svg)](#status)

Plug in a Mac drive, an old Linux disk or a camera card, or double-click a disk image, and Disk Atlas
shows what is on it: folders, file sizes, previews, search. It is a native desktop app written in Rust
with [GPUI](https://www.gpui.rs/), and it reads the formats itself instead of relying on drivers.

![Disk Atlas in dark mode](docs/screenshots/main-dark.png)
![Disk Atlas in light mode](docs/screenshots/main-light.png)

## What it does

- **Reads disks Windows can't:** HFS, HFS+ and HFSX, APFS, ext2/3/4, Btrfs, XFS, plus NTFS, FAT, exFAT,
  ISO 9660, UDF and EROFS. Partition maps: GPT, MBR and Apple Partition Map.
- **Puts volume sets together:** Linux RAID and LVM, Windows Dynamic Disks and Storage Spaces, Fusion
  Drives and Btrfs over several disks.
- **Opens disk images** without mounting them: DMG (UDIF), sparse images and sparse bundles, Disk Copy
  4.2, VHD and VHDX, VMDK, VDI, Android sparse images and raw images.
- **Unlocks encrypted volumes** with your password or recovery key: BitLocker and LUKS1/LUKS2.
- **Browses archives** like folders: ZIP, TAR, 7z, RAR, WIM and more, and creates ZIP, 7z and TAR archives,
  split into volumes if you like.
- **Hop:** sends files to another computer on your local network, paired and encrypted (off until you
  switch it on).
- **Quick Look:** select a file and press Space for a preview of images, video and audio (with
  subtitles), PDFs, text and code, Markdown, CSV, Office documents and 3D models.
- **Instant search** across whole drives from a name index built in the background.
- **Folder sizes and a storage bar** that shows what takes up the space.
- **Copies files out** to your computer, with Mac resource forks and metadata kept where it can.
- **iPhone:** browse the phone's storage and photos over USB.

## Formats

| Kind | Formats | Read | Write |
|---|---|---|---|
| Filesystems | HFS, HFS+, HFSX, APFS, NTFS, FAT12/16/32, exFAT, ext2/3/4, XFS, Btrfs, UDF, F2FS, littlefs, Amiga FFS/OFS, SquashFS, cramfs | yes | yes, by Disk Atlas's own writers (SquashFS and cramfs are rebuilt when you apply the changes) |
| Filesystems, read only | ISO 9660 (Joliet, Rock Ridge) | yes | no (burn a UDF disc instead) |
| Filesystems, read only | EROFS | yes | no |
| Volume sets | Linux RAID (0, 1, 4, 5, 6, 10), LVM2, Windows Dynamic Disks | yes | in disk images only: RAID 0, 1 and 10, plain and striped LVM volumes, simple, spanned and striped dynamic volumes |
| Volume sets, read only | Windows Storage Spaces, Fusion Drive, Btrfs over several disks | yes | no |
| ZFS | pools and their disks are listed | files are not read yet | no |
| Optical discs | CD-R/RW, DVD-R/RW/+R/+RW, BD-R/RE | yes | burn on Windows and Linux with a button press; refused on macOS |
| Partition maps | GPT, MBR, Apple Partition Map | yes | not yet |
| Disk images | DMG (UDIF, compressed too), sparse image, sparse bundle, qcow2, fixed VHD, raw | yes | yes |
| Disk images, read only | Disk Copy 4.2, dynamic and differencing VHD, VHDX, VMDK, VDI, Android sparse | yes | not yet |
| Encryption | BitLocker and BitLocker To Go, LUKS1/2, VeraCrypt and TrueCrypt (system volumes too), APFS Encrypted, Mac OS Extended (Journaled, Encrypted) | yes, with your key | yes, through the unlocked volume |
| Archives | ZIP, TAR, 7z, RAR, cpio, ar, CAB, LHA, StuffIt, WIM | yes | no changes inside one; new ZIP, 7z and TAR archives can be made |
| Your own computer's files | whatever your system uses | yes | yes: copy, move, rename, new folder, Recycle Bin, undo |

**APFS writing is experimental:** it has never been checked on a Mac. Keep a backup.

**The write-safety rule.** Disk Atlas reads everything it can and writes wherever a format has a
writer. A format with no writer yet stays read-only, and nothing opens a disk or image for writing
until that format's writer exists and has passed its checks. Even then a write needs an action from
you and a confirmation; it is never silent or automatic. Operations on your own files never touch a
disk or image the app has open. In its own folders the app writes its settings, saved search indexes,
caches, logs and the old bytes of anything a repair changes.

## Download

Releases are on the [releases page](https://github.com/05Narwhal/DiskAtlas/releases/latest). Every
file has a SHA-256 in `SHA256SUMS.txt` next to it; check it if you like.

| Platform | File |
|---|---|
| Windows 10 and 11, 64-bit | `disk-atlas-setup.exe`, or `disk-atlas-<version>-windows-x64-portable.zip` |
| macOS, Apple silicon and Intel | `disk-atlas-<version>-macos-arm64.dmg` or `-macos-x86_64.dmg` |
| Linux x86-64 | `disk-atlas-<version>-x86_64.AppImage`, `disk-atlas_<version>_amd64.deb`, or `disk-atlas-<version>-linux-x86_64.tar.gz` (run `sudo ./install.sh` inside) |

```powershell
Get-FileHash .\disk-atlas-setup.exe -Algorithm SHA256
```

**Nothing is code-signed with a paid certificate**, so each system warns you once:

- **Windows:** SmartScreen says "Windows protected your PC". Click **More info**, then **Run anyway**.
- **macOS:** the app is signed ad hoc, not with a Developer ID. Control-click it, choose **Open**,
  then confirm (or allow it under System Settings, Privacy & Security).

Signing certificates cost more than a free project can carry; the source and the build workflow that
produced each file are both public. The Windows installer needs no internet connection and installs
for your user account unless you choose all users.

Disk Atlas does not check for updates and sends nothing over the internet; only Hop talks to other
computers, on your local network, when you switch it on. Watch the repository's releases
to hear about new versions. Windows on Arm and Linux arm64 are not built yet; you can build them
from source.

## Build from source

You need [Rust](https://rustup.rs/) (stable) and Git.

- **Windows:** Visual Studio Build Tools with the "Desktop development with C++" workload, and
  [CMake](https://cmake.org/) for the bundled libarchive (the RAR reader).
- **Linux:** `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libxcb1-dev`, `libasound2-dev` and
  `pkg-config` (Debian and Ubuntu names), plus CMake.
- **macOS:** Xcode command line tools and CMake.

```bash
git clone https://github.com/05Narwhal/DiskAtlas.git
cd DiskAtlas
cargo run -p disk-atlas --release
```

Video and audio previews use `ffmpeg` and `ffprobe` from your `PATH` (the Windows installer bundles
them). PDF previews use `pdfium.dll` / `libpdfium` placed next to the executable; see
`tools/package-windows.ps1` for the exact builds the installer ships.

Build the Windows installer yourself with:

```powershell
powershell -ExecutionPolicy Bypass -File tools\package-windows.ps1
```

It writes `dist\disk-atlas-setup.exe`.

## The libraries

The format engines are published separately on crates.io, so other projects can use them without the app. They carry one of two licences, chosen per crate (the full table is in [docs/atlas-crates-licences.md](docs/atlas-crates-licences.md)):

- **`MIT OR Apache-2.0`**: the shared traits (`atlas-fs-core`), partition maps, virtual disk and image formats, the encrypted-volume readers and the small filesystem readers. Use them anywhere.
- **`MPL-2.0`**: the large filesystem engines with writers (NTFS, APFS, HFS and HFS+, FAT, exFAT, ext, XFS, Btrfs, F2FS, ISO 9660, UDF, optical drives) and the Apple image formats (DMG, sparse bundles). Use them in any project, closed source included; changes to the MPL files themselves have to be shared.

Releases published before 26.1.1-a keep the licence they were published under.

| Crate | Reads |
|---|---|
| [`atlas-fs-core`](https://crates.io/crates/atlas-fs-core) | the shared `BlockSource` and `FileSystem` traits, the error type |
| [`atlas-hfs`](https://crates.io/crates/atlas-hfs), [`atlas-hfsplus`](https://crates.io/crates/atlas-hfsplus), [`atlas-apfs`](https://crates.io/crates/atlas-apfs) | Apple filesystems (HFS+ includes HFSX) |
| [`atlas-ntfs`](https://crates.io/crates/atlas-ntfs), [`atlas-fat`](https://crates.io/crates/atlas-fat), [`atlas-exfat`](https://crates.io/crates/atlas-exfat) | Windows filesystems |
| [`atlas-ext`](https://crates.io/crates/atlas-ext), [`atlas-btrfs`](https://crates.io/crates/atlas-btrfs), [`atlas-xfs`](https://crates.io/crates/atlas-xfs), [`atlas-f2fs`](https://crates.io/crates/atlas-f2fs), [`atlas-casefold`](https://crates.io/crates/atlas-casefold) | Linux filesystems and the case folding they share |
| [`atlas-squashfs`](https://crates.io/crates/atlas-squashfs), [`atlas-cramfs`](https://crates.io/crates/atlas-cramfs), [`atlas-littlefs`](https://crates.io/crates/atlas-littlefs), [`atlas-affs`](https://crates.io/crates/atlas-affs) | small and embedded filesystems |
| [`atlas-iso9660`](https://crates.io/crates/atlas-iso9660), [`atlas-udf`](https://crates.io/crates/atlas-udf), [`atlas-optical`](https://crates.io/crates/atlas-optical) | optical discs and burners |
| [`atlas-partition`](https://crates.io/crates/atlas-partition) | GPT, MBR, APM |
| [`atlas-dmg`](https://crates.io/crates/atlas-dmg), [`atlas-sparsebundle`](https://crates.io/crates/atlas-sparsebundle), [`atlas-dc42`](https://crates.io/crates/atlas-dc42) | Apple disk images |
| [`atlas-vhd`](https://crates.io/crates/atlas-vhd), [`atlas-vmdk`](https://crates.io/crates/atlas-vmdk), [`atlas-vdi`](https://crates.io/crates/atlas-vdi) | virtual machine disks |
| [`atlas-bitlocker`](https://crates.io/crates/atlas-bitlocker), [`atlas-luks`](https://crates.io/crates/atlas-luks), [`atlas-veracrypt`](https://crates.io/crates/atlas-veracrypt), [`atlas-corestorage`](https://crates.io/crates/atlas-corestorage) | encrypted volumes |
| [`atlas-qcow2`](https://crates.io/crates/atlas-qcow2), [`atlas-archive`](https://crates.io/crates/atlas-archive), [`atlas-picker`](https://crates.io/crates/atlas-picker) | qcow2 images, old archive formats, native file pickers |

Every reader treats the bytes on disk as hostile: lengths, offsets and counts are checked before
use, parsers return errors instead of panicking, and each has fuzz targets.

## Repository layout

| Path | What |
|---|---|
| `crates/app` | `disk-atlas`, the desktop application (GPUI) |
| `crates/lib` | `disk-atlas-lib`, the engine: devices, image detection, search, folder sizes, archives, ext, Mac metadata. No UI dependency |
| `crates/helper` | `disk-atlas-helper`, the small elevated process that opens raw disks for the app |
| `crates/index-service` | the optional Windows service that keeps search indexes current |
| `crates/installer` | the one-file Windows installer |
| `tools/` | packaging scripts for Windows, macOS and Linux, and dependency pins |
| `packaging/linux/` | desktop entry, polkit policy and portal files |
| `crates/libarchive-sys` | the vendored libarchive used for RAR |
| `fuzz/` | cargo-fuzz targets for the engine's parsers |
| `vendor/` | patched copy of `xattr` |

## Status

Beta. It is used daily on Windows by its author, but expect rough edges, and keep backups of
anything you care about. Bug reports with the disk format and what you saw are very welcome.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Security problems: [SECURITY.md](SECURITY.md).

## License

Copyright (C) 2026 Julian A. Loy.

Disk Atlas is free software under the **GNU General Public License v3.0 or later**; see
[LICENSE](LICENSE). The `atlas-*` libraries are `MIT OR Apache-2.0` or `MPL-2.0`, as the section above lists. Bundled programs and their
licences are listed in [THIRD-PARTY.md](THIRD-PARTY.md).
