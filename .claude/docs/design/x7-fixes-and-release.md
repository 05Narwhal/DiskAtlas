# X7: the last fixes before the beta, and the open-source release

Written by the Opus lead on 2026-11-25 from Julian's hand-check of X6. Plan, rules and the start prompt: `../x7-lanes.md` (one session, units U1 to U6; the lane labels below only group the sections).

Versions: the code is **v26.0.1-alpha** now. When Julian confirms every bug below is gone, it becomes **v26.1.0-beta**, the first public open-source release. No session bumps the version, tags or pushes before he says so.

## §0 Julian's X6 results (2026-11-25)

- Almost every X6 item checks out by hand. Four findings remain, listed below.
- **S2 (X6 item 8) reopened:** in full screen the flicker and the overlay notices are no longer reported, but the one-pixel strip at the bottom shows his wallpaper (item 3), and the video is still choppy and tears (item 4).
- Images: `shots/x7/julian-details-overflow.png` (item 2) if saved; otherwise the description in item 2 is enough.

## §1 Quick Look (lane P)

### Item 1: the skip graphic (replaces X6 item 9's ripple)

Now: a circle with chevrons on the side of the video (`views/media_view.rs`, `skip_ripple`). Julian wants it far cleaner and more animated: **no circle, no disc, no backdrop shape. Just bigger chevrons, animated, modern and minimal.**

- Three chevrons (`›››` forward on the right third, `‹‹‹` back on the left third), vertically centred, each about 1.5x the current glyph size, drawn as vector paths or the icon font (not text glyphs with a font fallback).
- Animation: the chevrons light up one after another in the skip direction (a run of about 120 ms per chevron, the next starting before the last ends), with a small travel of a few px in the direction of the skip. Under them, small and quiet, the running total "10 s" (adds up on repeated presses, as now).
- Repeated presses restart the run without a jump; the graphic stays while presses keep coming and fades out about half a second after the last.
- Contrast on any picture without a shape behind: a soft shadow on the chevrons (theme token), white at most the theme's on-media text colour.
- Durations from `theme::motion`; reduced motion: the chevrons appear at full strength together, no travel, and fade.
- Done when: a dark screenshot of each direction mid-run, and the existing ripple test rewritten for the new timing.

### Item 2: Details tab text runs off the panel in full screen

Seen: the Details tab of Quick Look in full screen, a long file name ("Pegasus 3 2026 1080p Chinese WEB-D…") runs past the panel's right edge, cut by the edge with no ellipsis. Likely in every narrow case, not only in full screen.

- Every value in the Details tab stays inside the panel: the value column takes the rest of the row (`flex_1`, `min_w_0`) and **wraps**; a name or path breaks anywhere when a word does not fit. Labels never wrap or shrink.
- Check the other sections in the same panel (Extended attributes, On disk) and the Properties window, which shares the facts (`state/facts.rs`, `state/properties.rs`): same rule.
- Done when: dark screenshots of the Details tab in full screen and in the narrowest Quick Look window with that long name, nothing past the edge.

## §2 Full screen and video (lane S, reopens X6 S2)

### Item 3: the one-pixel strip at the bottom of full screen

Cause, known: X6 S2 made the full-screen Quick Look window one pixel short of the monitor (`platform/fullscreen.rs`), so Windows does not count it as a full-screen app (that fixed the flicker and the NVIDIA overlay notices). The bottom row shows whatever is behind: Julian's wallpaper.

Fix to try first: **a black backdrop window.** While Quick Look is in full screen, a plain Win32 popup (no GPUI, black brush, `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, no taskbar button, never focused, no swap chain) covers the monitor exactly and sits directly below the Quick Look window in Z-order. Created on entering full screen, destroyed on leaving, on the window closing, and when the app quits. `unsafe` Win32 in our code, reviewed in-session with `// SAFETY:` comments.

Checks: `SHQueryUserNotificationState` stays 5 in full screen (the backdrop is never foreground); no Windows taskbar or Seelen bar over it; a full-screen capture shows the bottom row black; Alt+Tab and Win+D do not leave the backdrop behind; leaving full screen leaves no black window. If the backdrop itself makes the state 2 or brings the overlay notices back, stop and ask Julian: the choice is then the strip or the overlay.

### Item 4: video choppy, and tearing, windowed and full screen

Julian, 2026-11-25: on `X:\Documents\Videos\Video tekmovanje konec 1.mp4` (H.264 1920x1080, progressive, 30/1 fps, 9.4 Mb/s, plus an unknown data stream), movement in Quick Look is choppy and **the picture splits into horizontal bands shifted against each other while things move**: tearing. **Windowed and full screen both.** His display runs G-SYNC with the NVIDIA overlay on, and reports 60 Hz.

Known from X6 S2: GPUI 0.2.2 presents with `Present(0, 0)` (sync interval 0, no `ALLOW_TEARING`) on a `FLIP_SEQUENTIAL` swap chain (`gpui-0.2.2/src/platform/windows/directx_renderer.rs:205`, `:1040`); PresentMon saw every present as `Composed: Flip`; the main window presents 60/s nonstop; Quick Look presented 32.9/s windowed on a 24 fps clip; each frame is a new `RenderImage` (`media_view.rs` `tick`), the old one dropped through `cx.defer`. A composed swap chain cannot tear at scan-out, so either the driver is not composing (G-SYNC's windowed mode takes the window over, and PresentMon cannot see it), or the band is in the picture itself.

Cause first, one line under "Changes during build" before any fix:
1. **Is the band in the picture?** Capture frames of the playing window with `PrintWindow` and with `ddagrab` and look for a row where the picture jumps (a script that compares each row with the same row of the previous and the next decoded frame). Bands in the capture mean the app or GPUI: check atlas tile reuse between the dropped and the new frame, and whether the two windows share one device and atlas.
2. **If not in the capture, it is at scan-out:** ask Julian (notification) to play the same file windowed in another player (`ffplay` from the dev ffmpeg, Films & TV) and to try G-SYNC set to "full screen only" once. Tearing only in Disk Atlas under G-SYNC windowed mode points at sync interval 0.
3. **Choppiness:** trace with `tools/frame-probe` on this file (30 fps on 60 Hz should be an even 2-vblank cadence): presents per second of Quick Look, interval spread, and whether the main window's nonstop 60/s presents (X6 S2, still unexplained) compete. Stop the main window's needless redraws if they are ours.

Fixes allowed in our code: a steady present cadence while video plays (one notify per due frame, no off-beat repaints), stopping the main window's needless frames, reusing one texture per video instead of a new `RenderImage` per frame if GPUI allows it from outside. **A fix inside GPUI (sync interval 1 or a waitable swap chain) is stop-and-ask: Julian decides on a vendored, patched GPUI.**

Done when: the cause line is written, the fix (or the stop-and-ask) is in, the probe shows an even cadence on this file, and Julian's eye steps are in `x7-progress/hand-check.md`.

## §3 The open-source release (lane R)

Much is already there: `README.md`, `LICENSE` (GPL-3.0-or-later), `CONTRIBUTING.md`, `CONTRIBUTORS.md`, `SECURITY.md`, `THIRD-PARTY.md`, `.github/ISSUE_TEMPLATE/`, `.github/workflows/ci.yml` (fmt, check on three OSes, clippy and tests on Windows, fuzz on Mondays), `.github/workflows/release.yml` (**Windows installer only**), `tools/package-windows.ps1`, `tools/release/export.ps1` and `denylist.txt` (the clean public copy), `packaging/linux/` (portal and polkit files). Audit it, then finish it, for **all platforms in full**:

1. **Release workflow for every platform** on a `v*` tag, the tag checked against the workspace version: Windows x64 (and arm64 if it builds) installer plus portable zip; macOS arm64 and x64 (or universal) `.app` in a `.dmg`, unsigned unless secrets exist, the README saying how to open an unsigned app; Linux x64 AppImage and `.tar.gz` (and `.deb` if cheap), with the `packaging/linux` files installed where they belong. SHA-256 checksums for everything; one draft GitHub release holding all of it, with notes from `CHANGELOG.md`. ffmpeg: as the Windows installer does now (check `package-windows.ps1`), the licence notes in `THIRD-PARTY.md` cover what ships.
2. **CI**: clippy and tests on Linux and macOS too, not only Windows; cache; the pinned toolchain.
3. **Docs**: README for a stranger (what it is, screenshots from `shots/` that show the current UI in both themes, install per platform, build from source, the formats table with read/write status, the write-safety rule, licence); `CHANGELOG.md` with a `26.1.0-beta` section (unreleased until Julian confirms); `CODE_OF_CONDUCT.md` if missing; a pull request template; `CONTRIBUTING.md` checked against the real commands.
4. **The export**: run `tools/release/export.ps1` into the scratchpad and check the public copy holds no `.claude/`, `graphify-out/`, `shots/` personal captures, test files with Julian's paths or names, secrets, or files over 50 MB; extend `denylist.txt` for anything found. The atlas crates (rule 10) are publishable in the copy (README, licence, metadata), not published.
5. **The version bump is a script, not an edit:** `tools/release/bump.ps1 26.1.0-beta` updates the workspace version, the lock file and the changelog date. Lane R writes and dry-runs it; it is **run when Julian confirms**.
6. Not done by lane R: pushing, creating the GitHub repository or remotes, tagging, publishing crates. Those are Julian's, with a short checklist at the end of `x7-progress/lane-r.md`.

Done when: `actionlint` (or a careful read if it cannot run) passes on both workflows; the Linux and macOS packaging steps are run as far as this PC can (WSL for Linux; macOS only in CI, so say so plainly); the export is clean; the checklist for Julian is written.

## Changes during build

(Each lane adds its cause lines and small decisions here.)

- **U1, item 1 (2026-11-25):** the skip graphic is three `icon::CHEVRON` paths with no shape behind, on the third of the picture skipped toward: 15 x 24 px (1.5x), 120 ms pulse, 80 ms stagger, a lit chevron moves up to 4 px the way of the skip, the count in `text::SMALL` at 80 % `on_mark`. The shadow is four offset copies in the new `Colors::media_shadow()` token (the subtitles' technique; GPUI 0.2.2 has no blur on an svg). A repeated press keeps the run before it dimming under the new one (`Skip::before`) and rises from the opacity it had (`MEDIA_SKIP_RISE`, 80 ms), so nothing jumps. `MEDIA_SKIP_SIZE` and `MEDIA_SKIP_INSET` are gone with the circle.
- **U1, item 2, cause:** the Details rows were laid out by `uniform_list` as roots with no width; taffy sizes a single-line flex root to its content, so a long value made the row wider than the panel and the panel's `overflow_hidden` cut it before the `…`. Also, in GPUI 0.2.2 `truncate()` (no-wrap) keeps the text's first measure, taken with unconstrained width inside a flex row, so even a correctly sized box clips with no ellipsis (seen on the Properties header).
- **U1, item 2, fix:** the Details tab is a `list()` (virtualized, rows of their own height) with `w_full` rows; a value is `flex_1` + `min_w_0` and wraps (GPUI breaks inside a word that does not fit); labels keep `flex_none` and their width. The Properties header lets the name wrap and grows from its 96 px (`min_h`); its fact rows already wrapped.
- **U1, seen and not fixed (same GPUI truncate cause, outside items 1 and 2):** the context menu's "Compress to “<long name>…”" row, the Properties window's title bar, and the narrow Quick Look header's meta line are clipped with no `…`. In full screen with the Details *tab* chosen, the tab's own page also shows under the top bar beside the Details glass.
- **U2, item 3 (2026-11-25), measured:** a backdrop as large as the monitor made `SHQueryUserNotificationState` 2 again, even with Disk Atlas's main window or the desktop in the foreground: Windows counts any window that covers the monitor, not only the foreground one. **Decision:** the backdrop covers only the monitor's bottom row (the row the short window leaves open); then the state stays 5. Same black popup otherwise (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, class brush, no GPUI), directly below its window, watched every 50 ms (Z-order, minimized, monitor, Keep on top), destroyed on leaving full screen, on `close_window`, and by the watch when the window is gone. It serves the main window's F11 too, since both go through `platform::fullscreen::toggle`. Win+D does not minimize a full-screen GPUI window (no minimize box); the desktop comes over both, with no black left.
- **U3, item 4, step 1 (2026-11-25), cause, tearing:** the band is **not in the composed picture**. `tools/frame-probe/tear.ps1` grabbed a 256 px strip of the playing Quick Look window with ddagrab (Desktop Duplication, raw BGRA, 60/s, 6 s) on the release build, windowed and full screen, on a stream-copied cut of Julian's file from 155 s (the first 150 s are nearly still; the data stream is dropped by the cut, video and audio unchanged). `tear.py` found no grab whose moving rows split into an upper and a lower part from two pictures: 24 (windowed) and 22 (full screen) grabs were flagged, every one interleaved, not split, and every one a picture shown for a single vblank (partial motion, not a tear). So the tearing happens at scan-out, after DWM: step 2, Julian's eyes (G-SYNC windowed with GPUI's `Present(0, 0)` is the suspect; a fix there is inside GPUI, stop-and-ask).
- **U3, item 4, step 3, cause, choppiness (measured, fix not yet in):** the shown cadence is uneven. 30 fps content on 60 Hz should be 2 vblanks per picture; the grabs show `{1: 38, 2: 104, 3: 37}` windowed and `{1: 22, 2: 134, 3: 22}` full screen (pictures per vblank-run count, 6 s). `MediaView::tick` runs on a `background_executor().timer` that is not tied to GPUI's frame clock and takes the newest frame due *at the timer's wake*; the due times sit at a fixed phase to the vblanks, so wake jitter around that phase moves a picture one vblank early or late (a 1 next to a 3). Fix to build: decide the frame on GPUI's frame (`request_animation_frame` while playing) against the display time of the coming vblank, not on a free timer.
- **U3, item 4, step 3, second cause and the fix (2026-11-25):** the clock the frames are chosen by also moved in steps. With sound, `Player::position` was `base + consumed / rate`, and `consumed` grows by a whole device buffer (about 10 ms under WASAPI shared mode) when cpal asks for one, so a frame's due moment landed on a buffer edge, not where its time is. **Fix:** the clock runs through the last buffer (`Av::filled`, `filled_at`: it adds the time since the buffer was taken, at most the buffer's length; it never steps back, and it stops at the buffer's end when paused). `MediaView::tick` runs on GPUI's frame clock while a video plays or something fades over it (`Window::on_next_frame` chain, which GPUI runs each vblank from its `DwmFlush` thread just before the draw), and the timer only while it does not. `Cadence` picks the frame for that vblank: `lead` moves (by a tenth of the error per new frame, within half a period) until new frames become due half a vblank after their time, as far as possible from the vblank on either side.
