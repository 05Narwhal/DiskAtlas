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

## L4 (2026-11-20): not started, blocked on S3

S3 (`kind_totals`) is not on `dev`: `git grep kind_totals dev` finds nothing, and lane S has only committed S1 (branch `x3-s-system`, no S3 work in its tree). Julian asked to wait for S3 rather than ship used/free only, so nothing was built. L2 and L3 are on `x3-l-chrome` (ebafc4a), not yet fast-forwarded to `dev`.
