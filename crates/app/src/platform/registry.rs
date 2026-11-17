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

//! Bounded reads of the current user's registry hive (Windows). The registry is hostile input
//! (x1 §3.6): every list and every value is capped, and a key that cannot be read is absent.

#![allow(unsafe_code)]

use std::ptr;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
};

/// Most subkeys listed from one key.
pub const MAX_SUBKEYS: u32 = 512;
/// Most UTF-16 units in a key name or a string value.
const MAX_UNITS: usize = 1024;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// An open key under `HKEY_CURRENT_USER`, closed on drop.
struct Key(HKEY);

impl Key {
    fn open(path: &str) -> Option<Self> {
        let path = wide(path);
        let mut key: HKEY = ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and outlives the call; `key` is a valid out pointer.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) };
        (status == ERROR_SUCCESS && !key.is_null()).then_some(Self(key))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `RegOpenKeyExW` and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// The names of the subkeys of `path`, at most [`MAX_SUBKEYS`].
pub fn subkeys(path: &str) -> Vec<String> {
    let Some(key) = Key::open(path) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for index in 0..MAX_SUBKEYS {
        let mut buffer = [0u16; MAX_UNITS];
        let mut len = MAX_UNITS as u32;
        // SAFETY: `buffer` holds `len` units; the optional out pointers are null.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                buffer.as_mut_ptr(),
                &mut len,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        let len = (len as usize).min(MAX_UNITS);
        names.push(String::from_utf16_lossy(&buffer[..len]));
    }
    names
}

fn query(path: &str, value: &str) -> Option<(u32, Vec<u8>)> {
    let key = Key::open(path)?;
    let value = wide(value);
    let mut kind = 0u32;
    let mut buffer = vec![0u8; MAX_UNITS * 2];
    let mut len = buffer.len() as u32;
    // SAFETY: `buffer` holds `len` bytes; `value` is NUL-terminated.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            value.as_ptr(),
            ptr::null(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut len,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    buffer.truncate((len as usize).min(MAX_UNITS * 2));
    Some((kind, buffer))
}

/// A string value of `path` (`""` for the default value). Absent for another type.
pub fn string(path: &str, value: &str) -> Option<String> {
    let (kind, bytes) = query(path, value)?;
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&unit| unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// A DWORD value of `path`.
pub fn dword(path: &str, value: &str) -> Option<u32> {
    let (kind, bytes) = query(path, value)?;
    if kind != REG_DWORD {
        return None;
    }
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}
