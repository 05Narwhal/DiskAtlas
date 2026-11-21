# X3 lane L progress

## L1 (2026-11-20): done, gates pass

Done (spec 2.1):
- Heights (7): caption buttons now centre on the bar's line (`items_center`), path field's inner box is `h_full` of `size::CONTROL`; back/forward, search and gear were already 32 px. Checked on screen at 100 % only; 150 % not checked.
- Drag (6, 21): Windows' `start_window_move` is a no-op, so the breadcrumb's empty part (client area, so a click still edits) tracks the press and past `DRAG_THRESHOLD` (4 px) calls `platform/window_drag.rs::begin` (`ReleaseCapture` + `PostMessageW(WM_NCLBUTTONDOWN, HTCAPTION)`). Verified: a 200x100 drag from the empty crumb area moved the window. The rest of the bar was already caption. Linux calls GPUI's `start_window_move`; macOS untouched.
- Path field (20): width follows the text (measured with the text system), min 200 px (`PATH_FIELD_MIN_WIDTH`), animated over QUICK; when the row shrinks it, the end (caret) stays in view. No upper cap now (old 480 px cap removed). Caret in the middle of an over-long text can be clipped (only end-anchored).
- Themes (9): heading row with "Open themes folder"; Light and Dark slots side by side; preview 44 px high (was 72).
- Space (11): the default Quick Look key (bare Space) was refused by `chord_of` ("Hold Ctrl..."). Bare named keys are now allowed for app commands (space, enter, backspace, insert, home, end, page up/down, arrows); Tab only with a modifier. The global shortcut still needs Ctrl/Alt/Win. Space also types in the label-name and Settings search fields (no `key_char` on Windows).
- No Home in This computer (15): the Home source is filtered by its root path (its label is the user name, not "Home"). Keyboard index skips it.
- Launch location (29, Z13): `start_at` is now Home (default) / This computer / Last location / Custom folder; `start.custom` and `start.last` are family keys. `Workspace::show_start` is used by the first window and Ctrl+N. "Choose folder..." row appears in Settings > General for Custom.

Left / notes:
- A second launch with no path (`Request::Show`) only activates the window; it does not open a new one, so the setting does not apply there.
- Double click on the empty crumb area enters edit mode, not maximize (rest of the bar maximizes).
- "This computer" with no drive found yet waits for sources (no fallback if none ever arrive).
- Not screenshot-verified: Custom folder row, This computer / Last location start modes, Space recorder in the real window.
- Screenshots in `shots/l1-*.png` (the dark/light main window, edit field, Appearance).
- NOTE: the app under test uses Julian's real settings file; I changed Theme to Light and back to System while checking.

Asks:
- **Lane S: review `crates/app/src/platform/window_drag.rs` (`unsafe`: `ReleaseCapture`, `PostMessageW`).** Written by the lead, mirrors `keep_on_top.rs`.
- S2 touches the same caption: `components/titlebar.rs` `window_cluster` now uses `items_center`.

Julian's items addressed (spec numbering): 6, 7, 9, 11, 15, 20, 21, 29.

Next: L2.

## L2 (2026-11-20): done, gates pass (fmt, clippy -D warnings, workspace tests); dev fast-forward pending

Done (spec 2.2):
- Program icons (1): new `Origin::ShellIcon` in `state/thumbnails.rs`: every plain file on Windows asks for Windows' icon, per extension (`shell::extension_icon`: `SHGetFileInfoW` with `USEFILEATTRIBUTES|SYSICONINDEX`, then `SHGetImageList` small/large/extra-large/jumbo, memoised in `TYPE_ICONS`, at most 512 entries) and per file for `.exe .lnk .ico .url .msc .scr .cpl` (`shell::icon` on the path, falls back to the type icon). Files inside Mac disks get the host icon for their extension (no path needed). Picture, video, Office and 3D thumbnails are untouched; fallback is still the glyph. Added windows feature `Win32_UI_Controls`. Checked on screen: notepad.exe, .bat, .dll, .docx, .json, .md, .mp3, .pdf, .rs, .txt, .zip all show their icons in the list.
- Folder look (2): read the code, not changed. `folder_contents` (off by default) gates the only fan path (`thumbnail_of`'s `fan` flag, part of the thumbnail key, icon view only); the shell thumbnail path never takes folders (`shell_eligible` excludes them). If #2 still shows stacked folders with the setting off, it is Windows' own folder icon or a custom `Icon\r`; I could not tell without the screenshot. Not screenshot-verified.
- Ellipsis and columns (3): cause: GPUI 0.2.2 `truncate()` on a no-wrap text cell is measured once and never re-cut when the cell width differs (`elements/text.rs` returns the cached size when `wrap_width` is None), so Modified, Size and Kind cells hard-clipped. Now `file_row.rs::ellipsize` cuts the text to the column width by measuring (binary search) and adds `…` for Modified, Size and Kind; the cells also shrink (`flex_shrink`, `min_w_0`) instead of pushing past the row when the pane is narrow. Verified on screen: "Applic…", "Batch …". Resource-fork column and the Name/Folder columns not changed (Name already fits, Folder has its own path fitter). The dividers (`resizable` in the header) are the same for Host, Disk and Results lists; archives use Disk. I did not drag one in each view.
- Space map (14): the menus were opened by the explorer but drawn by its render, which is not in the tree in map mode. `Explorer::menu_layer` is now drawn under the map in `app.rs`, and the app observes the explorer in map mode so the menu repaints. Right press on a region: `SpaceMapView` emits `ContextRequest` (name of the folder's item the region belongs to), `Explorer::menu_for_name` selects it and opens the row menu. Free space, "smaller items" and "Files in" regions open nothing; a region deeper than one level gives the menu of its top-level folder. Verified on screen: View menu over the map; right-click on UMDF opens the item menu and the details pane shows it.

Left / notes:
- Light theme not screenshotted (the real settings file is Julian's); only dark.
- 150 % scaling not checked.

Asks:
- **Lane S: review `unsafe` in `crates/app/src/platform/shell.rs::win::extension_icon`** (`SHGetFileInfoW`, `SHGetImageList`, `IImageList::GetIcon`, `GetIconInfo`; guards `Icon` and `Bitmap` own the handles). Written inline by the lead, not opus-engineer (same as L1's). The branch `x3-l-chrome` is NOT fast-forwarded into `dev` until S has accepted it (lanes rule: unsafe waits for S). dev fast-forward pending.

Julian's items addressed (spec numbering): 1, 2 (code check only), 3, 14.

Next: L3.

## L3 part 1 (2026-11-20): drag with live reflow done and checked on screen; hidden extras (Z12) NOT done

Done (spec 2.3, first half):
- New `components/reflow.rs`: a drag that closes the dragged item's own place and opens a gap of its height where it would land, the rows between slide with `Disclosure` (STANDARD in, exit out, reduced = fade). The slot is chosen from the rectangles measured **before** the drag (`measured`, a canvas per item), compared with the pointer's y at each item's midpoint, so the gap cannot chase the pointer. `slot_at`, `final_index` are pure; 3 tests (original-layout slot, end index, skipped items).
- Sections: grip drag in edit mode (as before), now live; drop is handled once on the list (`on_drop::<DragSection>`), `reorder_to_slot` saves. The per-section drop outline is gone.
- Pins: a pinned row drag (edit mode or not) is live inside the Pinned section; drop on the section calls `pins::edit(from, Some(final_index))`. The per-row outline and per-row drop are gone. Dropping outside the list cancels (nothing moves); `reflow` is cleared on the next frame when no drag is active.
- Keyboard: pins still have Move up / Move down in the context menu; sections have no keyboard reorder (they never had).
- Checked on screen (dark, isolated `APPDATA` in the scratchpad, not Julian's settings): Desktop pin dragged down over Documents: its place closed, gap opened before Documents, ghost followed, drop landed there. Pinned section dragged above This computer in edit mode: gap the height of the section, drop landed there. Shots `shots/l3-pin-mid.png`, `l3-pin-end.png`, `l3-sec-mid.png`, `l3-sec-end.png`.
- "Across sections": sections move among the sections as blocks. A row moving from one section into another (e.g. a place into Pinned) is not built; drag of a folder onto the Pinned heading still pins it as before.

Left for L3 part 2 (Z12, "hidden extra sidebar items"):
- Not started. Plan: new `Section::Extras` ("More places") in `state/sidebar_layout.rs`, rows opt-in through a new `sidebar.extras` list (an eye shows/hides one; absent = hidden, so a new install shows nothing), all of them visible dim while customizing. Rows: Music, Videos, Saved Games (`pins::known_dirs`, `shell::known_folder`), Libraries (`%APPDATA%\Microsoft\Windows\Libraries\*.library-ms`, first `<url>`, hostile text, capped), WSL distros (`\wsl.localhost\` listing on the background executor), Frequent folders and Recent files (needs a new small history: visit counts and last opened, saved as settings keys, capped).
- Already in the app and not repeated: Labels section (one smart folder per colour in use), Cloud and apps (OneDrive, iCloud), mapped drives (host roots under This computer). Network Shortcuts needs `IShellLink` (COM, `unsafe`): leave to opus-engineer plus an ask for S, or skip.
- Label smart folders still run today's search (S3 not on `dev`).

Asks: none (no `unsafe` in this part).

Julian's items addressed (spec numbering): 16 (drag half only).

Next: L3 part 2 (Z12 extras), then L4. Light theme and 150 % not checked.

## L3 part 2 (2026-11-20): hidden extra sidebar items (Z12) done, gates pass (fmt, clippy -D warnings, workspace tests)

Done (spec 2.3, second half):
- New `state/extras.rs`: history records (visit counts + last visit for folders, last opened for files; capped lists in settings keys `history.folders`, `history.files`), `.library-ms` parsing (first `<url>`, hostile text, capped), `discover()` (Music, Videos, Saved Games, Libraries, deduped by path against known folders) and `wsl_distros()` (`\wsl.localhost\` listing). Both run on the background executor from `Sidebar::look_for_extras`.
- New `Section::Extras` ("More places") in `state/sidebar_layout.rs`: rows are opt-in through `sidebar.extras` (absent = hidden, so a fresh install shows nothing). While customizing every extra shows dim with an eye; the history groups (Frequent folders, Recent files) indent their rows under the toggle. Section drags and reset reuse L3 part 1.
- History is recorded when a folder is entered (`note_folder`) and when a file is opened through Quick Look or Open with (`note_file`).
- Checked on screen in an isolated settings folder, dark and light, normal and customize mode: Music, Saved Games, Documents library, Frequent folders and Recent files rows appear and toggle. Not checked at 150 %.
- Not built: Network Shortcuts (needs `IShellLink`, COM + `unsafe`). Left to opus-engineer plus an ask for lane S, or skip.
- Label smart folders still run today's search (S3 not on `dev`).

Asks: none (no `unsafe`).

Julian's items addressed (spec numbering): 16 (complete), Z12.

Next: L4 (after S3).

## L4 (2026-11-21): done, gates pass (fmt, clippy -D warnings, workspace tests); L1-L3 rebased onto `dev` and fast-forwarded with it

Done (spec 2.4):
- The existing `StorageBar` now shows for every host location, not only drive roots: Home, folders, pins and search results draw their drive (`host_drive`: the drive itself or `covering_drive`). Title and totals are the drive's; "2.0 TB used of 2.8 TB" is the header detail, so collapsed it is one line.
- **Collapsed by default** (`disk_view.header_collapsed` unset means collapsed; "off" opens it).
- Kind split from S3: `ensure_kinds` (called from render) cuts `Index::kind_totals(view_root())` of the drive's ready index on the background executor, keyed by the index's address, so a new index means a new cut; until it lands the bar draws used/free (hatched = unaccounted). It reuses the bar's own grow-in, legend and tooltips. Bytes in used but not in the index are drawn as "Other"/system by the existing `legend`.
- L motion pass: nothing new needed; collapse/expand (Disclosure), segment grow-in and width easing already existed and run on the new path. Not re-timed.
- S's note on L2: `shell::extension_icon` is wrapped in `com_thread::run`.
- Checked on screen, real app, isolated APPDATA: dark collapsed and expanded on Home (Pictures 250.9 GB, Movies 419.8 GB, ... Other 1.3 GB); light expanded (used/free while indexing; split in the drag shot). L3 in light: customizer opens, pin drag Desktop -> after Documents lands. Shots in scratchpad, `shots/l4-*.png`.
- **150 % DPI NOT checked**: this display is 100 % and changing the system scale would alter Julian's machine. Needs his eyes (or a 150 % monitor).

Left / notes:
- The expanded view repeats "C: / 2.0 TB used of 2.8 TB" (header detail + label row). Cosmetic.
- A kind split for a folder (not the drive) is not shown; Z5 says the bar is about the whole disk.
- Disk (not host) bars still use `Sizes` classes, as before; they do not read `kind_totals`.
- The index count in the status bar reached 7.8M items for C: during the light run (3.9M a minute earlier): lane S should look at whether the "indexing..." counter double counts.
- A lingering row hover (Recycle Bin) after a drag in light theme; not investigated.

Julian's items addressed (spec numbering): 17, 18 (data from S3).

Next: L is done; the next step is the all-lanes session.
