// Disk Atlas - A cross-platform filesystem explorer.
//
// Copyright (C) 2026 Julian A. Loy.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
//
// See the LICENSE file for the full license text.

//! Builds the vendored libarchive (`vendor/libarchive`) as a static library
//! with every optional external library off: RAR and RAR5 need none of them.

use std::path::{Path, PathBuf};

fn main() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/libarchive");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed=build.rs");

    let target = std::env::var("TARGET").unwrap_or_default();
    let msvc = target.contains("msvc");
    let static_crt = std::env::var("CARGO_CFG_TARGET_FEATURE")
        .is_ok_and(|f| f.split(',').any(|x| x == "crt-static"));

    let mut config = cmake::Config::new(&source);
    config
        .define("BUILD_SHARED_LIBS", "OFF")
        .define("ENABLE_TEST", "OFF")
        .define("ENABLE_INSTALL", "OFF")
        .define("ENABLE_COVERAGE", "OFF")
        .define("ENABLE_WERROR", "OFF")
        .define("ENABLE_CLANG_TIDY", "OFF")
        .define("BUILD_TESTING", "OFF")
        // Front-ends are not vendored; the options only keep the cache tidy.
        .define("ENABLE_TAR", "OFF")
        .define("ENABLE_CPIO", "OFF")
        .define("ENABLE_CAT", "OFF")
        .define("ENABLE_UNZIP", "OFF")
        // Every external library off.
        .define("ENABLE_ZLIB", "OFF")
        .define("ENABLE_BZip2", "OFF")
        .define("ENABLE_LZMA", "OFF")
        .define("ENABLE_ZSTD", "OFF")
        .define("ENABLE_LZ4", "OFF")
        .define("ENABLE_LZO", "OFF")
        .define("ENABLE_LIBB2", "OFF")
        .define("ENABLE_OPENSSL", "OFF")
        .define("ENABLE_CNG", "OFF")
        .define("ENABLE_MBEDTLS", "OFF")
        .define("ENABLE_NETTLE", "OFF")
        .define("ENABLE_LIBXML2", "OFF")
        .define("ENABLE_BSDXML", "OFF")
        .define("ENABLE_EXPAT", "OFF")
        .define("ENABLE_WIN32_XMLLITE", "OFF")
        .define("ENABLE_ICONV", "OFF")
        .define("ENABLE_ACL", "OFF")
        .define("ENABLE_XATTR", "OFF")
        .define("ENABLE_PCREPOSIX", "OFF")
        .define("ENABLE_PCRE2POSIX", "OFF")
        .define("ENABLE_LIBGCC", "OFF")
        // No POSIX regex library: only the (unvendored) front-ends use it.
        .define("POSIX_REGEX_LIB", "NONE")
        .build_target("archive_static");
    if msvc {
        // Rust links the release CRT (/MD, or /MT with +crt-static) in every profile.
        config
            .profile("Release")
            .define("MSVC_USE_STATIC_CRT", if static_crt { "ON" } else { "OFF" });
    }
    let dst = config.build();

    // The cmake crate builds into <out>/build; single-config generators put the
    // archive in libarchive/, Visual Studio generators in libarchive/<Config>/.
    let build = dst.join("build").join("libarchive");
    let mut dirs: Vec<PathBuf> = vec![build.clone()];
    for config in ["Release", "RelWithDebInfo", "MinSizeRel", "Debug"] {
        dirs.push(build.join(config));
    }
    for dir in dirs {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
    println!("cargo:rustc-link-lib=static=archive");
    if target.contains("windows") {
        // CryptoAPI random numbers and the registry/locale calls of archive_windows.c.
        println!("cargo:rustc-link-lib=advapi32");
    }
}
