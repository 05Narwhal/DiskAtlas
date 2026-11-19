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

//! Raw bindings to the vendored libarchive (3.8.x), only the calls the RAR
//! reader of `disk-atlas-lib` makes. Hand-written against
//! `vendor/libarchive/libarchive/archive.h` and `archive_entry.h`; the library is
//! built with RAR and RAR5 support and nothing else (no compression libraries,
//! no crypto).
//!
//! Everything here is `unsafe` to call; the safe wrapper lives in
//! `disk-atlas-lib` (`archive/rar.rs`).

#![allow(unsafe_code, non_camel_case_types)]

use std::ffi::{c_char, c_int, c_long, c_void};

/// Opaque `struct archive`.
#[repr(C)]
pub struct archive {
    _private: [u8; 0],
}

/// Opaque `struct archive_entry`.
#[repr(C)]
pub struct archive_entry {
    _private: [u8; 0],
}

/// `la_int64_t`: `__int64` on Windows, `int64_t` elsewhere.
pub type la_int64_t = i64;

/// `la_ssize_t`: `ssize_t`, which is `__int64` on 64-bit Windows and `long` on
/// 32-bit Windows (both the width of `isize`).
pub type la_ssize_t = isize;

/// `__LA_MODE_T`: `unsigned short` on Windows (libarchive 3.x), `mode_t` elsewhere
/// (16 bits on the BSDs and macOS, 32 bits on Linux).
#[cfg(any(windows, target_vendor = "apple", target_os = "freebsd"))]
pub type la_mode_t = u16;
/// See above.
#[cfg(not(any(windows, target_vendor = "apple", target_os = "freebsd")))]
pub type la_mode_t = u32;

/// `time_t`: 64-bit on Windows, `long` elsewhere.
#[cfg(windows)]
pub type time_t = i64;
/// See above.
#[cfg(not(windows))]
pub type time_t = c_long;

/// `wchar_t`: 16 bits on Windows, 32 bits elsewhere.
#[cfg(windows)]
pub type wchar_t = u16;
/// See above.
#[cfg(not(windows))]
pub type wchar_t = u32;

pub const ARCHIVE_EOF: c_int = 1;
pub const ARCHIVE_OK: c_int = 0;
pub const ARCHIVE_RETRY: c_int = -10;
pub const ARCHIVE_WARN: c_int = -20;
pub const ARCHIVE_FAILED: c_int = -25;
pub const ARCHIVE_FATAL: c_int = -30;

/// `archive_read_has_encrypted_entries`: some entry is encrypted.
pub const ARCHIVE_READ_FORMAT_ENCRYPTION_UNSUPPORTED: c_int = -2;
pub const ARCHIVE_READ_FORMAT_ENCRYPTION_DONT_KNOW: c_int = -1;

pub const AE_IFMT: la_mode_t = 0o170_000;
pub const AE_IFREG: la_mode_t = 0o100_000;
pub const AE_IFLNK: la_mode_t = 0o120_000;
pub const AE_IFDIR: la_mode_t = 0o040_000;

/// `archive_read_callback`: hands libarchive the next block.
pub type archive_read_callback =
    unsafe extern "C" fn(*mut archive, *mut c_void, *mut *const c_void) -> la_ssize_t;
/// `archive_skip_callback`.
pub type archive_skip_callback =
    unsafe extern "C" fn(*mut archive, *mut c_void, la_int64_t) -> la_int64_t;
/// `archive_open_callback` and `archive_close_callback`.
pub type archive_open_callback = unsafe extern "C" fn(*mut archive, *mut c_void) -> c_int;
/// See above.
pub type archive_close_callback = unsafe extern "C" fn(*mut archive, *mut c_void) -> c_int;

// SAFETY: the declarations match libarchive 3.8.11's archive.h and archive_entry.h
// (checked by hand, see DISK_ATLAS.md in vendor/libarchive).
unsafe extern "C" {
    pub fn archive_read_new() -> *mut archive;
    pub fn archive_read_support_format_rar(a: *mut archive) -> c_int;
    pub fn archive_read_support_format_rar5(a: *mut archive) -> c_int;
    pub fn archive_read_open2(
        a: *mut archive,
        client_data: *mut c_void,
        open: Option<archive_open_callback>,
        read: Option<archive_read_callback>,
        skip: Option<archive_skip_callback>,
        close: Option<archive_close_callback>,
    ) -> c_int;
    pub fn archive_read_next_header(a: *mut archive, entry: *mut *mut archive_entry) -> c_int;
    pub fn archive_read_data(a: *mut archive, buf: *mut c_void, len: usize) -> la_ssize_t;
    pub fn archive_read_data_skip(a: *mut archive) -> c_int;
    pub fn archive_read_has_encrypted_entries(a: *mut archive) -> c_int;
    pub fn archive_read_free(a: *mut archive) -> c_int;
    pub fn archive_error_string(a: *mut archive) -> *const c_char;

    pub fn archive_entry_pathname_utf8(e: *mut archive_entry) -> *const c_char;
    pub fn archive_entry_pathname_w(e: *mut archive_entry) -> *const wchar_t;
    pub fn archive_entry_size(e: *mut archive_entry) -> la_int64_t;
    pub fn archive_entry_size_is_set(e: *mut archive_entry) -> c_int;
    pub fn archive_entry_filetype(e: *mut archive_entry) -> la_mode_t;
    pub fn archive_entry_mtime(e: *mut archive_entry) -> time_t;
    pub fn archive_entry_mtime_nsec(e: *mut archive_entry) -> c_long;
    pub fn archive_entry_mtime_is_set(e: *mut archive_entry) -> c_int;
    pub fn archive_entry_symlink_utf8(e: *mut archive_entry) -> *const c_char;
    pub fn archive_entry_is_encrypted(e: *mut archive_entry) -> c_int;
}
