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

//! The resident process's hotkeys (X4 S1, W3 and W4). One dedicated thread owns a message-only
//! window of class [`WINDOW_CLASS`] and arms two chords: Win+E (when its setting is on) and the
//! global shortcut (when one is set). It replaced the separate `--agent` process of X3.
//!
//! A chord with the Windows key goes through one `WH_KEYBOARD_LL` hook, installed only while at
//! least one such chord is armed, because the system keeps those for itself. Any other chord uses
//! `RegisterHotKey` on the thread's window. The chords live in atomics (a packed `u32`, 0 for
//! off), so the hook's callback takes no lock, allocates nothing and logs nothing: it matches,
//! swallows the key and posts a message to the window. The window procedure then sends the
//! [`Request`] into the GPUI channel without blocking.
//!
//! Start opens when the Windows key goes up with no other key seen since it went down. The chord
//! key is swallowed, so after a chord fires the hook also swallows the Windows key's release and
//! injects, in one `SendInput`, an unassigned key's press and release followed by that release
//! (X5 S1, Y4; the PowerToys and AutoHotkey "menu mask"). One batch keeps the order: the mask key
//! is always seen before the Windows key goes up.
//!
//! A swallowed key still goes down the rest of the hook chain (X6 Z1): the hooks installed before
//! this one see the real chord, and only Explorer and the focused program miss the key. Seelen UI
//! opens its start menu on a Windows key release with nothing else pressed since it went down, and
//! it skips the mask key (`0xE8`, which it injects itself), so without the chord key it read
//! Win+E as a lone Win tap.
//!
//! The window also takes [`RESIDENT_QUIT`], which the installer posts before it replaces the
//! program. Nothing here sends a message to another window, and nothing broadcasts.
//!
//! The packing and the matcher are pure and built everywhere; the thread is Windows only (a
//! Carbon or event-tap hotkey on macOS needs signing, and Linux binds a command in the desktop's
//! own settings), and elsewhere [`start`] does nothing.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::platform::global_shortcut::{Hotkey, Mods};
use crate::platform::single_instance::RequestSender;

/// The class of the resident window. The installer finds the window by it.
pub const WINDOW_CLASS: &str = "DiskAtlasResident";
/// The message that asks the resident process to quit: `WM_APP + 3`, posted with no arguments.
/// The installer posts it before it overwrites or deletes the program.
pub const RESIDENT_QUIT: u32 = 0x8000 + 3;

/// Posted by the hook: Win+E was pressed (`WM_APP + 1`).
const WM_TRIGGER_WIN_E: u32 = 0x8000 + 1;
/// Posted by the hook: the global shortcut was pressed (`WM_APP + 2`).
const WM_TRIGGER_SHORTCUT: u32 = 0x8000 + 2;
/// Posted by [`set_chords`]: read the chords again (`WM_APP + 4`).
const WM_APPLY: u32 = 0x8000 + 4;

const BIT_CTRL: u32 = 1 << 16;
const BIT_ALT: u32 = 1 << 17;
const BIT_SHIFT: u32 = 1 << 18;
const BIT_WIN: u32 = 1 << 19;

/// A chord as one `u32`: the virtual-key code in the low 16 bits, then a bit each for Ctrl, Alt,
/// Shift and Win. 0 is "no chord" (no key has code 0).
pub const fn pack(hotkey: Option<Hotkey>) -> u32 {
    let Some(h) = hotkey else { return 0 };
    h.vk as u32
        | if h.ctrl { BIT_CTRL } else { 0 }
        | if h.alt { BIT_ALT } else { 0 }
        | if h.shift { BIT_SHIFT } else { 0 }
        | if h.win { BIT_WIN } else { 0 }
}

/// The chord [`pack`] made; `None` for 0.
pub const fn unpack(packed: u32) -> Option<Hotkey> {
    let vk = (packed & 0xFFFF) as u16;
    if vk == 0 {
        return None;
    }
    Some(Hotkey {
        ctrl: packed & BIT_CTRL != 0,
        alt: packed & BIT_ALT != 0,
        shift: packed & BIT_SHIFT != 0,
        win: packed & BIT_WIN != 0,
        vk,
    })
}

/// Which chord fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    WinE,
    Shortcut,
}

/// The two chords, readable from the hook without a lock.
pub struct Chords {
    win_e: AtomicU32,
    shortcut: AtomicU32,
}

impl Chords {
    pub const fn new() -> Self {
        Self {
            win_e: AtomicU32::new(0),
            shortcut: AtomicU32::new(0),
        }
    }

    /// Replaces both chords.
    pub fn set(&self, win_e: Option<Hotkey>, shortcut: Option<Hotkey>) {
        self.win_e.store(pack(win_e), Ordering::Release);
        self.shortcut.store(pack(shortcut), Ordering::Release);
    }

    pub fn win_e(&self) -> Option<Hotkey> {
        unpack(self.win_e.load(Ordering::Acquire))
    }

    pub fn shortcut(&self) -> Option<Hotkey> {
        unpack(self.shortcut.load(Ordering::Acquire))
    }

    /// True while a chord with the Windows key is armed, so the hook is needed.
    pub fn needs_hook(&self) -> bool {
        self.win_e().is_some_and(|h| h.win) || self.shortcut().is_some_and(|h| h.win)
    }

    /// The chord a key-down of `vk` with exactly `mods` held fires, among those the hook handles
    /// (the ones with the Windows key). Win+E wins a tie.
    pub fn hook_match(&self, mods: Mods, vk: u16) -> Option<Trigger> {
        let hit = |chord: Option<Hotkey>| chord.is_some_and(|h| h.win && h.matches(mods, vk));
        if hit(self.win_e()) {
            Some(Trigger::WinE)
        } else if hit(self.shortcut()) {
            Some(Trigger::Shortcut)
        } else {
            None
        }
    }
}

impl Default for Chords {
    fn default() -> Self {
        Self::new()
    }
}

/// The chords the resident thread arms.
static CHORDS: Chords = Chords::new();

/// Arms Win+E and the global shortcut (`None` turns one off). Safe to call before [`start`]: the
/// thread reads the chords when it comes up. Never blocks.
pub fn set_chords(win_e: Option<Hotkey>, shortcut: Option<Hotkey>) {
    CHORDS.set(win_e, shortcut);
    imp::apply();
}

/// Why the global shortcut could not be registered (a Win32 error code), or `None` while it is
/// registered, off, or handled by the hook. Updated by the resident thread a moment after
/// [`set_chords`].
pub fn shortcut_error() -> Option<u32> {
    imp::shortcut_error()
}

/// Starts the resident thread: its window, its chords, its message loop. Requests it produces go
/// into `sender`. Returns at once; a failure to get a window is logged by the thread.
pub fn start(sender: RequestSender) -> Result<(), String> {
    imp::start(sender)
}

/// Asks the resident thread to take its hook and hotkey down and end.
pub fn shutdown() {
    imp::shutdown();
}

#[cfg(not(windows))]
mod imp {
    use super::RequestSender;

    pub fn start(_: RequestSender) -> Result<(), String> {
        Ok(())
    }

    pub fn apply() {}

    pub fn shortcut_error() -> Option<u32> {
        None
    }

    pub fn shutdown() {}
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::cell::Cell;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

    use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, RegisterHotKey, SendInput, UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU,
        VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GetMessageW, HC_ACTION, HWND_MESSAGE, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, PostMessageW,
        PostQuitMessage, RegisterClassW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
        WH_KEYBOARD_LL, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
        WM_SYSKEYUP, WNDCLASSW,
    };

    use super::{
        CHORDS, RESIDENT_QUIT, RequestSender, Trigger, WINDOW_CLASS, WM_APPLY, WM_TRIGGER_SHORTCUT,
        WM_TRIGGER_WIN_E, pack,
    };
    use crate::platform::global_shortcut::{MOD_NOREPEAT, Mods};
    use crate::platform::single_instance::Request;

    /// An unassigned key; pressed and released while the Windows key is down it keeps Start shut.
    const VK_DUMMY: u16 = 0xE8;
    const HOTKEY_ID: i32 = 1;

    /// The resident window, for the hook and for posts from other threads (a bare function has no
    /// state of its own). 0 until the thread has made it.
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    /// Where the window procedure sends requests.
    static SENDER: OnceLock<RequestSender> = OnceLock::new();
    /// The virtual-key code of the chord key that went down and was swallowed (0 for none); its
    /// key-up is swallowed too, and its repeats do not fire again.
    static SWALLOWED: AtomicU32 = AtomicU32::new(0);
    /// True after a chord with the Windows key fired, until the Windows key's release is masked.
    static MASK_WIN_UP: AtomicBool = AtomicBool::new(false);
    /// The Win32 error of the last `RegisterHotKey` for the shortcut; 0 when it worked or is off.
    static SHORTCUT_ERROR: AtomicU32 = AtomicU32::new(0);

    thread_local! {
        /// The hook this thread installed (an `HHOOK` as an integer), 0 for none.
        static HOOK: Cell<isize> = const { Cell::new(0) };
        /// The packed chord this thread registered with `RegisterHotKey`, 0 for none.
        static REGISTERED: Cell<u32> = const { Cell::new(0) };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn shortcut_error() -> Option<u32> {
        match SHORTCUT_ERROR.load(Ordering::Acquire) {
            0 => None,
            code => Some(code),
        }
    }

    /// Tells the thread to read the chords again.
    pub fn apply() {
        post(WM_APPLY);
    }

    pub fn shutdown() {
        post(WM_CLOSE);
    }

    /// Posts `message` to the resident window, if there is one yet.
    fn post(message: u32) {
        let window = WINDOW.load(Ordering::Acquire) as HWND;
        if !window.is_null() {
            // SAFETY: a stale handle only makes the post fail; the system checks it.
            unsafe { PostMessageW(window, message, 0, 0) };
        }
    }

    pub fn start(sender: RequestSender) -> Result<(), String> {
        if SENDER.set(sender).is_err() {
            return Err("the resident thread is already started".to_owned());
        }
        std::thread::Builder::new()
            .name("resident".into())
            .spawn(thread_main)
            .map(drop)
            .map_err(|error| format!("could not start the resident thread: {error}"))
    }

    fn send(request: Request) {
        if let Some(sender) = SENDER.get() {
            // Unbounded: this never blocks; it fails only when the receiver is gone.
            sender.try_send(request).ok();
        }
    }

    fn thread_main() {
        // An X3 agent process still running would take the same chords.
        crate::platform::global_shortcut::stop_agent_and_wait();
        let window = match create_window() {
            Ok(window) => window,
            Err(error) => {
                tracing::error!(%error, "resident: no window");
                return;
            }
        };
        WINDOW.store(window as isize, Ordering::Release);
        apply_chords(window);
        tracing::info!("resident: running");

        let mut message = MSG {
            hwnd: null_mut(),
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: POINT { x: 0, y: 0 },
        };
        loop {
            // SAFETY: `message` is a valid MSG for the call to fill.
            let got = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
            if got <= 0 {
                break;
            }
            // SAFETY: `message` was filled by GetMessageW.
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// Brings the hook and the registered hotkey in line with [`CHORDS`]. Runs on the resident
    /// thread only.
    fn apply_chords(window: HWND) {
        let want_hook = CHORDS.needs_hook();
        let hook = HOOK.get();
        if want_hook && hook == 0 {
            // SAFETY: a null name gives the handle of this executable, which holds `hook_proc`.
            // The documentation allows a null module only for a thread hook, so pass it.
            let module = unsafe { GetModuleHandleW(null()) };
            // SAFETY: `hook_proc` has the HOOKPROC signature and lives in `module` for the
            // process's life.
            let made = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), module, 0) };
            if made.is_null() {
                // SAFETY: reads the calling thread's last error.
                let code = unsafe { GetLastError() };
                tracing::error!(code, "resident: could not install the keyboard hook");
            } else {
                HOOK.set(made as isize);
            }
        } else if !want_hook && hook != 0 {
            // SAFETY: `hook` came from SetWindowsHookExW on this thread and is removed once.
            unsafe { UnhookWindowsHookEx(hook as *mut core::ffi::c_void) };
            HOOK.set(0);
            SWALLOWED.store(0, Ordering::Release);
            MASK_WIN_UP.store(false, Ordering::Release);
        }

        // The shortcut uses RegisterHotKey unless it has the Windows key (then the hook has it).
        let wanted = CHORDS
            .shortcut()
            .filter(|chord| !chord.win)
            .map_or(0, |chord| pack(Some(chord)));
        if REGISTERED.get() != wanted {
            if REGISTERED.get() != 0 {
                // SAFETY: `window` is ours and lives on this thread.
                unsafe { UnregisterHotKey(window, HOTKEY_ID) };
                REGISTERED.set(0);
            }
            SHORTCUT_ERROR.store(0, Ordering::Release);
            if let Some(chord) = super::unpack(wanted) {
                // SAFETY: `window` is ours and lives on this thread.
                let ok = unsafe {
                    RegisterHotKey(
                        window,
                        HOTKEY_ID,
                        chord.modifiers() | MOD_NOREPEAT,
                        u32::from(chord.vk),
                    )
                };
                if ok == 0 {
                    // SAFETY: reads the calling thread's last error.
                    let code = unsafe { GetLastError() };
                    tracing::warn!(code, "resident: the shortcut is taken by another program");
                    SHORTCUT_ERROR.store(code.max(1), Ordering::Release);
                } else {
                    REGISTERED.set(wanted);
                }
            }
        }
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_TRIGGER_WIN_E => {
                // Like Explorer: a new window on every press.
                send(Request::NewWindow { path: None });
                0
            }
            WM_TRIGGER_SHORTCUT => {
                // Y5: the global shortcut opens a new window too, the same as Win+E.
                send(Request::NewWindow { path: None });
                0
            }
            WM_HOTKEY => {
                if wparam == HOTKEY_ID as usize {
                    send(Request::NewWindow { path: None });
                }
                0
            }
            WM_APPLY => {
                apply_chords(window);
                0
            }
            RESIDENT_QUIT => {
                send(Request::Quit);
                0
            }
            WM_CLOSE => {
                // SAFETY: `window` is the handle this procedure was called for.
                unsafe { DestroyWindow(window) };
                0
            }
            WM_DESTROY => {
                let hook = HOOK.replace(0);
                if hook != 0 {
                    // SAFETY: `hook` came from SetWindowsHookExW on this thread.
                    unsafe { UnhookWindowsHookEx(hook as *mut core::ffi::c_void) };
                }
                if REGISTERED.replace(0) != 0 {
                    // SAFETY: `window` is ours and lives on this thread.
                    unsafe { UnregisterHotKey(window, HOTKEY_ID) };
                }
                WINDOW.store(0, Ordering::Release);
                // SAFETY: takes a plain exit code.
                unsafe { PostQuitMessage(0) };
                0
            }
            // SAFETY: the arguments are the ones the system gave this procedure.
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    fn key_down(vk: u16) -> bool {
        // SAFETY: takes a key code by value.
        unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
    }

    fn current_mods() -> Mods {
        Mods {
            ctrl: key_down(VK_CONTROL),
            alt: key_down(VK_MENU),
            shift: key_down(VK_SHIFT),
            win: key_down(VK_LWIN) || key_down(VK_RWIN),
        }
    }

    /// One keyboard event for `SendInput`.
    const fn key_event(vk: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// Stands in for the swallowed release of the Windows key `win` (left or right): the
    /// unassigned key's press and release, then the release, in one batch, so Windows sees a key
    /// between the Windows key's press and release and does not open Start. The batch is injected,
    /// so this hook lets it through.
    fn release_win_masked(win: u16) {
        let up = KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY;
        let inputs = [
            key_event(VK_DUMMY, 0),
            key_event(VK_DUMMY, KEYEVENTF_KEYUP),
            key_event(win, up),
        ];
        // SAFETY: `inputs` is a valid array of three INPUT records and the size is that of one.
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent == 0 {
            // Blocked (UIPI, a secure desktop): try the plain release on its own, so the system
            // does not keep the Windows key down.
            let plain = [key_event(win, up)];
            // SAFETY: as above, with one record.
            unsafe { SendInput(1, plain.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        }
    }

    /// Keeps a chord key from Explorer and the focused program while the hooks after this one
    /// still see it (X6 Z1), so a hook that waits for a lone Windows key tap, like Seelen UI's
    /// start menu, sees a chord. What those hooks return is ignored: the key is swallowed anyway.
    ///
    /// # Safety
    ///
    /// The arguments are the ones the system passed to [`hook_proc`] for this event.
    unsafe fn swallow(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: the caller passes the system's own arguments on, unchanged.
        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) };
        1
    }

    /// The low-level keyboard hook. It runs on the resident thread inside the system's input
    /// path, so it takes no lock, allocates nothing and logs nothing: atomics, one `PostMessageW`
    /// per chord, and one `SendInput` per masked Windows key release.
    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 && lparam != 0 {
            // SAFETY: for HC_ACTION the system passes a pointer to a KBDLLHOOKSTRUCT that is
            // valid for the duration of this call.
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            if info.flags & LLKHF_INJECTED == 0 {
                let vk = info.vkCode as u16;
                let message = wparam as u32;
                if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN)
                    && let Some(trigger) = CHORDS.hook_match(current_mods(), vk)
                {
                    // Only the first key-down acts; a held key repeats and is swallowed.
                    if SWALLOWED.swap(u32::from(vk), Ordering::AcqRel) != u32::from(vk) {
                        // Every hook chord has the Windows key: mask its release (Y4).
                        MASK_WIN_UP.store(true, Ordering::Release);
                        let window = WINDOW.load(Ordering::Acquire) as HWND;
                        let message = match trigger {
                            Trigger::WinE => WM_TRIGGER_WIN_E,
                            Trigger::Shortcut => WM_TRIGGER_SHORTCUT,
                        };
                        // SAFETY: a stale or null handle only makes the post fail.
                        unsafe { PostMessageW(window, message, 0, 0) };
                    }
                    // SAFETY: the system's own arguments, as this procedure got them.
                    return unsafe { swallow(code, wparam, lparam) };
                }
                if matches!(message, WM_KEYUP | WM_SYSKEYUP)
                    && vk != 0
                    && SWALLOWED
                        .compare_exchange(u32::from(vk), 0, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    // SAFETY: as above.
                    return unsafe { swallow(code, wparam, lparam) };
                }
                if matches!(message, WM_KEYUP | WM_SYSKEYUP)
                    && (vk == VK_LWIN || vk == VK_RWIN)
                    && MASK_WIN_UP.swap(false, Ordering::AcqRel)
                {
                    release_win_masked(vk);
                    return 1;
                }
            }
        }
        // SAFETY: passes the system's own arguments on.
        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }

    fn create_window() -> Result<HWND, String> {
        let class = wide(WINDOW_CLASS);
        // SAFETY: a null name gives the handle of this executable.
        let instance = unsafe { GetModuleHandleW(null()) };
        let window_class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        // SAFETY: `window_class` and the name it points to live through the call.
        if unsafe { RegisterClassW(&window_class) } == 0 {
            // SAFETY: reads the calling thread's last error.
            return Err(format!("RegisterClassW failed ({})", unsafe {
                GetLastError()
            }));
        }
        // SAFETY: the class is registered above; every pointer is null or outlives the call.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            )
        };
        if window.is_null() {
            // SAFETY: reads the calling thread's last error.
            return Err(format!("CreateWindowExW failed ({})", unsafe {
                GetLastError()
            }));
        }
        Ok(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::global_shortcut::parse_chord;

    #[test]
    fn packed_chords_round_trip() {
        for text in [
            "platform-e",
            "secondary-alt-d",
            "secondary-shift-f5",
            "alt-f24",
            "platform-secondary-alt-shift-pagedown",
        ] {
            let hotkey = parse_chord(text).unwrap();
            let packed = pack(Some(hotkey));
            assert_ne!(packed, 0, "{text}");
            assert_eq!(unpack(packed), Some(hotkey), "{text}");
        }
        assert_eq!(pack(None), 0);
        assert_eq!(unpack(0), None);
        // Modifier bits with no key are no chord.
        assert_eq!(unpack(BIT_CTRL | BIT_WIN), None);
        // Stray high bits are ignored.
        assert_eq!(
            unpack(0xFFF0_0000 | u32::from(b'E')).map(|h| h.vk),
            Some(b'E'.into())
        );
    }

    #[test]
    fn the_hook_matches_only_armed_windows_chords_and_stores_without_a_lock() {
        let chords = Chords::new();
        let win = Mods {
            win: true,
            ..Mods::default()
        };
        let e = u16::from(b'E');
        // Nothing armed.
        assert!(!chords.needs_hook());
        assert_eq!(chords.hook_match(win, e), None);
        // Win+E armed; a shortcut without the Windows key is RegisterHotKey's, not the hook's.
        chords.set(parse_chord("platform-e"), parse_chord("secondary-alt-d"));
        assert!(chords.needs_hook());
        assert_eq!(chords.hook_match(win, e), Some(Trigger::WinE));
        assert_eq!(chords.hook_match(Mods::default(), e), None);
        assert_eq!(chords.hook_match(Mods { shift: true, ..win }, e), None);
        let ctrl_alt = Mods {
            ctrl: true,
            alt: true,
            ..Mods::default()
        };
        assert_eq!(chords.hook_match(ctrl_alt, u16::from(b'D')), None);
        assert_eq!(chords.shortcut(), parse_chord("secondary-alt-d"));
        // A shortcut with the Windows key is the hook's; Win+E wins a tie.
        chords.set(parse_chord("platform-e"), parse_chord("platform-e"));
        assert_eq!(chords.hook_match(win, e), Some(Trigger::WinE));
        chords.set(None, parse_chord("platform-space"));
        assert!(chords.needs_hook());
        assert_eq!(chords.hook_match(win, 0x20), Some(Trigger::Shortcut));
        assert_eq!(chords.hook_match(win, e), None);
        // Turning both off.
        chords.set(None, None);
        assert!(!chords.needs_hook());
        assert_eq!((chords.win_e(), chords.shortcut()), (None, None));
    }

    #[test]
    fn the_quit_message_is_in_the_application_range_and_distinct() {
        // WM_APP is 0x8000; the installer copies this number.
        assert_eq!(RESIDENT_QUIT, 0x8003);
        let all = [
            WM_TRIGGER_WIN_E,
            WM_TRIGGER_SHORTCUT,
            RESIDENT_QUIT,
            WM_APPLY,
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(*a > 0x8000 && *a < 0xC000);
            assert!(all[i + 1..].iter().all(|b| b != a));
        }
        assert_eq!(WINDOW_CLASS, "DiskAtlasResident");
    }
}
