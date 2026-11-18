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

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, KEY_WRITE, REG_DWORD, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW,
    RegEnumKeyExW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, RegSetValueExW,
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
        Self::open_with(path, KEY_READ).ok()
    }

    /// Opens `path` with `access`; the error is the Win32 status.
    fn open_with(path: &str, access: u32) -> Result<Self, u32> {
        let path = wide(path);
        let mut key: HKEY = ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and outlives the call; `key` is a valid out pointer.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut key) };
        if status == ERROR_SUCCESS && !key.is_null() {
            Ok(Self(key))
        } else {
            Err(status)
        }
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

// ---------------------------------------------------------------------------------------------
// Writes, for `platform/integration.rs`. Only under `HKEY_CURRENT_USER`, never anywhere else.

/// Most bytes of a value that is read to be saved.
const MAX_SAVED_BYTES: u32 = 64 * 1024;

/// A registry call that failed: the Win32 status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed(pub u32);

fn is_absent(status: u32) -> bool {
    status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND
}

/// Whether the key `path` exists. An error other than "not there" (access denied) is an error.
pub fn key_exists(path: &str) -> Result<bool, Failed> {
    match Key::open_with(path, KEY_READ) {
        Ok(_) => Ok(true),
        Err(status) if is_absent(status) => Ok(false),
        Err(status) => Err(Failed(status)),
    }
}

/// The type and data of a value of `path`, whole, to be saved and written back exactly.
/// `Ok(None)` when the key or value is not there; an error when it cannot be read or is larger
/// than [`MAX_SAVED_BYTES`], so that nothing is ever replaced that could not be restored.
pub fn read_value(path: &str, value: &str) -> Result<Option<(u32, Vec<u8>)>, Failed> {
    let key = match Key::open_with(path, KEY_READ) {
        Ok(key) => key,
        Err(status) if is_absent(status) => return Ok(None),
        Err(status) => return Err(Failed(status)),
    };
    let name = wide(value);
    let mut kind = 0u32;
    let mut len = 0u32;
    // SAFETY: a null data pointer asks only for the size; `name` is NUL-terminated.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            ptr::null_mut(),
            &mut len,
        )
    };
    if is_absent(status) {
        return Ok(None);
    }
    if status != ERROR_SUCCESS || len > MAX_SAVED_BYTES {
        return Err(Failed(status));
    }
    let mut buffer = vec![0u8; len as usize];
    let mut capacity = len;
    // SAFETY: `buffer` holds `capacity` bytes; `name` is NUL-terminated.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut capacity,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(Failed(status));
    }
    buffer.truncate((capacity as usize).min(buffer.len()));
    Ok(Some((kind, buffer)))
}

/// Writes a value, creating the key and any missing keys above it.
pub fn set_value(path: &str, value: &str, kind: u32, data: &[u8]) -> Result<(), Failed> {
    let path = wide(path);
    let name = wide(value);
    let len = u32::try_from(data.len()).map_err(|_| Failed(0))?;
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: `path` is NUL-terminated; `key` is a valid out pointer; the class, security and
    // disposition arguments are optional and null.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut key,
            ptr::null_mut(),
        )
    };
    if status != ERROR_SUCCESS || key.is_null() {
        return Err(Failed(status));
    }
    let key = Key(key);
    // SAFETY: `data` holds `len` bytes; `name` is NUL-terminated.
    let status = unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, kind, data.as_ptr(), len) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(Failed(status))
    }
}

/// Deletes a value. A value or key that is not there is fine.
pub fn delete_value(path: &str, value: &str) -> Result<(), Failed> {
    let key = match Key::open_with(path, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(status) if is_absent(status) => return Ok(()),
        Err(status) => return Err(Failed(status)),
    };
    let name = wide(value);
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
    if status == ERROR_SUCCESS || is_absent(status) {
        Ok(())
    } else {
        Err(Failed(status))
    }
}

/// Deletes the key `path` when it holds no subkeys and no values; otherwise leaves it.
pub fn delete_key_if_empty(path: &str) -> Result<(), Failed> {
    let (subkeys, values) = {
        let key = match Key::open_with(path, KEY_READ) {
            Ok(key) => key,
            Err(status) if is_absent(status) => return Ok(()),
            Err(status) => return Err(Failed(status)),
        };
        let (mut subkeys, mut values) = (0u32, 0u32);
        // SAFETY: only the two count out pointers are given; every other one is null.
        let status = unsafe {
            RegQueryInfoKeyW(
                key.0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
                &mut subkeys,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut values,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(Failed(status));
        }
        (subkeys, values)
    };
    if subkeys != 0 || values != 0 {
        return Ok(());
    }
    let wide_path = wide(path);
    // SAFETY: `wide_path` is NUL-terminated and outlives the call; the key has no subkeys.
    let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide_path.as_ptr()) };
    if status == ERROR_SUCCESS || is_absent(status) {
        Ok(())
    } else {
        Err(Failed(status))
    }
}
