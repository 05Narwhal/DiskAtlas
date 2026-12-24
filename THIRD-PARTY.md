# Third-party software

Disk Atlas is GPL-3.0-or-later. It ships, or builds in, the following work by others. Every
package puts each licence text next to the app: the `licenses` folder of the Windows install
directory, `Contents/Resources/licenses` in the macOS app, `/usr/share/doc/disk-atlas/licenses` on
Linux.

## Programs shipped beside the app (every platform)

They are unchanged, separate executables or libraries that Disk Atlas starts or loads at run time.
`tools/package-windows.ps1`, `tools/package-linux.sh` and `tools/package-macos.sh` download each
one from the address below and check it against a SHA-256 pinned in `tools/dependencies.ps1` or
`tools/dependencies.sh` before packing it. Disk Atlas also uses an `ffmpeg` and `ffprobe` on the
`PATH` when none is bundled.

| Platform | File | What | Licence | Source |
|---|---|---|---|---|
| Windows | `ffmpeg.exe`, `ffprobe.exe` | FFmpeg 9.1, the gyan.dev "essentials" build: video and audio preview, subtitles, thumbnails | GPL-3.0 (this build enables GPL components) | <https://www.gyan.dev/ffmpeg/builds/>, binaries from <https://github.com/GyanD/codexffmpeg/releases/tag/9.1>, FFmpeg source at <https://ffmpeg.org/download.html> |
| Linux x86-64 | `ffmpeg`, `ffprobe` | FFmpeg 7.0.2, John Van Sickle's static build | GPL-3.0 | <https://johnvansickle.com/ffmpeg/>, source and build script linked from that page, FFmpeg source at <https://ffmpeg.org/download.html> |
| macOS x86-64 | `ffmpeg`, `ffprobe` | FFmpeg 9.1, evermeet.cx static build | GPL-3.0 | <https://evermeet.cx/ffmpeg/>, FFmpeg source at <https://ffmpeg.org/download.html> |
| macOS arm64 | `ffmpeg`, `ffprobe` | FFmpeg 9.1, osxexperts.net static build | GPL-3.0 | <https://www.osxexperts.net/>, FFmpeg source at <https://ffmpeg.org/download.html> |
| Windows | `pdfium.dll` | PDFium (chromium/8165): PDF preview | BSD-3-Clause, with Apache-2.0 parts | <https://github.com/bblanchon/pdfium-binaries>, PDFium source at <https://pdfium.googlesource.com/pdfium/> |
| Linux, macOS | `libpdfium.so`, `libpdfium.dylib` (universal) | the same PDFium release | as above | as above |

## Source code in this repository by others

| Path | What | Licence |
|---|---|---|
| `vendor/libarchive` (built by `crates/libarchive-sys`) | libarchive, the RAR reader | BSD-2-Clause and others; see `vendor/libarchive/COPYING` |
| `vendor/xattr` | extended attributes, patched copy used by GPUI's dependency tree | MIT OR Apache-2.0 |
| `assets/fonts` | Atkinson Hyperlegible Next and Atkinson Hyperlegible Mono, by the Braille Institute | SIL Open Font License 1.1; see `assets/fonts/OFL.txt` and `OFL-Mono.txt` |

## Rust crates

The Rust crates compiled into the binaries are listed, with exact versions, in `Cargo.lock`, and
each one's licence is in its `Cargo.toml` on crates.io. All are compatible with GPL-3.0-or-later
(MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode and similar). The format readers Disk Atlas
publishes itself, the `atlas-*` crates, are `MIT OR Apache-2.0` or `MPL-2.0`, per crate (`docs/atlas-crates-licences.md`).

One of them builds a C library into the app: `aws-lc-sys` compiles AWS-LC, Hop's encryption (ISC, Apache-2.0,
MIT and BSD-3-Clause; <https://github.com/aws/aws-lc>).
