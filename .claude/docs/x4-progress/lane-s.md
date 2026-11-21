# X4 lane S progress

Branch `x4-s-system`, worktree `.worktrees/x4-s`, created from `dev` at 593ebdd on 2026-11-21.

## Asks from other lanes (unsafe reviews)

None yet.

## S1 design (Opus, 2026-11-21)

### GPUI finding (rule 6)

`gpui-0.2.2/src/platform/windows/platform.rs`: `close_one_window` removes the HWND from `raw_window_handles` and, when the list is empty, `handle_gpui_events` calls `PostQuitMessage(0)`. So on Windows GPUI **ends the run loop when the last window closes**, whatever our `on_window_closed` does. Starting with zero windows is fine (the loop runs on the platform's own message window; nothing quits until a close empties the list). `WindowOptions { show: false, kind: WindowKind::PopUp, focus: false }` creates a never-shown `WS_EX_TOOLWINDOW` window (no taskbar, no Alt+Tab) that still sits in `raw_window_handles`. The vsync thread `RedrawWindow`s every window, but a hidden window gets no `WM_PAINT`, so it never draws after its first frame.

**Decision (no GPUI patch):** the resident process opens one hidden **keeper window** (1×1, `show: false`, `PopUp`, `focus: false`, an empty root view) as soon as it is resident, before any close can happen, and keeps it for the process's life. It is never registered as a main or auxiliary window. This is the only way to stay alive in 0.2.2 without patching; it is invisible to the user, so W2's "opens no window" holds as observed behaviour. Linux keeps today's behaviour (quit on last close; not resident); macOS keeps its own (already stays running).

### Lifecycle

- `disk-atlas --background`: claim the single instance with a new no-op request (wire `~`, `Request::Wake`; the primary ignores it). Forwarded → exit 0 at once. Primary → run GPUI with **no main window**, keeper window opened, resident hook thread started.
- `disk-atlas --agent …` (X2/X3 Run value or a hand-made shortcut): treated exactly as `--background`.
- Plain launch / path / `--new-window`: as today; a Primary opens one window and is resident from then on (if the setting is on).
- `Request::Show` and `Request::Open` with **no main window** open one (Open on that path). `Request::NewWindow` as today.
- Requests reach GPUI **at once**: replace the 250 ms `REQUEST_POLL` loop with an async channel awaited by a foreground task (the hook thread and the pipe threads send into it). No new dependency if `futures`/`smol` is already reachable through gpui; otherwise add `async-channel`.
- Closing the last main window: resident → close every auxiliary window (as now) and keep running; not resident (setting off, or Linux) → quit as now. The picker (`--pick`) is never resident.
- `Shared` (sources, index store, transfers in `app.rs`) is created at app start, not by the first workspace, so the background process holds the indexes across windows. Proactive indexing at start is S2.
- Quit: `cx.quit()` from Settings (below), from the installer (below), or the system's end of session.

### The resident hook (folds in the shortcut agent)

New module `platform/resident.rs` (Windows; stubs elsewhere), replacing `global_shortcut::run_agent`'s process. One dedicated thread with a message-only window, class **`DiskAtlasResident`**:
- Chords: Win+E (when the Win+E setting is on) and the global shortcut (when set). Win chords go through one `WH_KEYBOARD_LL` hook, installed only while at least one Win chord is active; other chords through `RegisterHotKey` on the thread's window. Chords are stored in atomics (packed u32: vk + modifier bits, 0 = off), so the hook callback takes **no lock**, allocates nothing, only matches, swallows, sends the dummy key and `PostMessageW`s the window (W3). The window procedure then sends the request into the GPUI channel (never blocking: unbounded or `try_send`).
- Win+E → `Request::NewWindow { path: None }` (like Explorer: a new window each press). Global shortcut → `Request::Show` (bring forward, or open one if none).
- Changing chords: the GPUI side stores the new atomics and posts `WM_APP+n` to the window; the thread installs or removes the hook and (un)registers the hotkey there.
- Quit message: the window accepts `WM_APP+q` (`RESIDENT_QUIT`) and sends `Request::Quit` into the channel (GPUI calls `cx.quit()`). The installer uses it.
- At start: `global_shortcut::stop_agent()` closes an X3 agent (class `DiskAtlasAgent`) so the old process does not double-handle the chord.
- No `SendMessage` to other windows, no broadcast.

### Win+E (W4) and migration

- `Toggle::WinE` stops writing the registry. "Win+E opens Disk Atlas" becomes a setting (`integration.win_e`, default off) that only arms the hook chord. The `{52205fd8-…}\shell\opennewwindow` redirect is never written again.
- One-time migration at resident start (background thread): if the WinE record file exists or the redirect value is ours, run the existing `os::disable(Toggle::WinE)` (restores exactly from the record), and set `integration.win_e = true` to keep the user's choice. Idempotent.
- Old Run value `DiskAtlasAgent` (`--agent --chord …`): remove it through `set_agent(None)` (its record restores what was there), and, if "Start with Windows" is on, write the new value. The chord itself already lives in the settings file (`GLOBAL_SHORTCUT`); the resident hook arms it from there.
- Settings' global shortcut row no longer spawns or stops an agent or writes a Run value: it sets the setting and updates the resident's chords.

### Start with Windows (W2)

- Run value: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, name **`DiskAtlas`**, data `"<exe>" --background`. "Ours" = a REG_SZ whose text contains ` --background` (the installer's exe path and a dev build's differ). No undo record: the value name is ours.
- Settings › General: toggle "Start with Windows and keep running in the background" (setting `general.resident`, default on). On: write the Run value, resident. Off: delete the Run value if ours, and the last window's close quits. Help text says Win+E and the global shortcut work only while Disk Atlas runs.
- Settings › General: a "Quit Disk Atlas" button. Confirmation (same pattern as `confirm_reset_all`): "Quit Disk Atlas? Indexing stops, and Win+E and the global shortcut do nothing until you start Disk Atlas again." Confirm → `cx.quit()`.

### Installer (`crates/installer`)

- Install: write the `DiskAtlas` Run value for the installing user (the installed exe, `--background`); remove the legacy `DiskAtlasAgent` value if it holds `--agent`. Uninstall: remove both if ours.
- Before overwriting or deleting the exe: post `RESIDENT_QUIT` to the `DiskAtlasResident` window (and `WM_CLOSE` to an X3 `DiskAtlasAgent` window), then wait up to 5 s for the windows to go, then proceed (the existing "still running" error stays as the fallback).
- After install (when the box to launch is ticked or always for the resident): start `"<exe>" --background` so Win+E works without signing out. Do not open a window unless the installer already does.

## S1 status

- [x] Design (above)
- [x] Build, app side (opus-engineer, 40de047): `lifecycle.rs` (keeper, settings sync, migration), `platform/resident.rs` (hotkey thread, `WINDOW_CLASS = "DiskAtlasResident"`, `RESIDENT_QUIT = 0x8003`), `Request::Wake`/`Quit`, async channel (new dep `async-channel 2.5`, already in the lock via gpui), Settings Quit + resident toggle, agent process retired. Smoke-tested: `--background` stays alive windowless; a second launch opens a window in it; closing it leaves the process.
- [x] Lead fix: the startup sync no longer writes the Run value (only the Settings toggle does), so a dev build never replaces the installer's entry.
- [ ] Build, installer side (Installer subsection above): next brief to opus-engineer.
- [~] Opus review of `unsafe`: `resident.rs` `hook_proc` (477–512) **accepted**. Still to review: `resident.rs` 265, 311, 316, 331, 334, 341, 354, 360, 370, 412–437, 465, 497–557; `global_shortcut.rs` 189, 197.
- [ ] Not yet exercised: Win+E and the global shortcut pressed for real, foreground activation after a hook trigger.
- Builder deviations (accepted for now; check at review): Win+E is a General setting row (the integration toggle is gone); `--background` with `general.resident` off quits at once; the hotkey thread runs in every primary non-picker process; a `RegisterHotKey` failure shows under the shortcut row after ~300 ms. A Win+E redirect pointing at a differently named exe is not migrated.
- [ ] Probe: `tools/window-probe/probe.ps1`, the resident never hung, CPM and Seelen responsive
- [ ] Checkpoint ◆ (fmt, clippy, workspace tests, light+dark screenshots of Settings › General, fast-forward)

## Julian's items

S1 addresses items 26 (lifecycle), 28 and 31.

## Notes for other branches

- `lumen-select` (eac4d7c, on the main checkout, not on `dev`) also edits `main.rs` and `single_instance.rs` (`--select <file>`). Expect a conflict when it meets this lane; S1's request channel and `Request` enum are the side to keep, with `--select` re-added on top.
