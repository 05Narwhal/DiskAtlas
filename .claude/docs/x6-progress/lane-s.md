# Lane S progress (X6)

## `unsafe` reviews for other lanes

- L1, `crates/app/src/platform/hover_guard.rs` module `win32` (commit `cde2f04` on `x6-l-chrome`): **accepted** (S1, 2026-11-25). `GetCursorPos` writes one aligned local and `WindowFromPoint` takes the point by value; called outside `cx.update`, so the hit test it sends finds nothing of GPUI's borrowed. `PostMessageW` runs only inside `cx.update`, which succeeds only while the GPUI window, and so its HWND, is alive, so a reused handle value cannot get the move. Lane L may fast-forward `dev`.

## S1 (2026-11-25): done

Item 1 *R* (Win+E with Seelen UI). Cause and fix in the spec's "Changes during build" (S1 line). In short: Seelen opens its menu when the Windows key goes up with nothing else seen since it went down; our hook swallowed E without passing it down the hook chain, so Seelen saw a lone Win. The hook now calls `CallNextHookEx` for every key it swallows and still returns 1 (`resident.rs`, `swallow`). The `unsafe` (one `CallNextHookEx` with the system's own arguments) was reviewed in-session.

Seen here: a scratch hook replaying ours on marked injected keys (Seelen takes injected keys, our real hook does not), Seelen 2.8.11 running: the X5 way opens Seelen's "Apps Menu" (1 of 1), the fix opens nothing (2 of 2). The script waits for 4 s of idle input and skips when Julian is typing. Not seen: a real keyboard on the real hook.

For Julian (real keyboard, the dev build or the installed build after the merge, Win+E switched on in Settings › Keyboard):
1. Seelen running: Win+E pressed fast (tap), then slowly (hold Win, wait a second, E, wait, let go). Each opens one Disk Atlas window and no start menu (neither Seelen's nor Windows').
2. Seelen running: Win+Shift+E, fast and slow. Same.
3. Seelen running: a lone Win tap still opens Seelen's menu.
4. Quit Seelen (tray › Quit), then 1 to 3 again: lone Win opens Windows' Start, the chords open Disk Atlas only.
5. The taskbar's File Explorer button opens File Explorer (not Disk Atlas).
6. Hold Win+E for two seconds: one window, not one per key repeat.

Surprises:
- Seelen's hook library (`win-hotkeys`, Seelen's fork) never checks `LLKHF_INJECTED`, so injected keys reach it. That made the replay possible.
- Low-level hooks run newest first: a program started after Disk Atlas sees keys before us and was never affected, so the bug depends on start order.

Next: S2.
