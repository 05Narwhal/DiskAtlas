# Third-party software

Disk Atlas is GPL-3.0-or-later. It ships, or builds in, the following work by others. The Windows
installer puts each licence text in the `licenses` folder of the install directory.

## Programs shipped beside the app (Windows installer)

They are unchanged, separate executables or libraries that Disk Atlas starts or loads at run time.
`tools/package-windows.ps1` downloads each one from the address below and checks it against a
pinned SHA-256 before packing it.

| File | What | Licence | Source |
|---|---|---|---|
| `ffmpeg.exe`, `ffprobe.exe` | FFmpeg 9.1, the gyan.dev "essentials" build: video and audio preview, subtitles, thumbnails | GPL-3.0 (this build enables GPL components) | <https://www.gyan.dev/ffmpeg/builds/>, binaries from <https://github.com/GyanD/codexffmpeg/releases/tag/9.1>, FFmpeg source at <https://ffmpeg.org/download.html> |
| `pdfium.dll` | PDFium (chromium/8165): PDF preview | BSD-3-Clause, with Apache-2.0 parts | <https://github.com/bblanchon/pdfium-binaries>, PDFium source at <https://pdfium.googlesource.com/pdfium/> |

On macOS and Linux nothing is bundled: Disk Atlas uses `ffmpeg`, `ffprobe` and `libpdfium` when
they are installed.

## Source code in this repository by others

| Path | What | Licence |
|---|---|---|
| `vendor/libarchive` (built by `crates/libarchive-sys`) | libarchive, the RAR reader | BSD-2-Clause and others; see `vendor/libarchive/COPYING` |
| `vendor/ext4-view` | ext2/3/4 reader (vendored copy) | MIT OR Apache-2.0 |
| `vendor/xattr` | extended attributes, patched copy used by GPUI's dependency tree | MIT OR Apache-2.0 |
| `assets/fonts` | Atkinson Hyperlegible Next and Atkinson Hyperlegible Mono, by the Braille Institute | SIL Open Font License 1.1; see `assets/fonts/OFL.txt` and `OFL-Mono.txt` |

## Rust crates

The Rust crates compiled into the binaries are listed, with exact versions, in `Cargo.lock`, and
each one's licence is in its `Cargo.toml` on crates.io. All are compatible with GPL-3.0-or-later
(MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode and similar). The format readers Disk Atlas
publishes itself, the `atlas-*` crates, are `MIT OR Apache-2.0`.
