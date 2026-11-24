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

//! Global shortcut chords (`x1` decision X2, 2.7): parsing, the matcher, and the retired X3
//! agent's shutdown. The chords themselves are armed by the resident process
//! (`platform::resident`), which replaced the separate `--agent` process in X4 S1.
//!
//! The chord comes from a settings file, so it is untrusted; [`parse_chord`] is strict. Parsing
//! and the matcher are pure and built everywhere.

/// The global shortcut when the settings hold none (X5 S1, Y5): Win+Shift+E, written the way
/// `keybinds::chord_of` writes it on Windows (`cmd` is the Windows key there), so Settings shows
/// it and can tell it from a rebound chord. Always on; the user can only rebind it.
pub const DEFAULT_CHORD: &str = "cmd-shift-e";

/// The longest chord text that is looked at.
const MAX_CHORD_BYTES: usize = 64;

/// Modifier bits of `RegisterHotKey`.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;
pub const MOD_NOREPEAT: u32 = 0x4000;

/// A chord as the system names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows virtual-key code.
    pub vk: u16,
}

/// Which modifiers are down right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Hotkey {
    /// The `RegisterHotKey` modifier bits, without `MOD_NOREPEAT`.
    pub const fn modifiers(&self) -> u32 {
        (if self.ctrl { MOD_CONTROL } else { 0 })
            | (if self.alt { MOD_ALT } else { 0 })
            | (if self.shift { MOD_SHIFT } else { 0 })
            | (if self.win { MOD_WIN } else { 0 })
    }

    /// True when a key-down of `vk` with exactly `mods` held is this chord. Extra modifiers do
    /// not match, so Ctrl+Alt+D is not Alt+D.
    pub fn matches(&self, mods: Mods, vk: u16) -> bool {
        vk == self.vk
            && mods.ctrl == self.ctrl
            && mods.alt == self.alt
            && mods.shift == self.shift
            && mods.win == self.win
    }
}

/// The virtual-key code of a key name `chord_of` writes, for the keys that are accepted.
fn key_code(key: &str) -> Option<u16> {
    let bytes = key.as_bytes();
    if let [b @ b'a'..=b'z'] = bytes {
        return Some(u16::from(b.to_ascii_uppercase()));
    }
    if let [b @ b'0'..=b'9'] = bytes {
        return Some(u16::from(*b));
    }
    if let Some(number) = key.strip_prefix('f')
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n @ 1..=24) = number.parse::<u16>()
    {
        return Some(0x70 + n - 1);
    }
    Some(match key {
        "space" => 0x20,
        "enter" => 0x0D,
        "backspace" => 0x08,
        "delete" => 0x2E,
        "insert" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        _ => return None,
    })
}

/// Reads a chord as `keybinds::chord_of` writes it (`secondary-alt-d`, `cmd-e`, `shift-f5`):
/// modifiers, then one key. On Windows `secondary` and `ctrl` are Ctrl and `cmd`, `win`, `super`
/// and `platform` are the Windows key. `None` for anything else, and for a chord with none of
/// Ctrl, Alt and Win (Shift alone is a typing key).
pub fn parse_chord(chord: &str) -> Option<Hotkey> {
    if chord.is_empty() || chord.len() > MAX_CHORD_BYTES || !chord.is_ascii() {
        return None;
    }
    let mut parts: Vec<&str> = chord.split('-').collect();
    let key = parts.pop()?;
    let mut hotkey = Hotkey {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        vk: key_code(key)?,
    };
    for part in parts {
        let slot = match part {
            "secondary" | "ctrl" | "control" => &mut hotkey.ctrl,
            "alt" => &mut hotkey.alt,
            "shift" => &mut hotkey.shift,
            "cmd" | "win" | "super" | "platform" => &mut hotkey.win,
            _ => return None,
        };
        if std::mem::replace(slot, true) {
            return None;
        }
    }
    (hotkey.ctrl || hotkey.alt || hotkey.win).then_some(hotkey)
}

/// The chord the shortcut setting stands for: the saved one when [`parse_chord`] accepts it, else
/// [`DEFAULT_CHORD`].
pub fn chord_or_default(saved: Option<&str>) -> &str {
    saved
        .filter(|chord| parse_chord(chord).is_some())
        .unwrap_or(DEFAULT_CHORD)
}

/// The path of this program as plain text, for the command line and for display.
pub fn exe_text() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    exe.to_str().map(str::to_owned)
}

/// Asks the old shortcut agent (X3, `disk-atlas --agent` as its own process), if one is running,
/// to close. The resident process (`platform::resident`) has taken over its chords.
pub fn stop_agent() {
    imp::stop();
}

/// [`stop_agent`], then waits (a few seconds at most) for the agent to leave, so its hotkey is
/// free. Blocking.
pub fn stop_agent_and_wait() {
    imp::stop_and_wait();
}

#[cfg(not(windows))]
mod imp {
    pub fn stop() {}

    pub fn stop_and_wait() {}
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, HWND_MESSAGE, PostMessageW, WM_CLOSE,
    };

    /// The window class of the old agent process.
    const CLASS: &str = "DiskAtlasAgent";
    /// How long to wait for the agent to go.
    const REPLACE_WAIT: Duration = Duration::from_secs(3);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// The window of a running agent, or null.
    fn existing() -> HWND {
        let class = wide(CLASS);
        // SAFETY: `class` is NUL-terminated and outlives the call; null parents and titles are
        // allowed and the call returns a handle without touching our memory.
        unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), class.as_ptr(), null()) }
    }

    pub fn stop() {
        let window = existing();
        if !window.is_null() {
            // SAFETY: posting a message to a handle that may be stale is harmless; the system
            // checks it.
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        }
    }

    pub fn stop_and_wait() {
        stop();
        let start = Instant::now();
        while !existing().is_null() && start.elapsed() < REPLACE_WAIT {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u16) -> Hotkey {
        Hotkey {
            ctrl,
            alt,
            shift,
            win,
            vk,
        }
    }

    #[test]
    fn chords_parse_strictly() {
        assert_eq!(
            parse_chord("secondary-alt-d"),
            Some(hk(true, true, false, false, b'D'.into()))
        );
        assert_eq!(
            parse_chord("platform-e"),
            Some(hk(false, false, false, true, b'E'.into()))
        );
        assert_eq!(parse_chord("cmd-e"), parse_chord("platform-e"));
        assert_eq!(
            parse_chord("secondary-shift-f5"),
            Some(hk(true, false, true, false, 0x74))
        );
        assert_eq!(
            parse_chord("alt-f24"),
            Some(hk(false, true, false, false, 0x87))
        );
        assert_eq!(parse_chord("alt-space").map(|h| h.vk), Some(0x20));
        assert_eq!(parse_chord("alt-7").map(|h| h.vk), Some(b'7'.into()));
        assert_eq!(parse_chord("secondary-pagedown").map(|h| h.vk), Some(0x22));
        assert_eq!(parse_chord("secondary-alt-d").unwrap().modifiers(), 0x3);
        for bad in [
            "",
            "shift-d",
            "d",
            "f5",
            "secondary-",
            "-d",
            "secondary-alt",
            "secondary-f0",
            "secondary-f25",
            "secondary-f05",
            "secondary-dd",
            "secondary-D",
            "secondary-secondary-d",
            "ctrl-secondary-d",
            "hyper-d",
            "secondary-tab",
            "secondary-;",
            "secondary-\u{e9}",
            "secondary-d --flag",
            "secondary-d\n",
        ] {
            assert_eq!(parse_chord(bad), None, "{bad:?}");
        }
        let long = format!("secondary-{}d", "alt-".repeat(40));
        assert_eq!(parse_chord(&long), None);
    }

    #[test]
    fn the_default_chord_is_win_shift_e_and_fills_a_missing_or_bad_setting() {
        assert_eq!(
            parse_chord(DEFAULT_CHORD),
            Some(hk(false, false, true, true, b'E'.into()))
        );
        assert_eq!(chord_or_default(None), DEFAULT_CHORD);
        assert_eq!(chord_or_default(Some("shift-d")), DEFAULT_CHORD);
        assert_eq!(chord_or_default(Some("secondary-alt-d")), "secondary-alt-d");
    }

    #[test]
    fn matcher_wants_exactly_the_modifiers() {
        let win_e = parse_chord("platform-e").unwrap();
        let win = Mods {
            win: true,
            ..Mods::default()
        };
        assert!(win_e.matches(win, b'E'.into()));
        assert!(!win_e.matches(win, b'D'.into()));
        assert!(!win_e.matches(Mods::default(), b'E'.into()));
        assert!(!win_e.matches(Mods { shift: true, ..win }, b'E'.into()));
        let ctrl_alt = parse_chord("secondary-alt-d").unwrap();
        let mods = Mods {
            ctrl: true,
            alt: true,
            ..Mods::default()
        };
        assert!(ctrl_alt.matches(mods, b'D'.into()));
        assert!(!ctrl_alt.matches(Mods { alt: false, ..mods }, b'D'.into()));
    }
}
