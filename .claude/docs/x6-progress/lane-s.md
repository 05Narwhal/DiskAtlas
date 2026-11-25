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

## S2 (2026-11-25): measuring, not done (session 1 of S2)

`unsafe` asks: none new (lane L's only one, L1, accepted above; P and L3 add none).

**Measured** (`tools/frame-probe/probe.ps1`, results in `s2-probe1.txt`; dev build, a 60 s 1080p 24 fps `testsrc2` H.264 made with the dev ffmpeg, Quick Look opened with Home + Space, F11 for full screen, keys only after 4 s of idle input):
- The display runs at **60 Hz** (`EnumDisplaySettings`, one 1920×1080 monitor). Ask Julian whether that is meant (a G-SYNC panel is usually 144 Hz or more); VRR at a 60 Hz ceiling leaves little room.
- **`DwmFlush`**, the wait GPUI's frame clock (`gpui-0.2.2/src/platform/windows/vsync.rs`) blocks on, keeps a steady 16.67 ms in every state: desktop, windowed playing, full screen playing, full screen paused (p95 at most 18.2 ms, max 25.7 ms windowed, 18.6 ms full screen). **Ruled out:** GPUI's clock stalling or going irregular in full screen.
- **The player** takes frames at 24.0 fps in both modes (log `media: frames shown`, 48 per 2 s, prep 4–14 µs). **Ruled out:** decode or upload starving in full screen.
- So the defect is after `Present`: how the full-screen window's presents reach the panel.

**What GPUI does** (source read): one DirectComposition swap chain, `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`, `Present(0, 0)` (sync interval 0, no tearing flag) from the frame clock, only on frames with a change. Full screen (`toggle_fullscreen`) strips the frame styles and sets the window to exactly the monitor rectangle. That makes it a candidate for independent flip, where G-SYNC drives the panel from our presents. Our presents are irregular: the 8 ms player tick plus repaints for the progress mark (1000 steps per duration), the clock and the cue keys, which do not line up with video frames. Still the hypothesis, **not measured**: whether the window is promoted, and whether it drops in and out (the overlay icons).

**Blocked on a tool.** I tried to download PresentMon 2.6.0 (Intel, MIT, a console exe, not a dependency) into the scratchpad. The session's permission check refused it. Julian is in Performance Log Users, so PresentMon needs no admin. Its `PresentMode` column (Composed Flip vs Hardware: Independent Flip) and display times answer the open question directly. The built-in fallback is `logman` with Microsoft-Windows-DxgKrnl plus `tracerpt`: no download, but slower to decode.

Next S2 session:
1. Julian allows PresentMon, or downloads it himself to a path he gives. Without it, the `logman` route.
2. Trace windowed vs full screen, video and a GLB (orbit by drag): present mode, the intervals between presents and between displayed frames, mode changes over time.
3. Write the cause line in the spec, then fix. Candidates, best first: (a) while full-screen media plays, present on a steady cadence aligned to video frames, with no off-beat repaints (the progress mark and clock repaint only on a video-frame tick); (b) keep the window from being promoted (e.g. one pixel short of the monitor rectangle) if (a) does not stop the overlay popping. Both stay in our code. A fix inside GPUI means stop and ask.
4. Steps for Julian by eye (G-SYNC on, overlay on): 24, 30 and 60 fps clips windowed and full screen; full-screen pause and resume; moving the mouse to show the controls; GLB orbit.
