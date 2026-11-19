# libarchive in Disk Atlas

- Version: 3.8.11 (the latest release on 2026-11-19)
- Source: https://github.com/libarchive/libarchive/releases/download/v3.8.11/libarchive-3.8.11.tar.gz
- sha256 of the tarball: `900fe9fc7237c2b04f090f3c3648de8fe597525771f5035016537ce2d667d12b`
  (downloaded over HTTPS from the release assets; the detached .asc signature was not checked, no key on hand)
- Licence: BSD-2-Clause (`COPYING`; some files carry other BSD-style notices, all compatible with GPL-3.0-or-later)
- Use: RAR 4 and RAR 5 reading only, through `crates/libarchive-sys` (built with the `cmake` crate, static,
  every external library off). Nothing else of libarchive is used by Disk Atlas.

## Kept

`CMakeLists.txt`, `COPYING`, `README.md`, `build/cmake/` (the CMake modules and `config.h.in`),
`build/pkgconfig/` (the CMake build configures `libarchive.pc` unconditionally), `build/version`,
and `libarchive/` (all library sources, headers and the man pages the CMake file lists).

## Removed

`libarchive/test/`, `test_utils/`, `tar/`, `cpio/`, `cat/`, `unzip/`, `libarchive_fe/`, `contrib/`, `doc/`,
`examples/`, the autotools files (`configure`, `Makefile.*`, `aclocal.m4`, ...), `NEWS`, `INSTALL`.

## Patched

Only the CMake files, so that the missing directories are not required:

- `CMakeLists.txt`: the four `add_subdirectory(cat|tar|cpio|unzip)` lines at the end are commented out.
- `libarchive/CMakeLists.txt`: the final `add_subdirectory(test)` is commented out.

No C source is changed. `crates/libarchive-sys/build.rs` passes `ENABLE_TEST=OFF`, `ENABLE_INSTALL=OFF`,
`BUILD_SHARED_LIBS=OFF`, all `ENABLE_<library>=OFF` and `POSIX_REGEX_LIB=NONE` (the regex check otherwise
demands libgcc/PCRE for the front-ends we do not build), and builds only the `archive_static` target.

## Updating

Replace the files from a new release tarball, redo the two CMake edits above, update this file, and run
`cargo test -p disk-atlas-lib archive`. The test fixtures for the RAR reader are libarchive's own
`test_read_format_rar*.rar.uu` files, decoded into `crates/lib/src/archive/fixtures/rar/`.
