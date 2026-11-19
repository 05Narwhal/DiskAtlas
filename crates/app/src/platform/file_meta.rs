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

//! Tags, star rating and comment as the operating system stores them on a file (`x2` 3.8, unit
//! S8): Windows through the shell property store, Linux (Dolphin, Baloo) and macOS (Finder)
//! through extended attributes. [`read`] and [`write`] block; call them from a background
//! executor thread only.
//!
//! What a file carries is hostile input (a property store of any handler, an xattr of any
//! program), so every value is capped and cleaned on the way in and out: see [`MAX_COMMENT`],
//! [`MAX_TAGS`], [`MAX_TAG_BYTES`] and [`MAX_RAW`]. Every mapping between the app's values and
//! the stored form is a plain function, tested on every platform.
//!
//! The Windows half is the only one that is compiled and run on Windows; the Unix half (xattrs)
//! is thin glue around the same pure functions and could not be built on the machine it was
//! written on.

#![allow(
    dead_code,
    reason = "the Linux and macOS mappings are built everywhere for the tests"
)]

use std::io;
use std::path::Path;
use std::time::SystemTime;

use disk_atlas_lib::mac::bplist;
use disk_atlas_lib::mac::xattr as mac_xattr;

/// Longest comment, in bytes of UTF-8. A longer one is cut on a character boundary, on write
/// and on read.
pub const MAX_COMMENT: usize = 2048;
/// Most tags read or written.
pub const MAX_TAGS: usize = 64;
/// Longest tag name, in bytes of UTF-8.
pub const MAX_TAG_BYTES: usize = 255;
/// Largest raw attribute value read (the same cap as the HFS+ attribute reader).
pub const MAX_RAW: usize = mac_xattr::MAX_XATTR;

/// One tag. `colour` is the Finder colour index 1 to 7 and exists on macOS only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTag {
    pub name: String,
    pub colour: Option<u8>,
}

/// What a file stores. Empty values mean "nothing stored" on read and "clear it" on write.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExternalMeta {
    pub tags: Vec<ExternalTag>,
    /// 1 to 5 stars; `None` for unset.
    pub rating: Option<u8>,
    pub comment: Option<String>,
}

impl ExternalMeta {
    /// True when nothing is set.
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.rating.is_none() && self.comment.is_none()
    }
}

/// What a write did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    /// Stored. `mtime` is the file's modified time after the write, for the conflict rule.
    Written { mtime: Option<SystemTime> },
    /// This kind of file (or folder, or filesystem) cannot carry the values.
    Unsupported,
}

/// What the file stores, or `None` when nothing is stored or the file cannot be read.
pub fn read(path: &Path) -> Option<ExternalMeta> {
    let meta = imp::read(path)?;
    (!meta.is_empty()).then_some(meta)
}

/// Stores `meta` on the file, replacing what is there: empty values clear. Errors are real
/// failures (access denied, file gone, file in use); a file that cannot carry the values is
/// [`WriteOutcome::Unsupported`].
pub fn write(path: &Path, meta: &ExternalMeta) -> io::Result<WriteOutcome> {
    imp::write(path, meta)
}

// ---------------------------------------------------------------------------------------------
// Pure mappings
// ---------------------------------------------------------------------------------------------

/// A rating as stored in the app: 0 and `None` are unset, above 5 is 5.
pub fn clean_rating(rating: Option<u8>) -> Option<u8> {
    rating.filter(|&r| r > 0).map(|r| r.min(5))
}

/// A comment made storable: control characters other than newline and tab dropped, cut to
/// [`MAX_COMMENT`] bytes on a character boundary, `None` when nothing is left.
pub fn clean_comment(text: &str) -> Option<String> {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() && c != '\n' && c != '\t' {
            continue;
        }
        if out.len() + c.len_utf8() > MAX_COMMENT {
            break;
        }
        out.push(c);
    }
    (!out.is_empty()).then_some(out)
}

/// A tag name made storable: control characters dropped, trimmed, cut to [`MAX_TAG_BYTES`].
fn clean_tag_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MAX_TAG_BYTES {
            break;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

/// Tags made storable: names cleaned, empty ones dropped, case-insensitive duplicates dropped
/// (the first stays), colours outside 1 to 7 dropped, at most [`MAX_TAGS`].
pub fn clean_tags(tags: &[ExternalTag]) -> Vec<ExternalTag> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for tag in tags {
        if out.len() >= MAX_TAGS {
            break;
        }
        let name = clean_tag_name(&tag.name);
        if name.is_empty() {
            continue;
        }
        let folded = name.to_lowercase();
        if seen.contains(&folded) {
            continue;
        }
        seen.push(folded);
        out.push(ExternalTag {
            name,
            colour: tag.colour.filter(|c| (1..=7).contains(c)),
        });
    }
    out
}

/// Windows `System.Rating` for `stars`: 1, 25, 50, 75, 99; `None` means clear the property.
pub fn windows_rating_write(stars: Option<u8>) -> Option<u32> {
    match clean_rating(stars)? {
        1 => Some(1),
        2 => Some(25),
        3 => Some(50),
        4 => Some(75),
        _ => Some(99),
    }
}

/// Stars for a stored `System.Rating`, with Windows' own buckets.
pub fn windows_rating_read(value: u32) -> Option<u8> {
    match value {
        0 => None,
        1..=12 => Some(1),
        13..=37 => Some(2),
        38..=62 => Some(3),
        63..=87 => Some(4),
        _ => Some(5),
    }
}

/// Baloo's `user.baloo.rating` text for `stars`: "2" to "10"; `None` means remove it.
pub fn baloo_rating_write(stars: Option<u8>) -> Option<String> {
    clean_rating(stars).map(|s| (u32::from(s) * 2).to_string())
}

/// Stars for a stored Baloo rating: (n + 1) / 2 of the number clamped to 0 to 10. Anything that
/// is not a number is `None`.
pub fn baloo_rating_read(raw: &[u8]) -> Option<u8> {
    if raw.len() > 16 {
        return None;
    }
    let n: u32 = std::str::from_utf8(raw).ok()?.trim().parse().ok()?;
    let stars = u8::try_from(n.min(10).div_ceil(2)).ok()?;
    clean_rating(Some(stars))
}

/// The tags in a `user.xdg.tags` value: comma-separated names.
pub fn xdg_tags_split(raw: &[u8]) -> Vec<ExternalTag> {
    if raw.len() > MAX_RAW {
        return Vec::new();
    }
    let tags: Vec<ExternalTag> = String::from_utf8_lossy(raw)
        .split(',')
        .map(|name| ExternalTag {
            name: name.to_owned(),
            colour: None,
        })
        .collect();
    clean_tags(&tags)
}

/// The `user.xdg.tags` value for `tags`: names joined by commas. A comma inside a name is not
/// written (it is removed), names are trimmed, empties and case-insensitive duplicates dropped.
pub fn xdg_tags_join(tags: &[ExternalTag]) -> String {
    let stripped: Vec<ExternalTag> = tags
        .iter()
        .map(|t| ExternalTag {
            name: t.name.replace(',', ""),
            colour: None,
        })
        .collect();
    clean_tags(&stripped)
        .iter()
        .map(|t| t.name.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// The tags in a Finder `_kMDItemUserTags` value (a binary property list). Garbage is no tags.
pub fn finder_tags_decode(raw: &[u8]) -> Vec<ExternalTag> {
    if raw.len() > MAX_RAW {
        return Vec::new();
    }
    let Ok(tags) = mac_xattr::user_tags(raw) else {
        return Vec::new();
    };
    let tags: Vec<ExternalTag> = tags
        .into_iter()
        .map(|t| ExternalTag {
            name: t.name,
            colour: (t.colour != 0).then_some(t.colour),
        })
        .collect();
    clean_tags(&tags)
}

/// The Finder `_kMDItemUserTags` value for `tags`: "Name\n<colour>", no suffix without a colour.
pub fn finder_tags_encode(tags: &[ExternalTag]) -> Vec<u8> {
    let items: Vec<String> = clean_tags(tags)
        .iter()
        .map(|t| match t.colour {
            Some(c) => format!("{}\n{c}", t.name),
            None => t.name.clone(),
        })
        .collect();
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    bplist::encode_strings(&refs)
}

/// The comment in a `kMDItemFinderComment` value (a property list string).
pub fn finder_comment_decode(raw: &[u8]) -> Option<String> {
    if raw.len() > MAX_RAW {
        return None;
    }
    let text = mac_xattr::finder_comment(raw).ok().flatten()?;
    clean_comment(&text)
}

/// The `kMDItemFinderComment` value for `comment`.
pub fn finder_comment_encode(comment: &str) -> Vec<u8> {
    bplist::encode_string(&clean_comment(comment).unwrap_or_default())
}

/// A plain-text comment attribute (`user.xdg.comment`).
pub fn plain_comment_decode(raw: &[u8]) -> Option<String> {
    if raw.len() > MAX_RAW {
        return None;
    }
    clean_comment(&String::from_utf8_lossy(raw))
}

/// How an xattr call's error number reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Errno {
    /// The attribute is not there.
    Missing,
    /// This file or filesystem cannot hold it.
    Unsupported,
    Other,
}

/// Classifies an errno of `getxattr`/`setxattr`/`removexattr`: ENODATA (Linux) or ENOATTR (macOS)
/// is "not there"; ENOTSUP, EOPNOTSUPP and EPERM mean the file cannot carry it. The numbers are
/// those of Linux and of macOS, which differ.
pub fn classify_errno(raw: Option<i32>, macos: bool) -> Errno {
    let Some(raw) = raw else { return Errno::Other };
    let (missing, unsupported): (i32, &[i32]) = if macos {
        (93, &[45, 102, 1])
    } else {
        (61, &[95, 1])
    };
    if raw == missing {
        Errno::Missing
    } else if unsupported.contains(&raw) {
        Errno::Unsupported
    } else {
        Errno::Other
    }
}

/// Whether failing to open a property store for writing is a real error (access denied, not
/// found, sharing violation, as HRESULT codes) rather than "this kind of file cannot".
pub fn windows_open_failure_is_error(hresult: i32) -> bool {
    // E_ACCESSDENIED, and HRESULT_FROM_WIN32 of ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    matches!(
        hresult as u32,
        0x8007_0005 | 0x8007_0002 | 0x8007_0003 | 0x8007_0020 | 0x8007_0021
    )
}

fn mtime_of(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

// ---------------------------------------------------------------------------------------------
// Windows: the shell property store
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use super::*;

    use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::System::Com::StructuredStorage::{
        InitPropVariantFromStringVector, PROPVARIANT, PropVariantGetElementCount,
        PropVariantGetStringElem, PropVariantToStringAlloc, PropVariantToUInt32,
    };
    use windows::Win32::System::Com::{
        COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemAlloc, CoTaskMemFree, CoUninitialize,
        IBindCtx,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        GETPROPERTYSTOREFLAGS, GPS_DEFAULT, GPS_READWRITE, IPropertyStore,
        IPropertyStoreCapabilities, SHGetPropertyStoreFromParsingName,
    };
    use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR};

    /// `System.Keywords`: a string vector.
    const PKEY_KEYWORDS: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
        pid: 5,
    };
    /// `System.Comment`: a string.
    const PKEY_COMMENT: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
        pid: 6,
    };
    /// `System.Rating`: a UI4.
    const PKEY_RATING: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x64440492_4c8b_11d1_8b70_080036b11a03),
        pid: 9,
    };

    /// Longest string read from a store, in UTF-16 units (a comment is 2 KiB of UTF-8 at most).
    const MAX_UNITS: usize = 8192;

    /// COM on this thread for the guard's life. Uninitialises only when this call initialised.
    struct ComGuard(bool);

    impl ComGuard {
        fn new() -> io::Result<Self> {
            // SAFETY: plain call with no pointers; the pairing `CoUninitialize` is in `Drop`
            // and runs only when this call returned S_OK or S_FALSE.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self(true))
            } else if hr == RPC_E_CHANGED_MODE {
                // The thread already has COM in another mode: use it as is, leave it alone.
                Ok(Self(false))
            } else {
                Err(io::Error::other(format!("COM could not start: {hr:?}")))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful `CoInitializeEx` in `new`, on the same thread
                // (the guard is a local of `read` or `write` and never moves).
                unsafe { CoUninitialize() };
            }
        }
    }

    fn open(path: &Path, flags: GETPROPERTYSTOREFLAGS) -> windows::core::Result<IPropertyStore> {
        let name = HSTRING::from(path.as_os_str());
        // SAFETY: `name` is a live NUL-terminated wide string for the call; no bind context.
        unsafe { SHGetPropertyStoreFromParsingName(&name, None::<&IBindCtx>, flags) }
    }

    /// Reads and frees a string COM allocated. At most [`MAX_UNITS`] units are read, so an
    /// unterminated string cannot run past its block.
    fn take_pwstr(p: PWSTR) -> Option<String> {
        if p.is_null() {
            return None;
        }
        let mut len = 0usize;
        // SAFETY: `p` points to a NUL-terminated UTF-16 string from COM. The loop stops at the
        // NUL or after MAX_UNITS units, and each unit it reads comes before the NUL, so it is
        // inside the block. The slice covers only those `len` units.
        let text = unsafe {
            while len < MAX_UNITS && *p.0.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
        };
        // SAFETY: the block was allocated by COM for us and is freed exactly once, here.
        unsafe { CoTaskMemFree(Some(p.0 as *const core::ffi::c_void)) };
        Some(text)
    }

    pub fn read(path: &Path) -> Option<ExternalMeta> {
        let _com = ComGuard::new().ok()?;
        let store = open(path, GPS_DEFAULT).ok()?;
        let mut meta = ExternalMeta::default();

        // SAFETY: COM calls on this thread with a live store and a live key; the returned
        // PROPVARIANTs are owned values whose `Drop` runs `PropVariantClear` once.
        unsafe {
            if let Ok(pv) = store.GetValue(&PKEY_RATING)
                && !pv.is_empty()
                && let Ok(n) = PropVariantToUInt32(&pv)
            {
                meta.rating = windows_rating_read(n);
            }
            if let Ok(pv) = store.GetValue(&PKEY_COMMENT)
                && !pv.is_empty()
                && let Ok(p) = PropVariantToStringAlloc(&pv)
            {
                meta.comment = take_pwstr(p).and_then(|t| clean_comment(&t));
            }
            if let Ok(pv) = store.GetValue(&PKEY_KEYWORDS)
                && !pv.is_empty()
            {
                // A vector of strings, or a single string: both answer to the element calls.
                let count = PropVariantGetElementCount(&pv).min(MAX_TAGS as u32);
                let mut tags = Vec::new();
                for i in 0..count {
                    if let Ok(p) = PropVariantGetStringElem(&pv, i)
                        && let Some(name) = take_pwstr(p)
                    {
                        tags.push(ExternalTag { name, colour: None });
                    }
                }
                meta.tags = clean_tags(&tags);
            }
        }
        Some(meta)
    }

    /// A PROPVARIANT holding `text` as VT_LPWSTR.
    fn string_variant(text: &str) -> io::Result<PROPVARIANT> {
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = units
            .len()
            .checked_mul(2)
            .ok_or_else(|| io::Error::other("comment too long"))?;
        // SAFETY: `CoTaskMemAlloc` returns `bytes` writable bytes or null (checked). The copy is
        // `units.len()` u16 values into that block, exactly `bytes` long, not overlapping
        // `units`. The block is then owned by the PROPVARIANT, whose `Drop` calls
        // `PropVariantClear`, which frees a VT_LPWSTR with `CoTaskMemFree`: freed exactly once.
        unsafe {
            let block = CoTaskMemAlloc(bytes).cast::<u16>();
            if block.is_null() {
                return Err(io::Error::from(io::ErrorKind::OutOfMemory));
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), block, units.len());
            let mut variant = PROPVARIANT::default();
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_LPWSTR;
            inner.Anonymous.pwszVal = PWSTR(block);
            Ok(variant)
        }
    }

    fn io_error(e: &windows::core::Error) -> io::Error {
        let code = e.code().0;
        // HRESULT_FROM_WIN32 codes carry the Win32 error in the low word.
        if (code as u32) >> 16 == 0x8007 {
            io::Error::from_raw_os_error(code & 0xFFFF)
        } else {
            io::Error::other(e.to_string())
        }
    }

    pub fn write(path: &Path, meta: &ExternalMeta) -> io::Result<WriteOutcome> {
        // Folders have no handler that takes these properties.
        if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
            return Ok(WriteOutcome::Unsupported);
        }
        let _com = ComGuard::new()?;
        let store = match open(path, GPS_READWRITE) {
            Ok(store) => store,
            Err(e) if windows_open_failure_is_error(e.code().0) => return Err(io_error(&e)),
            Err(_) => return Ok(WriteOutcome::Unsupported),
        };
        let keys = [PKEY_KEYWORDS, PKEY_RATING, PKEY_COMMENT];
        if let Ok(caps) = store.cast::<IPropertyStoreCapabilities>() {
            for key in &keys {
                // SAFETY: COM call on this thread; `key` is a live PROPERTYKEY. S_OK means
                // writable, S_FALSE (or an error) means not.
                let hr = unsafe { caps.IsPropertyWritable(key) };
                if hr != S_OK {
                    return Ok(WriteOutcome::Unsupported);
                }
            }
        }

        let tags = clean_tags(&meta.tags);
        let names: Vec<HSTRING> = tags
            .iter()
            .map(|t| HSTRING::from(t.name.as_str()))
            .collect();
        let pointers: Vec<PCWSTR> = names.iter().map(|n| PCWSTR(n.as_ptr())).collect();
        let keywords = if pointers.is_empty() {
            PROPVARIANT::default()
        } else {
            // SAFETY: `pointers` are live NUL-terminated strings (owned by `names`, alive until
            // the end of the function); the call copies them into a variant that owns its copy.
            unsafe { InitPropVariantFromStringVector(Some(&pointers)) }.map_err(|e| io_error(&e))?
        };
        let rating =
            windows_rating_write(meta.rating).map_or_else(PROPVARIANT::default, PROPVARIANT::from);
        let comment = match meta.comment.as_deref().and_then(clean_comment) {
            Some(text) => string_variant(&text)?,
            None => PROPVARIANT::default(),
        };

        // SAFETY: COM calls on this thread with a live store, live keys and live variants; each
        // variant frees itself when dropped at the end of the function.
        let result = unsafe {
            store
                .SetValue(&PKEY_KEYWORDS, &keywords)
                .and_then(|()| store.SetValue(&PKEY_RATING, &rating))
                .and_then(|()| store.SetValue(&PKEY_COMMENT, &comment))
                .and_then(|()| store.Commit())
        };
        match result {
            Ok(()) => {
                drop(store);
                Ok(WriteOutcome::Written {
                    mtime: mtime_of(path),
                })
            }
            Err(e) if windows_open_failure_is_error(e.code().0) => Err(io_error(&e)),
            Err(_) => Ok(WriteOutcome::Unsupported),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Unix: extended attributes
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
mod imp {
    use super::*;

    const MACOS: bool = cfg!(target_os = "macos");

    const XDG_TAGS: &str = "user.xdg.tags";
    const BALOO_RATING: &str = "user.baloo.rating";
    const XDG_COMMENT: &str = "user.xdg.comment";
    const FINDER_TAGS: &str = "com.apple.metadata:_kMDItemUserTags";
    const FINDER_COMMENT: &str = "com.apple.metadata:kMDItemFinderComment";

    /// The value of an attribute; `None` when absent, unreadable or past [`MAX_RAW`].
    fn get(path: &Path, name: &str) -> Option<Vec<u8>> {
        match xattr::get(path, name) {
            Ok(Some(value)) if value.len() <= MAX_RAW => Some(value),
            _ => None,
        }
    }

    /// Sets (`Some`) or removes (`None`) an attribute. `Ok(false)` when the file cannot carry
    /// it. Removing an absent attribute is fine.
    fn put(path: &Path, name: &str, value: Option<&[u8]>) -> io::Result<bool> {
        let result = match value {
            Some(bytes) => xattr::set(path, name, bytes),
            None => xattr::remove(path, name),
        };
        match result {
            Ok(()) => Ok(true),
            Err(e) => match classify_errno(e.raw_os_error(), MACOS) {
                Errno::Missing if value.is_none() => Ok(true),
                Errno::Unsupported => Ok(false),
                _ => Err(e),
            },
        }
    }

    pub fn read(path: &Path) -> Option<ExternalMeta> {
        let mut meta = ExternalMeta::default();
        if MACOS {
            if let Some(raw) = get(path, FINDER_TAGS) {
                meta.tags = finder_tags_decode(&raw);
            }
            if let Some(raw) = get(path, FINDER_COMMENT) {
                meta.comment = finder_comment_decode(&raw);
            }
        } else {
            if let Some(raw) = get(path, XDG_TAGS) {
                meta.tags = xdg_tags_split(&raw);
            }
            if let Some(raw) = get(path, BALOO_RATING) {
                meta.rating = baloo_rating_read(&raw);
            }
            if let Some(raw) = get(path, XDG_COMMENT) {
                meta.comment = plain_comment_decode(&raw);
            }
        }
        Some(meta)
    }

    pub fn write(path: &Path, meta: &ExternalMeta) -> io::Result<WriteOutcome> {
        let tags = clean_tags(&meta.tags);
        let comment = meta.comment.as_deref().and_then(clean_comment);
        let mut supported = true;
        if MACOS {
            let tag_bytes = (!tags.is_empty()).then(|| finder_tags_encode(&tags));
            supported &= put(path, FINDER_TAGS, tag_bytes.as_deref())?;
            let comment_bytes = comment.as_deref().map(finder_comment_encode);
            supported &= supported && put(path, FINDER_COMMENT, comment_bytes.as_deref())?;
            // Finder has no rating: `meta.rating` stays app-only here.
        } else {
            let joined = xdg_tags_join(&tags);
            let tag_bytes = (!joined.is_empty()).then_some(joined);
            supported &= put(path, XDG_TAGS, tag_bytes.as_deref().map(str::as_bytes))?;
            let rating = baloo_rating_write(meta.rating);
            supported &=
                supported && put(path, BALOO_RATING, rating.as_deref().map(str::as_bytes))?;
            supported &=
                supported && put(path, XDG_COMMENT, comment.as_deref().map(str::as_bytes))?;
        }
        if supported {
            Ok(WriteOutcome::Written {
                mtime: mtime_of(path),
            })
        } else {
            Ok(WriteOutcome::Unsupported)
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;

    pub fn read(_path: &Path) -> Option<ExternalMeta> {
        None
    }

    pub fn write(_path: &Path, _meta: &ExternalMeta) -> io::Result<WriteOutcome> {
        Ok(WriteOutcome::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, colour: Option<u8>) -> ExternalTag {
        ExternalTag {
            name: name.into(),
            colour,
        }
    }

    #[test]
    fn windows_rating_maps_and_buckets() {
        let written: Vec<_> = (0..=6).map(|s| windows_rating_write(Some(s))).collect();
        assert_eq!(
            written,
            [
                None,
                Some(1),
                Some(25),
                Some(50),
                Some(75),
                Some(99),
                Some(99)
            ]
        );
        assert_eq!(windows_rating_write(None), None);
        let buckets = [
            (0, None),
            (1, Some(1)),
            (12, Some(1)),
            (13, Some(2)),
            (37, Some(2)),
            (38, Some(3)),
            (62, Some(3)),
            (63, Some(4)),
            (87, Some(4)),
            (88, Some(5)),
            (99, Some(5)),
            (100, Some(5)),
            (u32::MAX, Some(5)),
        ];
        for (n, stars) in buckets {
            assert_eq!(windows_rating_read(n), stars, "{n}");
        }
        for s in 1..=5 {
            let n = windows_rating_write(Some(s)).unwrap();
            assert_eq!(windows_rating_read(n), Some(s));
        }
    }

    #[test]
    fn baloo_rating_maps_and_survives_garbage() {
        assert_eq!(baloo_rating_write(Some(4)).as_deref(), Some("8"));
        assert_eq!(baloo_rating_write(Some(9)).as_deref(), Some("10"));
        assert_eq!(baloo_rating_write(Some(0)), None);
        assert_eq!(baloo_rating_write(None), None);
        for (raw, stars) in [
            ("0", None),
            ("1", Some(1)),
            ("2", Some(1)),
            ("3", Some(2)),
            ("8", Some(4)),
            ("9", Some(5)),
            ("10", Some(5)),
            ("11", Some(5)),
            ("99999", Some(5)),
            (" 6\n", Some(3)),
            ("", None),
            ("-3", None),
            ("five", None),
            ("1.5", None),
            ("99999999999999999999999", None),
        ] {
            assert_eq!(baloo_rating_read(raw.as_bytes()), stars, "{raw:?}");
        }
        assert_eq!(baloo_rating_read(&[0xFF, 0xFE]), None);
        assert_eq!(baloo_rating_read(&[b'1'; 100]), None);
    }

    #[test]
    fn xdg_tags_split_and_join() {
        let tags = xdg_tags_split(b" Work , ,home,WORK,\xFFbad,, a b ");
        let names: Vec<&str> = tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Work", "home", "\u{FFFD}bad", "a b"]);
        let joined = xdg_tags_join(&[
            tag("one", Some(3)),
            tag("t,wo", None),
            tag("ONE", None),
            tag("  ", None),
            tag(",", None),
            tag("three", None),
        ]);
        assert_eq!(joined, "one,two,three");
        assert_eq!(xdg_tags_join(&[]), "");
        assert!(xdg_tags_split(&vec![b'a'; MAX_RAW + 1]).is_empty());
    }

    #[test]
    fn caps_on_tags_and_comments() {
        let many: Vec<ExternalTag> = (0..200).map(|n| tag(&format!("t{n}"), None)).collect();
        assert_eq!(clean_tags(&many).len(), MAX_TAGS);
        let long = clean_tags(&[tag(&"é".repeat(300), Some(9))]);
        assert!(long[0].name.len() <= MAX_TAG_BYTES);
        assert_eq!(long[0].colour, None);
        let comment = clean_comment(&"é".repeat(3000)).unwrap();
        assert!(comment.len() <= MAX_COMMENT);
        assert_eq!(
            clean_comment("a\u{0}b\u{7}c\nd\te\r").as_deref(),
            Some("abc\nd\te")
        );
        assert_eq!(clean_comment("\u{0}"), None);
        assert_eq!(clean_rating(Some(9)), Some(5));
        assert_eq!(clean_rating(Some(0)), None);
    }

    #[test]
    fn finder_tags_round_trip() {
        let tags = vec![
            tag("Red", Some(6)),
            tag("Work", None),
            tag("Zażółć gęślą", Some(2)),
            tag(&"long name ".repeat(20), Some(4)),
        ];
        let bytes = finder_tags_encode(&tags);
        let back = finder_tags_decode(&bytes);
        assert_eq!(back, clean_tags(&tags));
        assert_eq!(back[0], tag("Red", Some(6)));
        // The stored form is the Finder's "Name\n<colour>".
        let raw = mac_xattr::user_tags(&bytes).unwrap();
        assert_eq!((raw[0].name.as_str(), raw[0].colour), ("Red", 6));
        assert_eq!((raw[1].name.as_str(), raw[1].colour), ("Work", 0));
        for n in [0usize, 64] {
            let tags: Vec<ExternalTag> = (0..n).map(|i| tag(&format!("tag {i}"), None)).collect();
            assert_eq!(finder_tags_decode(&finder_tags_encode(&tags)), tags);
        }
    }

    #[test]
    fn finder_comment_round_trip() {
        for text in ["hello", "日本語 comment", "multi\nline", &"x".repeat(30)] {
            let bytes = finder_comment_encode(text);
            assert_eq!(finder_comment_decode(&bytes).as_deref(), Some(text));
        }
        assert_eq!(finder_comment_decode(&finder_comment_encode("")), None);
        let capped = finder_comment_decode(&finder_comment_encode(&"y".repeat(5000))).unwrap();
        assert_eq!(capped.len(), MAX_COMMENT);
    }

    #[test]
    fn hostile_attribute_values() {
        assert!(finder_tags_decode(b"bplist00garbage").is_empty());
        assert!(finder_tags_decode(b"").is_empty());
        assert!(finder_tags_decode(&vec![0u8; MAX_RAW + 1]).is_empty());
        assert_eq!(finder_comment_decode(b"\x00\x01\x02"), None);
        assert_eq!(finder_comment_decode(&vec![b'b'; MAX_RAW + 1]), None);
        // A plain-text comment past the cap is cut, not refused.
        let long = plain_comment_decode(&vec![b'a'; MAX_RAW]).unwrap();
        assert_eq!(long.len(), MAX_COMMENT);
        assert_eq!(plain_comment_decode(&vec![b'a'; MAX_RAW + 1]), None);
        // Tags that are not a list, or hold non-strings, give no tags.
        assert!(finder_tags_decode(&disk_atlas_lib::mac::bplist::encode_string("lone")).is_empty());
    }

    #[test]
    fn errno_classes() {
        assert_eq!(classify_errno(Some(61), false), Errno::Missing);
        assert_eq!(classify_errno(Some(93), true), Errno::Missing);
        assert_eq!(classify_errno(Some(95), false), Errno::Unsupported);
        assert_eq!(classify_errno(Some(45), true), Errno::Unsupported);
        assert_eq!(classify_errno(Some(1), false), Errno::Unsupported);
        assert_eq!(classify_errno(Some(13), false), Errno::Other);
        assert_eq!(classify_errno(Some(93), false), Errno::Other);
        assert_eq!(classify_errno(None, true), Errno::Other);
    }

    #[test]
    fn open_failures() {
        assert!(windows_open_failure_is_error(0x8007_0005u32 as i32));
        assert!(windows_open_failure_is_error(0x8007_0002u32 as i32));
        assert!(windows_open_failure_is_error(0x8007_0020u32 as i32));
        assert!(!windows_open_failure_is_error(0x8000_4005u32 as i32));
        assert!(!windows_open_failure_is_error(0x8007_0032u32 as i32));
    }

    #[cfg(windows)]
    #[test]
    fn a_text_file_and_a_folder_are_unsupported_on_windows() {
        let dir = std::env::temp_dir().join(format!("datlas-file-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.txt");
        std::fs::write(&file, b"hello").unwrap();
        let meta = ExternalMeta {
            tags: vec![tag("Work", None)],
            rating: Some(4),
            comment: Some("a comment".into()),
        };
        let file_outcome = write(&file, &meta);
        let folder_outcome = write(&dir, &meta);
        assert_eq!(read(&file), None, "nothing stored on a text file");
        let missing = write(&dir.join("absent.txt"), &meta);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            matches!(file_outcome, Ok(WriteOutcome::Unsupported)),
            "{file_outcome:?}"
        );
        assert!(matches!(folder_outcome, Ok(WriteOutcome::Unsupported)));
        assert!(missing.is_err(), "a missing file is an error: {missing:?}");
    }
}
