# Disk Atlas

**A fast file explorer that opens the disks your computer can't.**

[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![CI](https://github.com/05Narwhal/DiskAtlas/actions/workflows/ci.yml/badge.svg)](https://github.com/05Narwhal/DiskAtlas/actions/workflows/ci.yml)
[![Status: Alpha](https://img.shields.io/badge/Status-Alpha-yellow.svg)](#status)

Plug in a Mac drive, an old Linux disk or a camera card, or double-click a disk image, and Disk Atlas
shows what is on it: folders, file sizes, previews, search. It is a native desktop app written in Rust
with [GPUI](https://www.gpui.rs/), and it reads the formats itself instead of relying on drivers.

![Disk Atlas in dark mode](docs/screenshots/main-dark.png)

## What it does

- **Reads disks Windows can't:** HFS, HFS+ and HFSX, APFS, ext2/3/4, Btrfs, XFS, plus NTFS, FAT, exFAT,
  ISO 9660 and UDF. Partition maps: GPT, MBR and Apple Partition Map.
- **Opens disk images** without mounting them: DMG (UDIF), sparse images and sparse bundles, Disk Copy
  4.2, VHD and VHDX, VMDK, VDI and raw images.
- **Unlocks encrypted volumes** with your password or recovery key: BitLocker and LUKS1/LUKS2.
- **Browses archives** like folders: ZIP, TAR, 7z and RAR.
- **Quick Look:** select a file and press Space for a preview of images, video and audio (with
  subtitles), PDFs, text and code, Markdown, CSV, Office documents and 3D models.
- **Instant search** across whole drives from a name index built in the background.
- **Folder sizes and a storage bar** that shows what takes up the space.
- **Copies files out** to your computer, with Mac resource forks and metadata kept where it can.
- **iPhone:** browse the phone's storage and photos over USB.

Foreign filesystems are read-only today. Disk Atlas never writes to a disk or image unless that
format has a writer that has passed its checks, and then only when you confirm it.

## Download

Get `disk-atlas-setup.exe` from the [latest release](https://github.com/05Narwhal/DiskAtlas/releases/latest)
and check it against `SHA256SUMS.txt` next to it if you like:

```powershell
Get-FileHash .\disk-atlas-setup.exe -Algorithm SHA256
```

Windows 10 and 11, 64-bit. The installer needs no internet connection and installs for your user
account unless you choose all users.

**The installer is not code-signed**, so Windows SmartScreen will say "Windows protected your PC".
Click **More info**, then **Run anyway**. Signing certificates cost more than a free project can
carry; the source and the build workflow that produced the file are both public.

Disk Atlas does not check for updates and sends nothing anywhere. Watch the repository's releases
to hear about new versions.

macOS and Linux builds are compiled by CI but not released yet; you can build them from source.

## Build from source

You need [Rust](https://rustup.rs/) (stable) and Git.

- **Windows:** Visual Studio Build Tools with the "Desktop development with C++" workload, and
  [CMake](https://cmake.org/) for the bundled libarchive (the RAR reader).
- **Linux:** `libxkbcommon-dev`, `libxkbcommon-x11-dev` and `libxcb1-dev` (Debian and Ubuntu names),
  plus CMake.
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

The format readers are published separately on crates.io under `MIT OR Apache-2.0`, so other
projects can use them without the app:

| Crate | Reads |
|---|---|
| [`atlas-fs-core`](https://crates.io/crates/atlas-fs-core) | the shared `BlockSource` and `FileSystem` traits, the error type |
| [`atlas-hfs`](https://crates.io/crates/atlas-hfs), [`atlas-hfsplus`](https://crates.io/crates/atlas-hfsplus), [`atlas-apfs`](https://crates.io/crates/atlas-apfs) | Apple filesystems (HFS+ includes HFSX) |
| [`atlas-ntfs`](https://crates.io/crates/atlas-ntfs), [`atlas-fat`](https://crates.io/crates/atlas-fat), [`atlas-exfat`](https://crates.io/crates/atlas-exfat) | Windows filesystems |
| [`atlas-btrfs`](https://crates.io/crates/atlas-btrfs), [`atlas-xfs`](https://crates.io/crates/atlas-xfs) | Linux filesystems |
| [`atlas-iso9660`](https://crates.io/crates/atlas-iso9660), [`atlas-udf`](https://crates.io/crates/atlas-udf) | optical discs |
| [`atlas-partition`](https://crates.io/crates/atlas-partition) | GPT, MBR, APM |
| [`atlas-dmg`](https://crates.io/crates/atlas-dmg), [`atlas-sparsebundle`](https://crates.io/crates/atlas-sparsebundle), [`atlas-dc42`](https://crates.io/crates/atlas-dc42) | Apple disk images |
| [`atlas-vhd`](https://crates.io/crates/atlas-vhd), [`atlas-vmdk`](https://crates.io/crates/atlas-vmdk), [`atlas-vdi`](https://crates.io/crates/atlas-vdi) | virtual machine disks |
| [`atlas-bitlocker`](https://crates.io/crates/atlas-bitlocker), [`atlas-luks`](https://crates.io/crates/atlas-luks) | encrypted volumes |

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
| `crates/libarchive-sys` | the vendored libarchive used for RAR |
| `fuzz/` | cargo-fuzz targets for the engine's parsers |
| `vendor/` | patched copies of `ext4-view` and `xattr` |

## Status

Alpha. It is used daily on Windows by its author, but expect rough edges, and keep backups of
anything you care about. Bug reports with the disk format and what you saw are very welcome.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Security problems: [SECURITY.md](SECURITY.md).

## License

Copyright (C) 2026 Julian A. Loy.

Disk Atlas is free software under the **GNU General Public License v3.0 or later**; see
[LICENSE](LICENSE). The `atlas-*` libraries are `MIT OR Apache-2.0`. Bundled programs and their
licences are listed in [THIRD-PARTY.md](THIRD-PARTY.md).
