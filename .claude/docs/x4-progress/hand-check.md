# X4 hand-check for Julian (2026-11-24)

State: all four lanes are merged into `dev` (L rebased, P and F and S fast-forwarded). Checks on `dev`: `cargo fmt --check` clean, clippy `-D warnings` clean, `disk-atlas-lib` tests 1408 pass, app tests 1150 pass after one test fix (below). Main window launched on a scratch profile in dark and light (`shots/x4-final-dark.png`, `x4-final-light.png`): both render correctly. The 31 items were **not** each re-driven in this session; the evidence is the lane progress files (on screen, dark; light only for some).

Test fix: `media::ffmpeg::tests::an_embedded_subtitle_track_is_extracted` failed because this machine's git-build ffmpeg muxes a 0.5 s subtitle packet at 0.7 s. The extractor is fine; the test now takes a start window (0.5 to 1.0 s) and checks the cue length exactly.

## Needs your hardware or eyes
1. **Sign-in start / Win+E** (items 26, 28, 31): the low-level keyboard path skips injected keys, so only a real keyboard proves Win+E. Sign out and in; check the process starts hidden.
2. **CPM and Seelen next to the resident process for an hour, while indexing** (S1/S2).
3. **Installer upgrade from X3** on a copy of your profile (never `--delete-data` on the real one).
4. **C: indexing with the service** (elevated USN rows, S2c): cold build was 349 s for 7.5M entries.
5. **BitLocker images**: `bl-xts.vhd` and `bl-cbc.vhd` unlock and read in `atlas_check`; open them in the app and look (not screenshotted). Recovery-password unlock untried; only `hello.txt` is a real file.
6. **Quick Look P**: a real PDF (Ctrl+wheel, pinch, page sidebar drag, Page fit with mixed sizes); a real textured OBJ+MTL, a Blender/Sketchfab GLB, a coloured PLY, an OBJ with a texture in a subfolder; fullscreen taskbar hiding; MKV with subtitles.
7. **Search suggestions** (item 9): camera/lens offered on a picture disk and not a picture-free one; needs a picture search first (cache is not saved between runs).
8. **Light theme** of: fold menu, toggle row, undo toast, Settings descriptions (L did dark only).
9. **Undo** (27): paste with a collision, delete restore, redo of a sidebar step, extract/compress undo were not seen on screen.

## Known, not fixed
- Settings descriptions beside a control still clip sideways (pre-existing, needs its own two-line cut).
- Item 11 (percentage on the indexing bar) built, not seen; no percentage shown.
- "All disks" shows an unclickable "Also on other disks" line; merged list is later work (you accepted this).
- Settings parser does not strip a UTF-8 BOM (Notepad/PowerShell 5 files lose line one).
- `shot.ps1` typed text did not reach the rename field once (looks like the tool).

## Cleanup waiting on you
- Remove the X4 worktrees (`.worktrees/x4-{l,s,p,f}`) and the X3 ones when you say so.
- Main checkout was on `lumen-select` (has `--select`, commit eac4d7c, not in `dev`); I switched it to `dev`. Merge or leave as you like.
