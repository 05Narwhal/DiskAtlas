# X6 hand-check for Julian

Final X6 session, 2026-11-25 (Sonnet). All three lanes are merged into `dev` (4b129b5, then the thumbnail fix below).

## Final-session checks

- `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets --all-features -- -D warnings` clean; `cargo test --workspace`: **1807 passed, 49 ignored**, 0 failed; `cargo build --release --workspace` ok.
- Dark and light screenshots of the release build on `dev` (scratch profile, `PrintWindow`, no input sent): `shots/x6/final-dark.png`, `shots/x6/final-light.png`. Both show the C: storage bar indexing (hatched uncounted part), the status line "indexing… N items", and the sidebar disk group with no "NTFS volume" or per-user Recycle Bin rows (item 12).
- Not re-walked in the final session (each lane saw its items in dark only, see `lane-*.md`): the light theme of the fullscreen top bar with format controls, the skip ripple, the thumbnail spinner and "Generating thumbnails… N of M", the glow's sweep and fade. Only a real window with a pointer, a phone or a keyboard can check items 1, 2, 6 and 8 anyway.

## Found and fixed in the final session

The workspace test run hung for 1.5 hours on `the_arrow_keys_work_in_the_quick_look_window` (it lists the real home folder). Cause, from L2 (`94d8fd3`): `Thumbnails::note_batch` notified the views whenever a batch of pictures ended, even one that had just begun. Two render passes a frame ask for different sets, so an empty ask ended the batch, the notify redrew the views, the next ask began it again, and so on: **a redraw loop in the app itself** whenever pictures were queued, not only in the test. Fix: it notifies only when the batch had been old enough to be on the status line (`state/thumbnails.rs`). Bisected by running the test at lane tips (P tip and S tip pass, L2 hangs); the loop counted at 13,385 notifications before the fix.

## The 12 items

| # | Item | State |
|---|---|---|
| 1 | Win+E opens Seelen's start menu | Fixed (hook passes swallowed chord keys down the chain); seen with a replay hook, **real keyboard needed** |
| 2 | Hover stays on the title-bar buttons | Two causes fixed; seen with a real cursor on the dev build |
| 3 | Volume slider drops off too fast | Fixed (gain = p^(5/3)); picture only, **sound not checked** |
| 4 | Format controls under the fullscreen bar | Built: PDF, 3D, Markdown, HTML, sheets; seen in dark |
| 5 | Quick Look title cut off | Built: middle ellipsis, buttons never clip |
| 6 | iPhone "Photos" duplicate | Removed; Julian's phone shows Internal Storage and Apps |
| 7 | Thumbnail spinner and "Generating thumbnails… N of M" | Built, seen in dark; redraw loop fixed above |
| 8 | Fullscreen flicker, overlay icons, choppy video | Window is now one pixel short of the monitor (Windows no longer counts it as a full-screen app); 23.9/s on a 24 fps clip. **Your eyes decide: S2 stays open** |
| 9 | Skip animation | Built: side ripple, seen both directions |
| 10 | MKVs that do not play | Cause: no current ffmpeg on this PC. `tools\dev-setup.ps1` installs the pinned 9.1 (done here) |
| 11 | Indexing glow | Built: soft highlight every ~2.5 s over the uncounted part; pause draws no frames |
| 12 | Sidebar entries that open to "does not exist" | Fixed: Windows Recycle Bin rows left out under disks and images; "NTFS volume" was only the reader's name for an unnamed volume |

## What to check by hand

1. **Win+E** (Settings › Keyboard on). With Seelen running: tap it fast, then hold Win, wait, press E, let go. One Disk Atlas window and no start menu, neither Seelen's nor Windows'. Hold Win+E for two seconds: still one window. The taskbar's Explorer button must still open Explorer. Steps in `lane-s.md` (S1).
2. **Fullscreen under G-SYNC with the NVIDIA overlay on** (S2, not closed): the dev build, `cargo run --release -p disk-atlas`, or the installed build after the merge. Open a video in Quick Look, F11.
   - 24, 30 and 60 fps clips: smooth? any brightness flicker? do Instant Replay or mic icons pop up?
   - Pause and resume; move the mouse to show the controls and let them fade.
   - A GLB model in full screen, drag to orbit.
   - The very bottom row of the screen: is the 1 px line noticeable?
   - Compare with the old behaviour: `$env:DISK_ATLAS_FULLSCREEN_EXACT=1; cargo run --release -p disk-atlas`.
   - If it still flickers: once with the NVIDIA overlay off, once with G-SYNC on "full screen only".
   - Report what you see and I close or reopen S2. The display reports 60 Hz; if the G-SYNC panel can run faster, set it in Windows display settings.
3. **Hover**: flick off the top of the window from minimize, maximize, close and the gear; nothing should stay lit.
4. **Volume**: drag the slider while something plays; halfway should sound about half as loud.
5. **MKVs**: run `tools\dev-setup.ps1` once from a PowerShell window (not Git Bash; done on this PC), or test the installed build. Play a file from "Movies to watch".
6. **Quick Look in full screen**: a PDF, a 3D model, a Markdown file and a spreadsheet, the pointer at the top: the bar shows their controls. A video: Left and Right quickly: one circle, chevrons running, seconds adding up, gone half a second later.
7. **Thumbnails**: open a folder of pictures: a small spinner in each icon's corner after a moment, fading into the picture; the status line counts "Generating thumbnails… N of M" and clears. The window should sit at near-zero CPU once they are done.
8. **iPhone**: plug it in: "Internal Storage" and "Apps" only.

## Found, not fixed (older than X6, or outside it)

- PDF Find cannot take several letters (`keymap.rs`: the panel's plain-key shortcuts win). Needs your go-ahead or a unit. (lane-p.md)
- The Quick Look name tooltip keeps the old name after arrowing to another file until the pointer moves. (lane-p.md)
- The "View" setting (list or icons) has no reader: a settings file with `view = icons` opens as a list. Ctrl+2 sent by the screenshot tool did not switch the view; worth one real-keyboard press. (lane-l.md)
- `tests` that list the real home folder (`app::quick_look_window::*`) depend on what is in it; they should open a scratch folder.

## Cleanup waiting for you

The X6 worktrees `.worktrees/x6-l`, `x6-p`, `x6-s` and their branches are still there; I remove them when you say so. `Cargo.toml`, `Cargo.lock` and `.claude/CLAUDE.md` have uncommitted changes of yours (the atlas crate versions and rule 10); I left them alone.

## Julian's result (2026-11-25)

Almost every item checks out. Item 8 (S2) is **reopened** and carried into X7 with three new findings: the one-pixel strip at the bottom of full screen shows the wallpaper; video in Quick Look is choppy and tears in horizontal bands, windowed and full screen (`X:\Documents\Videos\Video tekmovanje konec 1.mp4`); the skip graphic should lose its circle for bigger animated chevrons; Details text runs past the panel in full screen. Spec: `design/x7-fixes-and-release.md`, plan: `x7-lanes.md`. The X5 and X6 worktrees and branches are removed (his go-ahead); `lumen-select` is kept, it is not merged.
