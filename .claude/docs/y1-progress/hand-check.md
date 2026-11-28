# Y1 hand-check for Julian (unit Z, 2026-11-28)

Gates on `dev` (HEAD after Y1 Z): `cargo fmt --all --check` clean (Z applied the formatting the lanes left), workspace clippy `-D warnings` clean, `cargo test --workspace` green (lib 1311, app 642, rest ok; 49 ignored), `graphify update .` done. Dark and light shots by pid: `X:\disk-atlas-testing\shots-z\` (main and Settings, both themes). Build note: `cargo clean -p disk-atlas-libarchive-sys` was needed once (build script cached the removed `.worktrees\x9-a` path).

Run on a scratch profile (`$env:DISK_ATLAS_INSTANCE='y1-z'`, `APPDATA`/`LOCALAPPDATA` under `X:\disk-atlas-testing\profiles\<you pick>`). "Driven" = a lane saw it live; "unit tests" = logic only.

| # | Check by eye | State |
|---|---|---|
| 1 | Go into a folder, back out, Back again: nothing is selected that you came from | unit test only |
| 2 | Paste from an HFS+ disk into Explorer; label says "Preparing copy" where a stage is needed | (a) built: Ctrl+C and drag of disk rows that fit go as virtual files (no stage); a 1 GiB drag into Explorer driven (release build, warm image, 2.7 s, window frames normal mid-pull; a cold or slow disk not driven); the HFS+ image timing of 2,000 files not driven; housekeeping toggle and fork choice now reach Explorer's paste and drag (a fork-bearing HFS+ volume not driven); apps that take file paths only get nothing from a fitting copy or drag; paste INTO a writable HFS volume not built |
| 3 | Speed table (`lane-s.md` S4): thumbnails 8 workers; copy_out is single-threaded (1.9x slower than robocopy MT) | table done; copy pool is an open engine unit |
| 4 | Rename a very long name: edited part visible, nothing behind the next column | driven (F1) |
| 5 | Open X: from Volumes and from This PC: one index; names "Local Disk (C:)" | driven (V1) |
| 6 | Search results: thumbnails, drag two hits to Explorer, rename/delete a hit, icon view | partly driven; drag, icon view, rename/delete not |
| 7 | Ctrl+W closes tab, last tab closes window | tables tested; key press not driven |
| 8 | Drag the `small` folder; no freeze (S1 watchdog lines in `disk-atlas.log`, UTC) | see lane-s.md |
| 9 | Memory stays bounded while browsing a big folder (S2) | see lane-s.md |
| 10 | Test folders: one on X:, one on C: (`README.md` there) | done at setup |
| 11 | Every prompt is the in-app modal (delete forever, replace/skip/keep both, Enable writing, errors) | replace dialog shot owed: look at it in light too |
| 12 | Settings → Keyboard: Windows/macOS/Linux presets switch menus live | tables tested; Mac/Linux not live |
| 13 | Hold the sidebar handle >1 s: no customise sidebar | not driven |
| 14 | Tabs: reorder, tear off, merge, context menu, restore after restart ("Last location") | driven (W2/W3); mixed-DPI not checked |
| 15 | Thumbnails appear without opening Quick Look | S3 fixed a stall; check on a photo folder |
| 16 | Settings → Storage and cache: sizes and Clear | built (U1) |
| 17 | `atlas .` / `atlas search x --in dir` from a terminal; after a real install `atlas --help` and uninstall restores PATH | driven from the build; **installer PATH round trip not run** |
| 18 | Rename field look; caret move shifts nothing | driven (F1) |
| 19 | Slow second click on a selected name starts rename; double-click still opens; icon view counts the whole tile | not driven |
| 20 | Click places the caret in every text field; drag selects; click outside ends editing; path field with a long path | search field double/triple click and long path not driven |
| 21 | Settings → "Open folders with Disk Atlas": `ii .`, Win+E, Drive open; **`reg export` HKCU\Software\Classes\{Directory,Drive,Folder} first**, then on and off | registry round trip not run |
| 22 | Marquee over selected rows is visible | not driven |
| 23 | Size units setting changes the numbers | U1 |
| 24 | Sidebar handle clear of the rounded corner | not driven |
| 25 | Settings groups, accent picker, polish pass | dark shots in `shots-u3`; light in `shots-z` |

## Seen by Z, not fixed
- Light theme, Settings → General: the row cards from U3 are invisible (`raised` is nearly the window colour), so rows read as bare text; dark shows them. Compare `settings-light.png` with `settings-dark.png`.
- "Start with Windows and keep running" showed ON in a scratch profile: it reads the real registry, not the profile. Not touched.
- Sidebar permission text says the helper `disk-atlas-helper.exe` is not next to the app (dev build only).
- Light theme main window: the sidebar is a mid grey against a near-white pane; look and decide.
- Hover tween: GPUI `.hover()` is instant, none built.
- Left over from lanes: T1 (large-drag responsiveness, options parity); writable-HFS paste; `copy_out` worker pool; junction move without privilege.

## Cleanup (after you say so)
Remove the Y1 worktrees (`.worktrees\y1-s,t,w,f,v,u`, all fully merged into `dev`) and their branches; delete `X:\disk-atlas-testing\profiles\z` and `shots-*` when done.
