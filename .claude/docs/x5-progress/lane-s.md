# X5 lane S progress

Worktree `.worktrees/x5-s`, branch `x5-s-system` (created 2026-11-24 from `dev` 221d1ce).

## S1 (2026-11-24, Opus): Win+E, Win+Shift+E, Ctrl+C — items 7 *R*, 8, 21 *R*

Start-of-session `unsafe` review: first X5 session; no asks from P, L or K yet.

Done:
- **Item 7 (Win+E opens Start too).** Cause and fix in the spec's "Changes during build". `platform/resident.rs`: after a hook chord fires, the hook swallows the real Windows key-up and injects mask key (`0xE8`) down, up, then the Windows key-up (`KEYEVENTF_EXTENDEDKEY`) in one `SendInput`. The mask at E's key-down is gone. If `SendInput` is refused, a plain Win key-up is injected so the key is never left down. `unsafe` reviewed in-session: two `SendInput` calls on stack arrays of valid `INPUT`s; accepted.
- **Item 8 (default global shortcut).** `global_shortcut::DEFAULT_CHORD = "cmd-shift-e"` (Win+Shift+E, in `chord_of`'s Windows spelling) fills a missing or invalid `system.global_shortcut` (`chord_or_default`). Lifecycle arms it always; it goes through the hook (it has Win), so it gets the Start mask too. The shortcut now opens a **new window** (was: bring forward). Settings row: shows "Shift+Win+E", "Clear" became "Reset" (only when rebound), the help text says "Opens a new Disk Atlas window…", a refused `RegisterHotKey` chord falls back to the default with "In use by another app. Back to the default; try another." Screenshot: `shots/x5/s1-shortcut-dark.png`.
- **Item 21 (Ctrl+C on a dev run).** `platform/console.rs::stop_on_ctrl_c_in_dev_runs` (debug builds only): joins the parent console when there is one and installs a control handler that flushes settings and exits 130 on Ctrl+C, Ctrl+Break or the terminal closing. Called first thing in `main`. Release builds and launches without a console are untouched.
- Checks: `cargo check -p disk-atlas`, `cargo clippy -p disk-atlas -- -D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas -- global_shortcut resident console` 14 passed (one new test for the default chord).

Left:
- **macOS and Linux (X11) registration of the default chord through `global-hotkey`** (Y5) is not built: neither target can be compiled or run from this Windows machine. Needs a session with a Mac/Linux box or CI (K4's CI compile-check could carry it). Off Windows the Settings row still shows "bind this command". Wayland note ("global shortcuts are not available") belongs with it.
- Ctrl+C not exercised here (needs a real terminal Ctrl+C); hand-check below.

Hand-check for Julian (real keyboard; injected keys are skipped by the hook):
1. `cargo run -p disk-atlas` from a terminal, with Settings › General "Win+E opens Disk Atlas" on. Press Win+E several times, quickly and slowly, releasing Win before E and after E: a new Disk Atlas window each time, **Start never opens**. A lone Win tap afterwards still opens Start.
2. Win+Shift+E with no shortcut set: a new window, no Start. Settings › General shows "Shift+Win+E" under Global shortcut; Change… to Ctrl+Alt+D works and shows Reset; Reset returns to Shift+Win+E.
3. In the terminal of step 1, press Ctrl+C: the app (windows and background part) ends and the prompt returns. Check Task Manager shows no `disk-atlas.exe`.

Asks for other lanes: none.

Surprises: `keybinds::display` cannot show `platform-…` chords (GPUI's `Keystroke::parse` rejects it); the default had to be written `cmd-shift-e`, as `chord_of` writes Win on Windows.

Checkpoint: rebased on `dev`, `dev` fast-forwarded to the S1 commit.

Next: S2 (indexing that never starts; C: without storage parts), Opus / high.
