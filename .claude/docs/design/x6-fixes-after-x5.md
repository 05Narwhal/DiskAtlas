# X6. Fixes after X5: Seelen, fullscreen, Quick Look polish

Written by the Opus lead on 2026-11-24 from Julian's list after testing X5 (11 items, 6 screenshots), with his answers to fourteen questions. This is the spec. The work plan (lanes, sessions, hand-off rules, start prompts) is `.claude/docs/x6-lanes.md`. Read only the sections your unit names, and always §0.

**Intent.** Close what X5 left visibly broken on Julian's own machine (Win+E opening Seelen's start menu, hover that stays on the title-bar buttons, a volume slider that drops off too fast, fullscreen that flickers under G-SYNC and plays choppy, MKVs that a dev run cannot decode) and polish Quick Look: the format controls reachable in fullscreen, a header that never clips, a new skip animation, loading feedback for thumbnails, and a calmer indexing glow.

**Non-goals.** Anything from the X5 release work (publishing, export, README screenshot: still Julian's). macOS and Linux behaviour beyond compiling. Patching GPUI (stop and ask). Bundling ffmpeg into the repository.

**Anti-goals.** Win+E opening Disk Atlas **and** any start menu (Windows' or Seelen's). Bringing back the X3 registry redirect if it again catches the taskbar's Explorer button (X4 W4). A fix for flicker that is only "seen fine in a screenshot": flicker and choppiness are judged from frame timings and by Julian's eyes. **Every UI item is accepted only from a screenshot of the running build doing the thing.**

## 0. Rules for every item

1. X5 §0 holds unchanged: X4 §0 rules 1 to 3; *R* items find the cause first and write one line in "Changes during build" before any fix; lean testing (no workspace test run in a lane, `cargo check` and `cargo clippy -p <crate> -- -D warnings` on what you touched, only the tests you add or the module tests of changed code); one dark screenshot per visible change, light and dark only in the final session.
2. **This machine is Julian's machine.** Seelen UI, G-SYNC (on) and the NVIDIA overlay (on) are all present here, so items 1 and 8 can be reproduced in-session, except that the keyboard hook skips injected keys (item 1 needs a real keyboard: write the steps for Julian).
3. Julian's screenshots are in the main checkout, untracked: `X:\Documents\Coding\Projects\Desktop-Apps\Cargo\disk-atlas\shots\x6\julian-*.png` (hover-a, hover-b: minimize button stuck; fs-pdf, fs-glb: format controls under the fullscreen top bar; ql-title: clipped header; mkv: the "ffmpeg too old" notice).

Item numbers are Julian's list in order: 1 Win+E opens Seelen's start menu *R*, 2 hover that stays on *R*, 3 volume slider *R*, 4 format controls unreachable in fullscreen, 5 Quick Look title cut off, 6 iPhone "Photos" duplicates "Internal Storage", 7 thumbnail loading spinner, 8 fullscreen flicker, NVIDIA overlay icons and choppy video *R*, 9 skip animation, 10 MKVs that do not play *R*, 11 indexing glow on the storage bar, 12 sidebar entries under a disk that open to "does not exist" (added 2026-11-25, screenshot `julian-sidebar-ghosts.png`: under C: "NTFS volume" and "Recycle Bin", under X: "User S-1-5-21-…" rows beside the real "Server & Data").

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| Z1 | **Win+E opens one Disk Atlas window and nothing else, with Seelen UI running.** Cause first: read Seelen UI's keyboard handling in its source (open source, Rust; how it decides a lone Win tap: its own `WH_KEYBOARD_LL` hook, raw input, whether it ignores `LLKHF_INJECTED` events, hook order relative to ours) and reproduce with Seelen running. Then fix so that both Windows Start and Seelen see a chord, not a lone Win. Constraint: the taskbar's Explorer button keeps opening Explorer (X4 W4). If the only working fix breaks that constraint, stop and ask Julian. Win+Shift+E gets the same treatment. | Item 1. Julian: "it worked before and this didn't happen… I main Seelen". |
| Z2 | **Hover never stays on after the pointer leaves**, including the caption buttons (min, max, close) and the settings gear in the title bar, which Julian saw stick. The X5 `hover_guard` fires only when GPUI clears `is_window_hovered`; find why it does not for the title-bar area (hypothesis: the caption buttons answer `WM_NCHITTEST` with `HTMINBUTTON`/`HTMAXBUTTON`/`HTCLOSE` for Snap Layouts, so the pointer there produces non-client messages and leaving from there sends `WM_NCMOUSELEAVE`, which GPUI 0.2.2 may not handle). Check against GPUI's source before fixing. | Item 2 *R*, screenshots hover-a/b. |
| Z3 | **Volume: equal loudness steps.** Slider position *p* in 0..1 maps to gain = *p*^(5/3) (Stevens' power law: perceived loudness ∝ amplitude^0.6, so loudness is linear in *p*; halfway = half as loud, −10 dB). *p* = 0 is mute. Stored as the slider position, as now (existing settings keep their meaning). Replaces X5 Y10's 60 dB curve. Make sure the gain is applied once (not squared by a second volume stage). | Item 3 *R*, Julian chose it. |
| Z4 | **Format controls live in the fullscreen top bar.** In fullscreen, every format's own toolbar (PDF zoom/Width/Page/Find, 3D Reset view/Shaded/Wireframe, and any other viewer with controls: image, text find, Office, archive) moves into the top bar between the title block and Details, and fades in and out with the bar. Nothing is drawn under the bar. When space runs short, the title shrinks first (Z5), then the format controls. Windowed layout unchanged. | Item 4, Julian chose it. Screenshots fs-pdf, fs-glb. |
| Z5 | **Quick Look header: middle ellipsis, buttons never clip.** The file name truncates in the middle (start and the end with the extension stay), the full name shows in a tooltip, and every button on the right keeps its full width (no flex shrink). Applies to the windowed header and the fullscreen bar. | Item 5, Julian chose it. Screenshot ql-title. |
| Z6 | **iPhone: no "Photos" entry.** The device shows "Internal Storage" and "Apps" only (Photos opened `/DCIM`, which Internal Storage already shows). Remove the entry and its special case in `state/sources.rs`. | Item 6. |
| Z7 | **Thumbnail loading feedback.** (a) Each tile or row whose thumbnail is being made shows a small, quiet spinner in the icon's corner, after a 150 ms delay (cache hits never flash), crossfading into the thumbnail; only for files that can get a thumbnail. (b) While a batch runs, the status bar reads "Generating thumbnails… 12 of 40" and clears when done. Reduced motion: a static indicator, no spin. | Item 7, Julian chose both. |
| Z8 | **Fullscreen without flicker, smooth video.** Julian: windowed playback is smooth; fullscreen flickers, the NVIDIA overlay's Instant Replay and mic icons pop up repeatedly, and motion is choppy, for video and 3D. His setup: G-SYNC on (windowed mode too, as far as known), NVIDIA overlay on. Hypothesis: a borderless window exactly covering the monitor is promoted to independent flip / treated as a fullscreen game by the driver, and changes in presentation (controls fading, cursor hiding, idle frames between video frames) make it drop in and out of that mode (overlay icons each time) while VRR follows the irregular present rate (flicker, judder). Cause first, by measurement: present timestamps vs video frame times windowed and fullscreen, and what toggles the overlay. Candidate fixes: a steady present cadence while fullscreen media plays; keeping the fullscreen window from being promoted (e.g. not exactly the monitor rectangle, or the presentation flags GPUI exposes). A fix that needs GPUI patched: stop and ask. | Item 8 *R*. |
| Z9 | **Skip animation: side ripple.** On ← / →, on the side skipped toward (left for back, right for forward, vertically centred, inset from the edge): a soft glass circle (top bar's glass) with three chevrons lighting one after another in the skip direction (staggered ~80 ms) and "5 s" under them. Repeated presses stack ("10 s", "15 s") and restart the chevron run; the badge fades out ~500 ms after the last press. Durations from `theme::motion`. Reduced motion: static chevrons, fade only. Replaces X5's centred "⟲ 5" badge. | Item 9, Julian chose it. |
| Z10 | **Dev runs decode everything the installed app does.** Cause (found by the lead, 2026-11-24): this PC has no current ffmpeg; the only one is the 2013 `N-55702` build in Python's `Scripts` folder, which plays H.264 only. The installer bundles ffmpeg 9.1 beside the exe, but `cargo run` has none, so dev runs fall back to the 2013 build (X5 P1 tested with a 9.1 that existed only in a scratch folder). Fix: `tools/dev-setup.ps1` downloads the same pinned ffmpeg 9.1 essentials build `tools/package-windows.ps1` uses (one shared definition of URL and checksum) into `%LOCALAPPDATA%\DiskAtlas\ffmpeg`, which `media::ffmpeg::locate` already searches before `PATH`. Then check the first four folders of Julian's "Movies to watch" play in a dev run, and say in the hand-check how to test (run the script once, or test the installed build). | Item 10 *R*, Julian chose the script. Not a bug of the installed app. |
| Z11 | **Indexing glow.** The bar holds still while indexing; every ~2.5 s a soft narrow highlight (~15 % of the bar's width, theme accent at low alpha) runs left to right across the **uncounted part only** in ~900 ms, then pauses. Category segments still grow in as sizes arrive; the glow fades out when done. Replaces the X5 L1 continuous sweep. Reduced motion: no glow. | Item 11, Julian chose it. |
| Z12 | **The sidebar shows only entries that open.** Cause first: find where the rows under a disk come from (volume label rows like "NTFS volume", the per-user `$Recycle.Bin\S-1-5-21-…` folders shown as "User S-1-5-21-…", "Recycle Bin") and why opening them says "does not exist" (a path built wrong, a shell name instead of a path, an NTFS-reader path vs the host path). Then: an entry that is a real, useful place and fails only because of a bug gets fixed; system internals (per-user Recycle Bin SID folders, `System Volume Information`, NTFS metadata files, a bare volume-label row that duplicates the disk row) are hidden, and the Recycle Bin is reached through the existing Recycle Bin pin only. No row in the sidebar may open to "does not exist". | Item 12, Julian: "hide those and similar ones if they are not important". |

## 2. Lane S: system

### 2.1 Win+E with Seelen UI (item 1 *R*). Unit S1.
Z1. Files: `platform/resident.rs` (the hook), `platform/global_shortcut.rs`. The hook is `unsafe` Win32: reviewed in-session. Write the real-keyboard steps for Julian in the progress file: with Seelen running and with it quit, Win+E fast and slow, Win+Shift+E, a lone Win tap still opens Seelen's menu, the taskbar Explorer button still opens Explorer.

### 2.2 Fullscreen flicker and choppy playback (item 8 *R*). Unit S2.
Z8. Measure first (a trace of present times and video frame times, windowed vs fullscreen, video and 3D), then fix. Owns the window and presentation side and the player's frame pacing (`media/player.rs` timing, the fullscreen window setup); P2 owns the fullscreen top bar's layout in `views/preview.rs`. If S2 must touch `views/preview.rs`, keep it small and leave a note in `lane-p.md`. Julian judges the result by eye: write the steps.

## 3. Lane P: Quick Look

### 3.1 ffmpeg for dev runs, volume, header (items 10 *R*, 3 *R*, 5). Unit P1.
Z10, Z3, Z5. The volume gain is `media::player::gain_for`; update its test.

### 3.2 Fullscreen format controls, skip animation (items 4, 9). Unit P2.
Z4, Z9. Screenshot the PDF and a GLB in fullscreen, and a skip in progress (raise the duration for the shot if needed, as X5 P2 did).

## 4. Lane L: chrome, sidebar, list

### 4.1 Stuck hover, iPhone Photos (items 2 *R*, 6). Unit L1.
Z2, Z6. Any new `unsafe` waits for lane S's review. Check close, maximize, minimize and the gear with fast exits in every direction (up off the window included).

### 4.2 Thumbnail spinners, indexing glow (items 7, 11). Unit L2.
Z7, Z11. `state/thumbnails.rs` knows the queue (keep the X5 L2 settle-timer fix intact); the status bar reads a count from it.

### 4.3 Sidebar entries that do not open (item 12). Unit L3.
Z12. Screenshot the C: and X: groups before and after.

## 5. Final session

As X5's: full fmt, clippy `-D warnings` and `cargo test --workspace` once; light and dark of every changed screen; the 12 items walked in the running build; `x6-progress/hand-check.md` for Julian (real-keyboard Win+E with and without Seelen, fullscreen video and 3D under G-SYNC by eye, the MKV folder after `tools/dev-setup.ps1`); roadmap updated; X6 worktrees removed after Julian says so.

## Changes during build

(Each lane records causes found, small decisions and deviations here, with the unit id.)

- Lead (2026-11-24), item 10 *R*, cause: see Z10. No current ffmpeg on this PC; dev runs used the 2013 build from Python's `Scripts`.
- P1, item 10 *R*: no change to the cause above. `tools/dev-setup.ps1` installs the pinned 9.1; the pin and verified download moved to `tools/dependencies.ps1`, shared with `package-windows.ps1`.
- P1, item 3 *R*, cause: `gain_for` was a 60 dB curve (halfway = -30 dB), so most of the slider was near silence. The gain is applied once, in the audio callback. Now `p^(5/3)`.
- P1, item 5: GPUI's `truncate` only cuts the end, so the name is its own small element (`components/middle_text.rs`) that measures at layout. The header tabs and bar buttons were already `flex_none`.
- Lane L, L1 (2026-11-25), item 2 *R*, two causes (measured with a message log and a real mouse). (a) The stuck fill: `titlebar::window_control` wrapped its `on_hover` element in `with_animation` keyed by the hover state. The wrapper's key is part of the child's element id, so each hover change gave the button fresh state ("was not hovered"), and a pointer that left before moving again on the button never got `on_hover(false)`. Same pattern in the Properties rating stars. The fill (and star colour) now animates on an inner layer. (b) Z2's hypothesis was half right: GPUI does handle `WM_NCMOUSELEAVE`, but `WM_NCMOUSEMOVE` arrives before the client `WM_MOUSELEAVE`, so GPUI registers no leave tracking for the title bar and reports "not hovered" with the pointer still on it. The X5 guard then cleared hover under a resting pointer. It now checks the system's pointer first and, while it is still over the window, looks again until it is not.
- P2, item 4: the controls moved are the PDF toolbar (with Find, which keeps the bar up while open), 3D Reset view / Shaded / Wireframe, Markdown and HTML Rendered / Source / Load remote content, and the sheet tabs. Image, text, table and media have no toolbar; there is no archive viewer.
- P2, item 4: the HTML web view and an Office preview handler are windows of their own over the body, which would hide the bar. In full screen they start below it (64 px black strip while the bar is away).
- P2, item 4: the bar's scrim now holds full strength over its top 60 % (`QUICK_LOOK_BAR_SOLID`): with the toolbar rows gone, white pages reach the top and the controls were unreadable.
- P2, item 4: "nothing drawn under the bar" is read as no toolbar or control. Pages, text and table rows still run to the top edge and the bar overlays them while it shows.
