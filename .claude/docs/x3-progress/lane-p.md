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
