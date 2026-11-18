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

//! The global shortcut agent (`x1` decision X2, 2.7): `disk-atlas --agent --chord <chord>`, a
//! tiny resident process that brings Disk Atlas forward (or starts it) when the chord is pressed.
//!
//! Ordinary chords use `RegisterHotKey`; a chord with the Windows key uses a low-level keyboard
//! hook, because the system keeps those for itself. The newest agent wins: a starting agent asks
//! the one running to close. The chord comes from a settings file and from a command line, so it
//! is untrusted; [`parse_chord`] is strict.
//!
//! Parsing, the command line and the hook's matcher are pure and built everywhere; the agent
//! itself is Windows only (a Carbon or event-tap hotkey on macOS needs signing, and Linux binds
//! a command in the desktop's own settings).

use std::ffi::OsString;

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

/// The command line that starts the agent: `"<exe>" --agent --chord <chord>`. `None` when the
/// chord is refused or the path cannot be quoted.
pub fn agent_command(exe: &str, chord: &str) -> Option<String> {
    parse_chord(chord)?;
    if exe.is_empty() || exe.contains(['"', '\0', '\n', '\r']) {
        return None;
    }
    Some(format!("\"{exe}\" --agent --chord {chord}"))
}

/// The chord of an agent command line's arguments (without the program name): present only with
/// `--agent`, and only when it is a chord [`parse_chord`] accepts.
pub fn agent_chord(args: impl IntoIterator<Item = OsString>) -> Option<String> {
    let args: Vec<OsString> = args.into_iter().collect();
    if !is_agent_mode(&args) {
        return None;
    }
    let at = args.iter().position(|arg| arg == "--chord")?;
    let chord = args.get(at + 1)?.to_str()?;
    parse_chord(chord).map(|_| chord.to_owned())
}

/// True when `args` ask for the agent, whatever the chord.
pub fn is_agent_mode(args: &[OsString]) -> bool {
    args.iter().any(|arg| arg == "--agent")
}

/// The path of this program as plain text, for the command line and for display.
pub fn exe_text() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    exe.to_str().map(str::to_owned)
}

/// Starts the agent for `chord` (the one running closes itself). Detached, no console.
pub fn spawn_agent(chord: &str) -> Result<(), String> {
    parse_chord(chord).ok_or_else(|| "that shortcut cannot be used".to_owned())?;
    let exe = std::env::current_exe().map_err(|error| format!("no program path: {error}"))?;
    let mut command = std::process::Command::new(exe);
    command.args(["--agent", "--chord", chord]);
    detach(&mut command);
    command
        .spawn()
        .map(drop)
        .map_err(|error| format!("could not start the shortcut agent: {error}"))
}

#[cfg(windows)]
fn detach(command: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
    command.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
}

#[cfg(not(windows))]
fn detach(_: &mut std::process::Command) {}

fn init_logging() {
    // The agent has no window and no log file; standard error is enough.
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}

/// Runs the agent until it is asked to close; returns the process exit code. 2 for a refused
/// chord or a system without the agent.
pub fn run_agent(chord: &str) -> i32 {
    init_logging();
    let Some(hotkey) = parse_chord(chord) else {
        tracing::error!(chord, "agent: not a usable chord");
        return 2;
    };
    imp::run(hotkey)
}

/// Asks the running agent, if any, to close.
pub fn stop_agent() {
    imp::stop();
}

#[cfg(not(windows))]
mod imp {
    use super::Hotkey;

    pub fn run(_: Hotkey) -> i32 {
        tracing::error!("agent: the shortcut agent is only built for Windows");
        2
    }

    pub fn stop() {}
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::Console::FreeConsole;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        RegisterHotKey, SendInput, UnregisterHotKey, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN,
        VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        FindWindowExW, GetMessageW, HC_ACTION, HWND_MESSAGE, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
        PostMessageW, PostQuitMessage, RegisterClassW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN,
        WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    };

    use super::{Hotkey, MOD_NOREPEAT, Mods};
    use crate::platform::single_instance::{Request, forward};

    const CLASS: &str = "DiskAtlasAgent";
    /// Posted by the hook to the window: the chord was pressed.
    const WM_TRIGGER: u32 = WM_APP + 1;
    /// An unassigned key; pressed and released while the Windows key is down it keeps Start shut.
    const VK_DUMMY: u16 = 0xE8;
    const HOTKEY_ID: i32 = 1;
    /// How long a starting agent waits for the one it replaces to go.
    const REPLACE_WAIT: Duration = Duration::from_secs(3);

    /// The agent window, for the hook (a bare function with no state of its own).
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static HOTKEY: OnceLock<Hotkey> = OnceLock::new();
    /// The chord's key went down and was swallowed; its key-up is swallowed too.
    static SWALLOWED: AtomicBool = AtomicBool::new(false);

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

    /// Closes an agent already running and waits for it to leave, so its hotkey is free.
    fn replace_existing() {
        stop();
        let start = Instant::now();
        while !existing().is_null() && start.elapsed() < REPLACE_WAIT {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Brings Disk Atlas forward, or starts it. Off the message thread: a slow answer must not
    /// hold the hook or the loop.
    fn trigger() {
        let spawned = std::thread::Builder::new()
            .name("agent-trigger".into())
            .spawn(|| {
                if forward(&Request::Show).is_ok() {
                    return;
                }
                match std::env::current_exe() {
                    Ok(exe) => {
                        let mut command = std::process::Command::new(exe);
                        super::detach(&mut command);
                        if let Err(error) = command.spawn() {
                            tracing::warn!(%error, "agent: could not start Disk Atlas");
                        }
                    }
                    Err(error) => tracing::warn!(%error, "agent: no program path"),
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "agent: could not start a thread");
        }
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_HOTKEY | WM_TRIGGER => {
                trigger();
                0
            }
            WM_CLOSE => {
                // SAFETY: `window` is the handle this procedure was called for.
                unsafe { DestroyWindow(window) };
                0
            }
            WM_DESTROY => {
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

    /// Presses and releases the unassigned key, so the Windows key's release is not "Win alone".
    fn send_dummy_key() {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_DUMMY,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [key(0), key(KEYEVENTF_KEYUP)];
        // SAFETY: `inputs` is a valid array of two INPUT records and the size is that of one.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32
            && lparam != 0
            && let Some(hotkey) = HOTKEY.get()
        {
            // SAFETY: for HC_ACTION the system passes a pointer to a KBDLLHOOKSTRUCT that is
            // valid for the duration of this call.
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            if info.flags & LLKHF_INJECTED == 0 {
                let vk = info.vkCode as u16;
                let message = wparam as u32;
                if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN)
                    && hotkey.matches(current_mods(), vk)
                {
                    // Only the first key-down acts; a held key repeats and is swallowed.
                    if !SWALLOWED.swap(true, Ordering::AcqRel) {
                        send_dummy_key();
                        let window = WINDOW.load(Ordering::Acquire) as HWND;
                        // SAFETY: a stale handle only makes the post fail.
                        unsafe { PostMessageW(window, WM_TRIGGER, 0, 0) };
                    }
                    return 1;
                }
                if matches!(message, WM_KEYUP | WM_SYSKEYUP)
                    && vk == hotkey.vk
                    && SWALLOWED.swap(false, Ordering::AcqRel)
                {
                    return 1;
                }
            }
        }
        // SAFETY: passes the system's own arguments on.
        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }

    fn create_window() -> Result<HWND, String> {
        let class = wide(CLASS);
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

    pub fn run(hotkey: Hotkey) -> i32 {
        // Started at sign-in from the Run key the process may own a console; it is not needed.
        // SAFETY: no arguments; detaching an absent console fails harmlessly.
        unsafe { FreeConsole() };
        replace_existing();
        let window = match create_window() {
            Ok(window) => window,
            Err(error) => {
                tracing::error!(%error, "agent: no window");
                return 1;
            }
        };
        WINDOW.store(window as isize, Ordering::Release);
        let _ = HOTKEY.set(hotkey);

        let mut hook = null_mut();
        if hotkey.win {
            // SAFETY: `hook_proc` has the HOOKPROC signature; a global low-level hook needs no
            // module handle for its own process's code.
            hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), null_mut(), 0) };
            if hook.is_null() {
                // SAFETY: reads the calling thread's last error.
                let code = unsafe { GetLastError() };
                tracing::error!(code, "agent: could not install the keyboard hook");
                // SAFETY: `window` is ours.
                unsafe { DestroyWindow(window) };
                return 1;
            }
        } else {
            // SAFETY: `window` is ours and lives on this thread.
            let ok = unsafe {
                RegisterHotKey(
                    window,
                    HOTKEY_ID,
                    hotkey.modifiers() | MOD_NOREPEAT,
                    u32::from(hotkey.vk),
                )
            };
            if ok == 0 {
                // SAFETY: reads the calling thread's last error.
                let code = unsafe { GetLastError() };
                tracing::error!(code, "agent: the shortcut is taken by another program");
                // SAFETY: `window` is ours.
                unsafe { DestroyWindow(window) };
                return 1;
            }
        }
        tracing::info!(?hotkey, "agent: running");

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

        if hotkey.win {
            // SAFETY: `hook` came from SetWindowsHookExW above.
            unsafe { UnhookWindowsHookEx(hook) };
        } else {
            // The window is gone, which already dropped the registration; this is the explicit
            // release for a registration made on a thread-level (null) handle, and harmless.
            // SAFETY: takes plain values.
            unsafe { UnregisterHotKey(null_mut(), HOTKEY_ID) };
        }
        0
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

    /// Splits a command line the way the Windows loader does for plain quoted paths.
    fn split(command: &str) -> Vec<OsString> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut quoted = false;
        for c in command.chars() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => out.push(OsString::from(std::mem::take(&mut current))),
                _ => current.push(c),
            }
        }
        out.push(OsString::from(current));
        out
    }

    #[test]
    fn agent_command_line_round_trips() {
        let exe = r"C:\Program Files\Disk Atlas\disk-atlas.exe";
        let command = agent_command(exe, "secondary-alt-d").unwrap();
        assert_eq!(
            command,
            r#""C:\Program Files\Disk Atlas\disk-atlas.exe" --agent --chord secondary-alt-d"#
        );
        let args = split(&command);
        assert_eq!(args[0], OsString::from(exe));
        assert_eq!(
            agent_chord(args.into_iter().skip(1)),
            Some("secondary-alt-d".to_owned())
        );
        // Refusals: a bad chord, a quote in the path, a chord without `--agent`, a bad chord on
        // the command line.
        assert_eq!(agent_command(exe, "shift-d"), None);
        assert_eq!(agent_command("C:\\a\"b.exe", "alt-d"), None);
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(agent_chord(args(&["--chord", "alt-d"])), None);
        assert_eq!(agent_chord(args(&["--agent"])), None);
        assert_eq!(agent_chord(args(&["--agent", "--chord"])), None);
        assert_eq!(agent_chord(args(&["--agent", "--chord", "d"])), None);
        assert_eq!(
            agent_chord(args(&["--agent", "--chord", "alt-d"])),
            Some("alt-d".into())
        );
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
