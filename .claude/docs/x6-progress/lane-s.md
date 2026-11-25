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

## S2 session 3 (2026-11-25): the app paints every frame; the loss is after `Present`

`unsafe` asks: none new.

**Measured** (release build, 24 fps clip, `present.ps1`; results in `s2-probe3.txt`):
- **The main window's 60/s is the storage bar's indexing sweep** (`storage_bar.rs` `sweep`, an endless `Animation::repeat()`). `DISK_ATLAS_FRAME_TRACE=1` on an idle window: 510 of 511 frames labelled `storage-sweep` (label added, kept), 5 ms CPU each. It runs as long as the drive's index is `Building`; in a worktree build C: sits at "Indexing… 0 items" forever (the disk helper is not next to the exe, so the index never moves), so the sweep never stops. With the installed build it stops when the index is done, but costs 60 frames/s until then. Z11 (lane L, L2) replaced the sweep with a pulse every 2.5 s; **for lane L:** between pulses it should request no frames; check with `DISK_ATLAS_FRAME_TRACE=1` and a label of its own (idle frames ~0/s).
- **It is not the choppiness.** A/B with `DISK_ATLAS_REDUCED_MOTION=1` (no sweep): the main window drops to ~4 presents/s, but full-screen Quick Look on screen (ddagrab) stays at 8.4 distinct frames/s with freezes of 23–86 vblanks, same as with the sweep (8.1/s).
- **The app paints every video frame in full screen.** A temporary paint probe on the video stage (one log line per paint with the frame's identity; removed again): full screen 463 distinct frames painted in 19.7 s = 23.5/s, gaps 30–60 ms, **longest 67 ms**; the player logs 48–49 frames per 2 s throughout. So nothing inside the app or GPUI's frame clock freezes; the 0.4–1.4 s freezes seen on screen happen after `Present` (DWM, the driver, G-SYNC or the overlay).
- PresentMon's "displayed" columns are not reliable for GPUI's DirectComposition swap chains here: Quick Look's presents show "displayed 0/s" in one run and normal in the next, windowed too, while the screen showed 24/s. And during ddagrab capture PresentMon loses most events. Trust paint log + ddagrab, not PresentMon's display columns.

**Not yet done:** cause line in the spec (the cause is narrowed, not found), the fix, GLB orbit, 60 fps clip, Julian's eye steps.

Next S2 session (session 4), all without a rebuild where possible (a release build takes ~11 min):
1. Window rectangle test from outside: a small PowerShell script that, after F11, `SetWindowPos`es the Quick Look window to one pixel short of the monitor (and, separately, adds `WS_EX_*`/style changes back), then ddagrab capture. If the freezes go, the cause is the driver treating a monitor-sized borderless window as a full-screen app (fits the overlay icons), and the fix is our own `SetWindowPos` after GPUI's `toggle_fullscreen` (`unsafe` Win32 in our code, reviewed in-session; no GPUI patch).
2. If not: check ddagrab itself is honest in full screen (capture the clip played full screen in another player, e.g. ffplay `-fs`, same clip).
3. Ask Julian (notification) to switch the NVIDIA overlay off once and say whether full-screen playback is smooth then: separates overlay from G-SYNC.
4. Then the cause line, the fix, GLB orbit, 60 fps clip, the eye steps for Julian (list in session 2's notes).

## S2 session 4 (2026-11-25): the freezes were a measuring error; the window counts as a full-screen app

`unsafe` asks: none new.

**Measured** (release build, `present.ps1 -Ffmpeg`, no PresentMon; `s2-probe4.txt`):
- **Full screen is smooth up to the screen.** A clip whose whole picture changes every frame (`geq` grey flash, 24 fps): windowed 23.8/s, full screen **24.1/s with a clean 3:2 cadence, no gap over 3 vblanks**. The old `testsrc2` clip in the same pipeline straight after: full screen 8.4/s with 23–85 vblank gaps. So the "freezes" of sessions 2–3 were `mpdecimate` on a centre patch that hardly changes at native size. Use the flash clip from now on (ffmpeg line in `s2-probe4.txt`).
- **Windows counts the full-screen Quick Look as a full-screen app**: `SHQueryUserNotificationState` 5 windowed, **2 (busy) in full screen**, back to 5 with the window one pixel short (`present.ps1 -Shrink`). Overlays and G-SYNC's windowed mode use this kind of check. That fits the overlay's notices; the flicker and judder would be after composition, which no capture here can see.
- Cause line written in the spec (S2, "as far as software can see it").

Not done: the fix, GLB orbit, 60 fps clip, Julian's eye steps.

Next S2 session (session 5):
1. Screenshot (dark) of full screen with the window one pixel short (`-Shrink`, then `shot.ps1 -ProcId`, before the app quits): does the Windows taskbar or Seelen's bar now sit over it, and does the 1 px strip show? If the bar shows, try one pixel short on the top edge or the window one pixel larger than the monitor in width (check `shell-state` again for each).
2. Build the fix: after GPUI's `toggle_fullscreen` into full screen, `SetWindowPos` of the Quick Look window to the chosen rectangle (`unsafe` Win32 in our code, reviewed in-session; no GPUI patch). Find the call site with `grep toggle_fullscreen crates/app`; if it is in `views/preview.rs`, keep it to one call and note it in `lane-p.md`. Check `shell-state` = 5 in full screen, the flash clip still 24/s, a dark screenshot.
3. GLB orbit (`-Orbit`) and a 60 fps flash clip, screen capture only.
4. Eye steps for Julian (G-SYNC on, overlay on), before and after the fix: 24, 30, 60 fps clips windowed and full screen; pause and resume in full screen; moving the mouse to show the controls; GLB orbit; whether the overlay's Instant Replay and mic notices still pop up. If the fix does not settle it by eye: once with the NVIDIA overlay off, once with G-SYNC set to "full screen only", to separate the two.

Ask for Julian (still open): the display reports 60 Hz. If the G-SYNC panel is meant to run faster, set it in Windows display settings.

## S2 session 5 (2026-11-25): fix built and measured; waits for Julian's eyes

`unsafe` asks: none new from P or L. Own `unsafe` (`platform/fullscreen.rs`: `GetWindowRect`, `MonitorFromWindow`, `GetMonitorInfoW`, `SetWindowPos` on the window's own handle inside `cx.update`): reviewed in-session, accepted.

- Rectangles tried (`s2-probe5.txt`): one pixel short on any edge makes `shell-state` 5; equal to or larger than the monitor is 2. No taskbar or Seelen bar over the window in any of them; a short edge shows a 1 px row of what is behind. Bottom chosen.
- Fix: `platform::fullscreen::toggle` for all five full-screen call sites. After the fix, release build: full screen 0,0,1920,1079, `shell-state` 5, flash clip 23.9/s on screen (windowed 23.8/s). Screenshot `shots/x6/s2-fullscreen-short.png` (main checkout).
- `present.ps1` now focuses Quick Look before F11 (Julian was typing; the key went elsewhere twice).
- Not done: GLB orbit trace and the 60 fps clip (screen capture cannot see the flicker anyway; Julian's eyes decide).

For Julian (G-SYNC on, NVIDIA overlay on; the dev build: `cargo run --release -p disk-atlas`, or the installed build after the merge). Open a video in Quick Look, F11:
1. 24, 30 and 60 fps videos, full screen: smooth? Any flicker (brightness pumping)? Do the overlay's Instant Replay or mic notices appear?
2. Pause and resume in full screen; move the mouse to show the controls and let them fade: any flicker or notice?
3. A GLB model in full screen, drag to orbit: smooth?
4. The very bottom row of the screen: is the 1 px line noticeable?
5. Compare with the old behaviour: start with `DISK_ATLAS_FULLSCREEN_EXACT=1` set (PowerShell: `$env:DISK_ATLAS_FULLSCREEN_EXACT=1; cargo run --release -p disk-atlas`) and repeat 1 to 3.
6. If it still flickers: once with the NVIDIA overlay off, once with G-SYNC on "full screen only", to tell the two apart.

Still open for Julian: the display reports 60 Hz. If the G-SYNC panel can run faster, set it in Windows display settings.

S2 status: code done; the unit closes when Julian reports on the steps above (a bad report reopens it). Lane S has no unit left.
