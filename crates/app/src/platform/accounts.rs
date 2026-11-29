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

//! The name this computer gives an account (`DOMAIN\name`), for the Permissions section of an NTFS
//! disk (`y3-ntfs-write.md` 7.4). Windows only: elsewhere a SID shows as `S-1-5-21-...` text. A
//! SID from another computer's disk usually has no name here, and the answer is `None` then.
//! Blocking (a domain account can mean a network round trip): runs on the background executor.

use disk_atlas_lib::fs::ntfs::security::Sid;

/// The most bytes of name and domain asked for, in UTF-16 units.
#[cfg(windows)]
const MAX_UNITS: u32 = 512;

/// `DOMAIN\name` for `sid`, or just the name when the account has no domain part; `None` when
/// this computer does not know the SID.
#[cfg(windows)]
pub fn account_name(sid: &Sid) -> Option<String> {
    use windows_sys::Win32::Security::LookupAccountSidW;

    let bytes = sid.to_bytes();
    // A SID is read as 32-bit words by the system: copy it into aligned storage.
    let mut words = vec![0u32; bytes.len().div_ceil(4)];
    for (i, byte) in bytes.iter().enumerate() {
        let word = words.get_mut(i / 4)?;
        *word |= u32::from(*byte) << ((i % 4) * 8);
    }
    let mut name = vec![0u16; MAX_UNITS as usize];
    let mut domain = vec![0u16; MAX_UNITS as usize];
    let (mut name_len, mut domain_len) = (MAX_UNITS, MAX_UNITS);
    let mut kind = 0i32;
    // SAFETY: `words` holds the SID from `Sid::to_bytes` (validated when parsed, so its length
    // matches its sub-authority count) and outlives the call; `name` and `domain` are writable
    // buffers of the lengths passed in `name_len` and `domain_len`; the system name and the
    // other pointers are null (the local computer) or point to live locals.
    #[allow(unsafe_code)]
    let ok = unsafe {
        LookupAccountSidW(
            std::ptr::null(),
            words.as_mut_ptr().cast(),
            name.as_mut_ptr(),
            &raw mut name_len,
            domain.as_mut_ptr(),
            &raw mut domain_len,
            &raw mut kind,
        )
    };
    if ok == 0 {
        return None;
    }
    let name = String::from_utf16_lossy(name.get(..name_len as usize)?);
    let domain = String::from_utf16_lossy(domain.get(..domain_len as usize)?);
    Some(if domain.is_empty() {
        name
    } else {
        format!("{domain}\\{name}")
    })
}

/// Other systems cannot name a Windows account.
#[cfg(not(windows))]
pub fn account_name(_sid: &Sid) -> Option<String> {
    None
}
