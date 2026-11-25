# X6 lane P progress

## P1: done (2026-11-25)

- `tools/dev-setup.ps1` (ffmpeg 9.1 into `%LOCALAPPDATA%\DiskAtlas\ffmpeg`), run on this PC. Pin shared in `tools/dependencies.ps1`. `package-windows.ps1` parses; a full packaging run was not done.
- Volume gain `p^(5/3)`.
- Quick Look header and fullscreen bar: file name cut in the middle, full name in a tooltip.
- Checked: clippy on `disk-atlas`, the new and volume tests, a build, and the dev build playing one file from each of A4 beds (.mov, H.264), Anime (.mkv), Movies/Dune (HEVC 10-bit) and TV Series (HEVC 10-bit, ~24 fps in the log). Picture only: sound and the slider's feel are not checked.

## For Julian (hand-check)

- Dev runs: run `tools\dev-setup.ps1` once (done on this PC), or test the installed build. Run it from a PowerShell window, not from Git Bash.
- Volume: drag the slider while something plays; halfway should sound about half as loud.

## Notes

- Run a second instance beside another lane's with `DISK_ATLAS_INSTANCE=x6p` (debug builds).
- Seen in the fullscreen shot: two NVIDIA overlay icons bottom right (item 8, lane S).
- No `unsafe`. No cross-lane edits.

## P2: done (2026-11-25)

- Item 4: in full screen each format's controls are in the top bar, between the title and Details; the title gives way first (minimum 160 px), then the controls clip. Windowed layout unchanged.
- Item 9: side ripple replaces the centred badge. Tokens `MEDIA_SKIP_HOLD`, `_FADE`, `_STAGGER`, `_PULSE`. `MEDIA_SKIP` now times only the frame-number chip.
- Checked: clippy `-D warnings` on `disk-atlas`; 8 tests (`media_view`, `pdf_view`, `office_view`, `views::preview` filters); dark screenshots in the running build at 1920x1080 of PDF, PDF Find opened by Ctrl+F with the bar away, GLB (Wireframe clicked), Markdown, HTML, a two-sheet xlsx (tab clicked, preview handler off) and a skip each way. Shots: `shots/x6/p2-*.png` in the main checkout.
- The ripple shots were taken with slowed timings (reverted). The motion itself is not judged: Julian's eyes.
- Not checked: a narrow screen (title and controls giving way), light theme, reduced motion on screen, an Office file with a real preview handler.

## For Julian (hand-check), P2

- Full screen a PDF, a 3D model, a Markdown file and a spreadsheet; the pointer at the top shows the bar with their controls.
- Play a video, press Left and Right a few times quickly: one circle on that side, chevrons running, seconds adding up, gone about half a second after the last press.

## Found, not fixed (older than P2)

- **PDF Find cannot take several letters** (windowed and full screen): the panel's plain-key shortcuts win (p = fit page, s = sidebar, also i, 0, =, +, -, ., comma) and `pdf_input` binds k, m and space to `Ignore`, which swallows them. Typing "tpkse" left "te". Fix is in `keymap.rs`; needs Julian's go-ahead or a unit.
- The name tooltip stays, with the old name, after arrowing to another file until the pointer moves.

## Notes, P2

- No `unsafe`. No edits in lane S's or L's areas. For S2: while the skip ripple is up the player view repaints every 16 ms (about 660 ms per skip), as the old badge did for 600 ms.

Next: nothing in lane P. The final session (spec §5) when S and L are done.

- From lane S (S2, 2026-11-25): `views/preview.rs` calls `crate::platform::fullscreen::toggle(window, cx)` instead of `window.toggle_fullscreen()` (Escape, the bar's leave button, F11). Keep using it for any new full-screen toggle.
