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

## S2 session 2 (2026-11-25): measured, cause not yet found

Julian allowed PresentMon (2.6.0, Intel-signed, `gh release download` into the session scratchpad; not in the repo). Tools: `tools/frame-probe/present.ps1` (starts the app, PresentMon on its pid, phases windowed / full screen / pointer / paused with QPC marks; `-Ffmpeg` adds a `ddagrab` screen capture of the Quick Look centre with `mpdecimate`, `-Orbit` drags instead of holding still for a GLB) and `analyze.ps1` (per swap chain and phase; on-screen distinct frames in vblanks). Results: `s2-probe2.txt`. Clips: 1080p `testsrc2` H.264 at 24 and 60 fps, 60 s, made with the dev ffmpeg (regenerate; scratchpad is per session).

**Measured** (release build unless said):
- **No promotion, ever.** Every present of both windows, windowed and full screen, debug and release, is `Composed: Flip`, zero mode changes. The independent-flip hypothesis of Z8 is **ruled out** as far as PresentMon sees.
- **The main window presents 60/s nonstop** from launch to quit: while Quick Look plays in front of it, in full screen over it, and with everything paused (`…9640` in `s2-probe2.txt`). Something animates there continuously. Not yet found what (indexing glow? hover guard? a fade that never settles?).
- **Quick Look presents too few and uneven frames:** windowed 32.9/s, full screen **22.9/s, below the clip's 24 fps**; intervals sit on vsync multiples (16/33/50 ms), GPU 2–3.5 ms a frame, `Present` call 0.1 ms. So frames go missing before `Present`, in the app or GPUI, not in the GPU.
- **On screen** (ddagrab): windowed 24.0 distinct frames/s (cadence 2v/3v with some 1v/4v); **full screen 8.7/s with freezes of 23–85 vblanks (0.4–1.4 s)**. The debug build: 8.1/s, same freezes. This is the choppiness, reproduced. Caveat: while ddagrab runs, PresentMon sees only 1–3 presents/s from either window, so capture and trace must be read from separate runs.
- PresentMon reports Quick Look's presents as not displayed (`MsUntilDisplayed` NA for ~99 %) while the main window's are tracked. Unexplained; both windows use `theme::window_background` (`Blurred` with glass on).
- Overlay icons and flicker: not yet observed or measured this session.

Next S2 session (session 3):
1. Find what keeps the main window presenting at 60/s (`RUST_LOG` or a temporary trace of `cx.notify` / animation sources in the main window); test full-screen Quick Look with the main window minimized: does the on-screen rate recover?
2. Instrument `media_view.rs` `tick` (temporary): when each frame is taken vs its pts, and the real tick period (GPUI timers on Windows may run at the 15.6 ms system tick, not 8 ms). Find where full screen loses frames and makes the 0.4–1.4 s freezes. Same with glass off (`Opaque` background).
3. Then write the cause line in the spec's "Changes during build" and fix. Candidate (a) still stands: while full-screen media plays, one present per video frame on a steady cadence, no off-beat repaints. Candidate (b) (one pixel short of the monitor) is now unlikely to matter, since nothing is promoted. A fix inside GPUI means stop and ask.
4. GLB orbit trace (`-Orbit`), and the 60 fps clip.
5. Steps for Julian by eye (G-SYNC on, overlay on): 24, 30 and 60 fps clips windowed and full screen; full-screen pause and resume; moving the mouse to show the controls; GLB orbit; whether the overlay's Instant Replay and mic icons still pop up.

Ask for Julian: the display reports 60 Hz (`EnumDisplaySettings`). If the G-SYNC panel is meant to run faster, set it in Windows display settings; it changes what "smooth" can be.
