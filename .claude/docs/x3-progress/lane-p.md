# Lane P progress (X3 preview, installer, brand)

## P1: Quick Look fallback, zoom and pan, play/pause overlay (2026-11-20, Sonnet)

Done (spec 4.1, items 13, 22, 23):
- **13**: `.log` and rotated `.log.N` open as text even when escape codes push control bytes past the sniff limit (`preview/text.rs`, `is_log_name`); a NUL still means binary. The general sniff (UTF-8, UTF-16 BOM, few controls) and the Bytes-tab fallback were already in place.
- **22** (images only): wheel zoom around the pointer, drag pan, double click toggles fit and 100 %, `0` fits, `+`/`=`/`-` step, zoom % chip that fades. New `views/zoom_pan.rs` (state and math, 3 tests), wired in `views/preview.rs::image_tab`. The texture is not re-decoded; only draw size and offset change.
- **23**: clicking or pressing `K` on a video shows a centred play or pause disc that scales in and fades out (`media_view.rs::flash_glyph`, `motion::MEDIA_FLASH`; reduced motion: fade only).

Checks: `cargo check -p disk-atlas`, `cargo fmt --all`, focused tests (4) pass. Clippy and the workspace tests not run (P1 is not a checkpoint).

**Not verified by screenshot.** No window was driven; rule 7 says the screenshot must show the behaviour. Julian's check, or the next session, must open an image in Quick Look and try wheel, drag, double click, `0`, `+`/`-`, and a video click.

Left from spec 4.1:
- Zoom and pan for **video frames** and the **3D still**. PDF pages already have their own zoom (`PdfView`); plain `+`/`-`/`0` now reach it too.
- Pinch: GPUI 0.2.2 has no pinch event; a Windows touchpad pinch arrives as Ctrl+wheel and is handled as wheel zoom.
- Large text paging: text previews are capped at `MAX_TEXT_BYTES` (256 KB) and say truncated; true paging not built.

Asks for other lanes: none. No `unsafe`.

Julian's items addressed: 13 (.log, fallback), 22 (images), 23.

## P2: Office readers (2026-11-20, Sonnet lead, `opus-engineer` built the binary parsers) ◆

Done (spec 4.2, Z8, item 24):
- **Engine, `crates/lib/src/office/`** (new, hostile-input caps in `mod.rs`): `cfb.rs` (OLE2 container, in-house, no `cfb` crate), `doc.rs` (Word 97: FIB, CLX piece table, fields dropped, tables from cell marks, plain runs, no headings), `xls.rs` (BIFF8: SST with CONTINUE, LABELSST/NUMBER/RK/MULRK/FORMULA cached values, date formats, 1904 system), `ppt.rs` (text per slide from SlideListWithText, Slide-container fallback), `rtf.rs` (lead: bold/italic, `\'hh`, `\uN`, tables). `Encrypted` for password files. No new dependency (`cfb` and `calamine` not used).
- **App, `preview/office/legacy.rs`**: turns those results into the existing document column, slide cards and sheet grids (`sheet::from_rows`). `.doc/.dot`, `.xls/.xlt`, `.ppt/.pps/.pot`, `.rtf` now read; ODF (`odt`, `ods`) was already built in X2 P5 (`word.rs`, `sheet.rs`). iWork (`.pages`, `.numbers`, `.key`, single-file packages) shows the preview picture stored in the zip (`preview.jpg`, `QuickLook/Thumbnail.jpg`, ...) with a one-line note; the text itself is Apple's private format.
- A legacy file the engine rejects falls back to the old "No preview for this file" notice (system handler still overlays); a password file says so (`Body::Protected`).
- Fuzz target `fuzz/fuzz_targets/office_legacy.rs` (all readers). **Not run** (Windows; nightly at a Linux/macOS checkpoint). **No fuzz seeds written.**

Checks: `cargo fmt --all`, `clippy --workspace --all-targets --all-features -D warnings` clean, `cargo test --workspace` all pass (14 new office tests in lib, 2 in app).
Review of the engineer's work: loops bounded (FAT chain limited by sector count, tree walk by visited set, record walk by depth and count), no `unsafe`, no `unwrap`/`expect` outside tests. I fixed ~32 `arithmetic_side_effects` clippy hits it left (saturating/checked ops; the two calendar functions carry an `allow` with the reason).

**Not done, must be checked:**
- **No screenshot of the running app.** Quick Look on a `.rtf`, `.doc`, `.xls`, `.ppt`, `.pages` in light and dark was not driven (the checkpoint rule asks for it). **`dev` fast-forward pending** for that reason: the branch `x3-p-preview` holds P1 and P2, gates green. The next session with a window should open one file of each kind and screenshot it before merging.
- No real-world sample files were tried; the tests build tiny `.doc/.xls/.ppt` in memory with a test-only CFB writer. A real Word/Excel/PowerPoint file may hit cases the writer does not (Julian's check).

Known gaps (engineer's report): `doc.rs` takes the last empty cell of a row as the row end, so a genuinely empty last cell can be lost, and a multi-paragraph first cell can cut a table; no headings, bold or italic from Word. `ppt.rs` reads the last DocumentContainer and does not follow persist directories; text in shapes is read only in the fallback path. `xls.rs`: a STRING record continued by CONTINUE reads only its first record; formulas show cached values. `cfb.rs`: sub-storages not entered. Hostile 64 MiB per stream, 4M text chars, 50k blocks.

Asks for other lanes: none. No `unsafe`.
Julian's items addressed: 24 (all Office documents).

## P3: logo, icon, banner (2026-11-20, Sonnet)

Done (spec 4.3, Z11, item 4):
- **Mark**: a platter at an angle (18 degrees, squashed ellipse) with five wobbling contour rings, a hub, a visible edge and one magenta pin with its shadow. Theme colours: Night `pin #F25CA2`, Day `pin #B0166C`. A simplified variant (two rings, rounder, bigger pin, thicker strokes) is used for 32 px and below.
- **Everything is generated** by `tools/brand/make_brand.py` (Python + Pillow + ImageMagick/librsvg; run it again after a design change). Outputs in `assets/brand/`: `mark-{night,day}.svg`, `mark-small-{night,day}.svg`, `wordmark-{night,day}.svg` (text, Atkinson Hyperlegible Next; not outlined, `fonttools` could not be installed), `disk-atlas.ico` (16, 20, 24, 32, 48, 64, 256; built from the Night mark, whose light rim reads on light and dark taskbars), `disk-atlas.rc`, `installer-banner-{night,day}.png` (960x240 on the theme sheet colour, mark + wordmark + one line of copy, faint contour lines at the right), `preview-{night,day}.png` (16, 32, 256 px on the theme desk colour, for Julian).
- **Exe and window icon**: `crates/app/build.rs` compiles `assets/brand/disk-atlas.rc` on Windows with `embed-resource` (new build-dependency, MIT, 3.0.12, already in the lock file via another tree; recorded in `Cargo.toml`). The icon is resource 1, the ID GPUI 0.2.2 loads for the window class (`LoadImageW(module, 1, ...)`).
- Verified: `ExtractAssociatedIcon` on the built exe returns the new icon, and the running window's class icon (`GetClassLongPtr GCLP_HICON`) is the new icon at 32 px. Screenshots: `shots/p3-exe-icon.png`, `shots/p3-window-icon.png`, `shots/p3-taskbar.png` (untracked).
- Checks: `cargo check`, `cargo fmt --all`, clippy on `disk-atlas` clean. Not a checkpoint: no workspace tests.

Notes and asks:
- **Ask for lane S (S2, HWND work):** the window answers `WM_GETICON` with 0 (GPUI sets only the class icon). Seelen's dock and possibly Alt-Tab ask `WM_GETICON` first and showed a generic blue square for the running window, so S2 should send `WM_SETICON` (big and small) after window creation, from the embedded icon (`LoadImageW(module, 1, IMAGE_ICON, ...)` at `GetSystemMetrics(SM_CXICON/SM_CXSMICON)`). `unsafe`; I left it to lane S rather than add platform code here. The title bar draws no icon (own caption), so nothing else changes in-app.
- **For P4**: use `assets/brand/installer-banner-*.png` (pick by theme) and `disk-atlas.ico`; the installer exe needs its own `.rc` (same file works). Linux/macOS icon packaging (PNG sets, `.icns`) is not made; the SVGs are the source.
- The mark is not shown anywhere inside the app (About, Settings) because the spec asks only for assets. Say so if Julian wants it there.
- To start a second instance next to another lane's build, set `USERNAME` to something else for the process (the single-instance pipe name uses it).

Julian's items addressed: 4 (logo, icon, banner). He should look at `assets/brand/preview-night.png` and `preview-day.png`.
Next: P4 (after S4 and P3; S4 is not on `dev` yet: build without the service checkbox and leave an ask). `dev` fast-forward pending: P1 and P2 are still unverified by screenshot.

## P4: installer and uninstaller (2026-11-20, Sonnet) ◆

Done (spec 4.4, Z7, items 25 and 26), **without the index-service checkbox** (S4 is not on `dev`):
- **New crate `crates/installer`**: `disk-atlas-setup.exe` (GPUI window, own caption, the app's day/night colour tokens, fonts and motion values copied into `ui.rs`; every change animated; reduced motion honoured through `DISK_ATLAS_REDUCED_MOTION`) and `disk-atlas-pack`.
- **Screens**: Welcome (banner, version, scope and folder in one line, Install / Options) -> Options (For everyone / Just for me cards, folder with Change..., Start menu and Desktop shortcut) -> Progress (one animated bar, current file; the window will not close while it runs) -> Done (Launch) or Failed (message, Try again). Uninstaller: Confirm ("Keep my settings and search cache", on by default) -> Progress -> Done. Window 560x380.
- **Elevation**: the window never runs elevated. "For everyone" relaunches only a worker (`--worker`, PowerShell `Start-Process -Verb RunAs`, no `unsafe`) that reports through a progress file the window reads; "Just for me" runs in-process. A refused UAC prompt says so.
- **Install**: extracts to `<name>.da-new` and renames (a running exe fails with "Disk Atlas is still running"), writes `uninstall.exe` (the setup exe cut before the payload), `install-manifest.txt`, the Apps & features entry (HKLM or HKCU: name, version, publisher, location, icon, UninstallString, QuietUninstallString, EstimatedSize, no Modify/Repair) and App Paths. Upgrades in place (stale files of the old manifest are removed). A failed install removes what it created. Shortcuts go to the real Start menu and Desktop folders read from the registry (redirected Desktops work).
- **Uninstall**: runs from a temp copy that deletes itself afterwards; removes the manifest's files and shortcuts, both registry keys, runs `disk-atlas-helper.exe --uninstall` (the device service the app registers), optionally the settings (`%APPDATA%\DiskAtlas`) and cache (`%LOCALAPPDATA%\DiskAtlas`), empty folders, then the folder.
- **Payload**: app, helper, `pdfium.dll` (bblanchon chromium/8165), `ffmpeg.exe` and `ffprobe.exe` (gyan.dev 9.1 essentials, GPL), licences. Both downloads are pinned by SHA-256 in `tools/package-windows.ps1` (the hash is what I measured; I could not compare it with a publisher's list). `-Debug` builds a quick test installer; the release one takes the app's fat LTO.
- **Command line**: `--silent [--user] [--dir D] [--desktop] [--no-start-menu]`, `uninstall.exe --silent [--delete-data]`, `--theme day|night`, and `--user`/`--dir` preselect the window.
- Tests (lean): payload round trip and zip-slip/damaged trailer, manifest round trip and refusal of paths that leave the folder, worker arguments and events, `.lnk` structure, env expansion (7). The `.lnk` is also checked for real: read back with `WScript.Shell` and launched (ignored test `write_sample_for_manual_check`).

Verified on this machine (debug package, a temp folder, Just me): silent and GUI install, 13 files, registry entries, Start menu and desktop shortcuts, silent and GUI uninstall (all removed, temp copy gone), the worker protocol run by hand, screenshots day and night of Welcome, Options, Progress, Done, Confirm, Removed and Failed (`shots/p4-*.png`, untracked). Gates: fmt, clippy `-D warnings` for the workspace, `cargo test --workspace` pass.

**Not verified (needs Julian or a clean user):**
- The "For everyone" path: the UAC prompt, Program Files, the shared Start menu, HKLM, the worker's progress file. It cannot be driven from here.
- The **release** build and its size (only `-Debug` was packed; the debug payload is 108 MB, the release one will differ).
- 150 % DPI; the installer on a clean user; SmartScreen will warn (unsigned): "More info", "Run anyway".
- Reduced motion; the Change... folder dialog; upgrading over an older install while the app runs.
- Not shown anywhere: the Z3 service text (no service yet).

Left / asks:
- **Ask for S4 (or the lane that lands the service):** add the service binary to the payload (`tools/package-windows.ps1` stage step), the Z3 checkbox (For everyone only, off for Just me) with its privacy text on the Options screen (there is room), install through the service's own entry point in `job.rs::install` and remove it in `job.rs::uninstall`; the manifest already lists files, so only the service registration is new.
- No `unsafe` in this unit (registry through `winreg`, elevation through PowerShell, shortcuts written by hand), so nothing for lane S to review. New dependency: `winreg` 0.56 (MIT, already in the lock file), recorded in `Cargo.toml`; `embed-resource` build dependency reused.
- `dev` fast-forward pending: the branch still holds P1 and P2, which have no screenshot of the running app (see above); the installer itself is verified.
- The installer's colour, type and motion values are copies of `crates/app/src/theme/`; if the theme changes, `ui.rs` needs the same edit.

Julian's items addressed: 25 (every dependency in one installer, except the service), 26 (own installer and uninstaller). Check on a clean user: install For everyone, Apps & features entry, uninstall.
Next: P4 was the last unit of lane P.

## P close-out (2026-11-21, Sonnet) ◆

P1 and P2 driven in the running app (own instance, `USERNAME=dap-p`, by pid) in dark and light; checkpoint passed; branch rebased on `dev` and fast-forwarded.

Found and fixed on screen:
- **Image zoom was broken** (P1): double click to 100 % drew the picture off screen. The stage-measuring canvas in `views/preview.rs::image_tab` was `.absolute()` without `top_0/left_0`, so it sat one stage height below the stage and every pointer-relative calculation was off by that. Fixed; double click centres 100 % on the pointer, drag pans, `0` fits, `=`/`-` step, the `100 %` chip shows (all seen dark and light).
- **`.xls` footer** said "delimiter-separated" (worksheets have no delimiter or encoding); `table_view.rs` now omits what does not apply (also fixes `.xlsx`).
- **`.log` colour escapes** showed as `�[32m`; `preview/text.rs::strip_ansi` removes CSI/OSC sequences for log files (1 test).
- `tools/screenshot/shot.ps1`: `key` knows `equals` and `minus` (the `type` command sends Unicode packets, which do not reach key bindings).
- Small ignored tests write sample `.ppt` and `.xls` for a manual look (`DISK_ATLAS_SAMPLE_DIR=<dir> cargo test -p disk-atlas-lib write_sample -- --ignored`).

Seen working: a real Word `.doc` (Slovenian form, table and bold), `.xls` (text, number, date, error, formula), `.ppt` (titles and bullets), `.pages` (preview picture and note), `.rtf` (Windows' own preview handler overlays the built-in reader, as designed; the reader itself is covered by tests), `.log`.

Not verified: video play/pause disc (it fades in about 0.3 s, shorter than the screenshot tool's latency); wheel zoom (no wheel command in the tool; same code path as the keys); pinch; the `.xls`/`.ppt` samples are synthetic (only `.doc` and `.rtf` were real files).

Uncommitted work found in this worktree and **left untouched**: the index-service checkbox in `crates/installer` (`job.rs`, `main.rs`, `ui.rs`) and `tools/package-windows.ps1` (stage `disk-atlas-index.exe`). It is S4's ask from P4, not P4's committed scope. It was set aside during the rebase and put back unchanged afterwards (backup: scratchpad `service-checkbox.patch`). Lane S finishes it (checks and commit) after this merge. **Done by S4 session 9 (2026-11-21)**, see `lane-s.md`.

## Brand replaced (2026-11-21, Julian's new logo and banner)

- Julian supplied one picture with the logo and the banner (`assets/brand/source.png`, 1672x941, transparent). `tools/brand/make_brand.py` was rewritten to crop it (no redrawing, no upscaling): `logo.png` (314 px square), `banner.png` (as drawn, rounded corners), `installer-banner.png` (cropped 14 px inside the rounded corners so it is an opaque rectangle), `disk-atlas.ico` (16, 20, 24, 32, 48, 64, 128, 256, PNG frames, 3% margin), `disk-atlas.rc` (unchanged). Removed: `mark-*`, `mark-small-*`, `wordmark-*`, `installer-banner-{day,night}`, `preview-*`.
- Installer (`crates/installer/src/ui.rs`): `BANNER_NIGHT` / `BANNER_DAY` picked by theme, shown with `ObjectFit::Cover` at 140 px (the picture is 3.7:1, a few pixels taller than the old slot at 560 px wide, so Cover trims the top and bottom margin). The exe and window icon come from the same `.ico` through the existing `.rc` (app and installer builds).
- Verified: installer built with `tools/package-windows.ps1 -Debug`, Welcome screen in night and day (`shots/brand-installer-night.png`, `-day.png`), exe icons of `disk-atlas.exe` and `disk-atlas-setup.exe` at 32 and 16 px (`shots/brand-exe-icons.png`), installer clippy clean. The taskbar and Alt-Tab icon were not re-photographed; they use resource 1 as before.
- Not made: Linux PNG sizes and macOS `.icns` (use `logo.png`, 314 px, the largest the source allows; a bigger logo needs a bigger source).
- **Light set** (same day): `assets/brand/source-light.png` gives `logo-light.png` (368 px), `banner-light.png`, `installer-banner-light.png`, `disk-atlas-light.ico`; the script builds both sets. The installer shows the light banner in its Day palette. In the app, `platform::window_icon::apply(window, appearance)` loads resource 1 (dark logo) for Night and resource 2 (light logo) for Day; it runs when a window opens (`apply_current`) and from `theme::refresh_backgrounds` for every open window, so a theme change (setting or system) swaps the taskbar and Alt-Tab icon. The exe file icon and the window class icon stay the dark logo (a file has one icon).
- Verified: installer day and night screenshots with the new banners; the running app answered `WM_GETICON` with the light icon under `theme = light` and the dark one under `theme = dark` (separate launches with a temporary settings folder; `shots/brand-window-icons.png`). **Not exercised: a live switch in a running window** (same code path as the background refresh, but not watched).
