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

//! Disk Atlas engine: block devices, disk images, partition maps,

//! Small operating-system calls the engine needs: the thread priority guard.

use std::marker::PhantomData;

/// Puts the current thread into background mode while it lives: low CPU,
/// I/O and memory priority, so a long scan does not slow the user's other
/// work. Dropping it restores the thread. A no-op where the OS has no such
/// mode (everything but Windows for now).
///
/// Not `Send`: the mode belongs to the thread that entered it.
pub struct Background {
    /// True when this guard began the mode and so must end it.
    #[cfg_attr(not(windows), allow(dead_code))]
    entered: bool,
    _not_send: PhantomData<*const ()>,
}

impl Background {
    /// Enters background mode on the current thread. If the thread is already
    /// in it, the guard leaves it that way when dropped.
    #[must_use = "background mode ends when the guard is dropped"]
    pub fn enter() -> Self {
        Self {
            entered: begin(),
            _not_send: PhantomData,
        }
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if self.entered {
            end();
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn begin() -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
    };
    // SAFETY: GetCurrentThread returns a pseudo handle that is always valid
    // for the calling thread; SetThreadPriority reads no memory of ours.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) != 0 }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn end() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_END,
    };
    // SAFETY: as in `begin`; the guard is `!Send`, so this runs on the thread
    // that began the mode.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
    }
}

#[cfg(not(windows))]
fn begin() -> bool {
    false
}

#[cfg(not(windows))]
fn end() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_drop_enter_again() {
        let first = Background::enter();
        // Nested: the inner guard must not end the outer mode.
        let inner = Background::enter();
        drop(inner);
        drop(first);
        let second = Background::enter();
        drop(second);
        std::thread::spawn(|| drop(Background::enter()))
            .join()
            .unwrap();
    }
}
