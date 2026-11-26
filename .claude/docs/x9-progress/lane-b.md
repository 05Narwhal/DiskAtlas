# X9 lane B progress

## Setup notes
- Worktree `.worktrees/x9-b`, branch `x9-b-list`. The atlas crates on disk are at `26.0.2-a`, but the committed `Cargo.toml` asks for `version = "0.1"` with paths, so the worktree's `Cargo.toml` has `version = "26.0.2-a"` on those lines. **Local only, never staged.**
- Unsafe asks: none.

## B1: the rename field (items 3, 4, 5, 21)
- Item 4 cause: GPUI gives Space no `key_char` on Windows, so the field's `key_down` dropped it. `state/rename::typed(keystroke)` reads the named key as " "; used by the rename field, path field, picker name, compress name.
- Item 5: word helper `word_before` / `word_after` in `state/rename.rs` (stops: whitespace and ASCII punctuation, so `.`, `-`, `_`), `RenameEdit::word_left/right/delete_word_back/forward`, six `Edit*Word*` actions bound in `Renaming` context (Ctrl and Alt variants, so Alt+Left/Right are not Back there; Cmd+Left/Right = Home/End on macOS), `rename_text::word_actions` registers them (compress name, Properties comment); explorer has its own listeners; path field and picker handle Ctrl/Alt in `key_down`.
  - Not done: the search field (own `search_field` actions) and Settings text fields. Unicode segmentation crate not added; alphanumeric runs are used.
- Item 3: `FileRow`/`IconTile::on_rename_outside` (`on_mouse_down_out` on the name field) cancels via `Explorer::cancel_rename`.
- Item 21: `rename_text(edit, colors, reduced)` has no box: text on the row background, 2 px accent (`mark`) line that grows in from the left with `QUICK`.
- Checks: `cargo test -p disk-atlas rename` 13 pass (word helper, word edits); clippy `-D warnings` clean.
- **Not done: the dark screenshot of the new field and a by-eye check of click-outside and Space.** The window was not driven in this session (Julian's PC). Do it in B7a's session or unit F.

## B7a: accent candidates (item 22), done; waiting for Julian's pick
- Accent = `mark` (selection, fill) and `pin` (accent text/marks) in `assets/themes/{day,night}/theme.toml`, mirrored in `theme/colors.rs` `DAY`/`NIGHT` palettes (and `crates/installer/src/ui.rs`). Tests in `colors.rs` pin `on_mark/mark` contrast 6.6 day / 5.3 night: update them in B7b.
- Candidates (contrast checked: white on mark >= 4.5, mark vs sheet/chrome/desk >= 3, pin vs surfaces >= 4.5). Day mark = day pin.
  - **Blue**: day `#2456B8`; night mark `#3468CE`, night pin `#7FA6F0`
  - **Teal**: day `#0B6B6B`; night mark `#118080`, night pin `#4FD1C5`
  - **Indigo**: day `#4338B5`; night mark `#6A5CE0`, night pin `#A39CF7`
- Screenshots (2026-11-26): `shots/x9/accent/{blue,teal,indigo}-{light,dark}.png` (not committed), one row selected, sent to Julian with `SendUserFile` and a notification. B7b waits for the pick.
- How: temporary env override in `ThemeData::builtin` (reverted), a copy of the settings under a scratch `APPDATA` (real file untouched), `DISK_ATLAS_INSTANCE=lane-b`, a `PostMessage` click on the row, `PrintWindow`.
- Found, not fixed (B6): `--select <file>` on a cold start (no running instance) opened the folder with **no row selected** (6 of 6 launches, debug build). Forwarding to a running instance not tried. Cause not investigated; fix before or in unit F.

## B2: breadcrumb and columns (items 8, 7)
- Item 8 cause: `Breadcrumb`'s bar div had `.on_click(handler)` (X3 item 21 design: "empty part edits the path"), so any click right of the crumbs began the path edit. Now `on_empty_click` is `window_drag()`: the bar still drags the window, a click does nothing. Path editor stays on Ctrl+L / Alt+D / F4 (titlebar.rs).
- Item 7 cause (from the real settings file, `columns.disk.kind = 48` = MIN_WIDTH): double-click on a divider fits the column to its widest drawn value; Kind is empty on Mac disk rows, so it fit to 0 + 2 and was clamped and saved at 48 for good. `columns::fit_target`: no text means the default width (the saved key is removed). Cannot prove a drag did not also write 48; Julian's existing `columns.disk.kind = 48` stays until he double-clicks that divider once (or deletes the line). Not changed: drag seeding from squeezed widths.
- Checks: `cargo test -p disk-atlas columns` 8 pass (new `fitting_an_empty_column_restores_its_default`); clippy `-D warnings` clean.
- Not done: dark screenshot (input injection still does not reach the window from this session). Do by eye in unit F: click right of the crumbs; open the HFS+ image page.

## B3: selection, return, scroll (items 11, 12, 20)
- Item 11 cause: a press inside a multi-selection waits for the release (`collapse_on_release`), but the release is the row's `on_click`, hung only by `dnd_decorate`. Rows of a disk, image or archive (the HFS+ repro) and result rows got no `on_click`, so the plain click never narrowed the selection. Fixed in `dnd_decorate`: those rows now get the release handler (disk rows) or a release-only decorate (results, host-less).
- Item 12: `Navigation::go_up`, `go_to_crumb`, `go_to_flat_crumb` drop the focus (`Arrival::unfocused`); Back/Forward and opening a child already had none. `navigate_focus` (reveal a search result) still selects, on purpose.
- Item 20: `state/scroll_memory.rs` (10 min, cap 64, oldest out, key = source + node); `Explorer::follow_folder` stores the offset on leaving and `scroll_restore` puts it back when the listing is Ready. No selection restored.
- Checks: `cargo test -p disk-atlas scroll_memory` 2 pass, `navigation` 10 pass; clippy `-D warnings` clean.
- Not done: by-eye checks (Ctrl+A then click on the HFS+ image; go up; back within 10 min restores scroll) and screenshots: the window was not driven. Unit F. If the scroll is not restored on a big folder, the offset is probably clamped before the rows are measured: restore a frame later.
- Unsafe asks: none.

## B4: marquee selection (item 19)
- `state/marquee.rs` (no GPUI): `Rect`, `Mode` (Replace / Ctrl toggle / Shift add), `started` (4 px), `in_name_column`, `rows_in`, `tile_span` / `tile_positions` (grid arithmetic, gaps and the strip under a label do not hit), `scroll_speed` (edge band 28 px, linear in distance, cap 2000 px/s). `Selection::apply_marquee(base, hits, toggle)` restarts from the selection at the press at every move; `Listing::selection_snapshot` / `marquee_select`.
- Explorer: `Marquee` state, `begin_marquee` (press on empty space, or on a list row outside the Name column; icons: empty space only; the picker only in open-multiple), `marquee_move` (window-level move/up listeners hung by a canvas while a marquee exists, so the pointer is followed outside the list; a missed release ends it on the next move without the button), `marquee_update` (skips when the row or tile range did not change), `marquee_tick` (16 ms loop, scrolls with `set_offset`), `marquee_overlay` (rect: `mark` at 12 % fill, 1 px `mark` border, half the mark radius). Ctrl/Shift presses on empty space no longer clear the selection.
- Name-column rule defined once (see spec "Changes during build"). `FileRow::drag_source` puts the drag on the Name cell; B5: reuse `Explorer::in_name_column` for drop targets, and the list-level handlers for empty space are the place for "drop goes into the open folder".
- Checks: `cargo test -p disk-atlas marquee` 9 pass (incl. 100k-row arithmetic and `a_marquee_step_over_a_huge_list_is_cheap`: 1.4 ms per step in a debug build, rule 5); clippy `-D warnings` clean.
- **Not done: the dark screenshot mid-marquee and the by-eye check** (list: press right of the names, drag; Ctrl and Shift; auto-scroll at the edges; icons: press between tiles; a press on a name still drags the file; picker). `shot.ps1` input and a hold-drag script still do not reach the window from this session (app not foreground, two tries; settings restored). Unit F or a session with working input. No animation on the rectangle (it must follow the pointer exactly); reduced motion is moot.
- Risk to look at first by eye: dragging a file by its name still works (the drag source now sits on the Name cell; GPUI orders bubble listeners child first, so `press_row`'s `stop_propagation` should not stop its pending-press tracking).
- Unsafe asks: none.

## B5: drop targets and spring-loaded folders (items 10, 16)
- `state/spring.rs` (new, tested): `Spring` timer (target + since), `Stage` (Waiting / Flashing / Open), `flash_strength` (two dips; reduced motion one fade), `delay_of` (Off / Short 0.5 s / Medium 1 s / Long 1.5 s), `row_is_target`, and the app-wide `SpringState` global every target reports to. Setting `spring_delay` ("Open folders while dragging", General, default Medium; it is in the declarative table so it animates like the others).
- Item 10: `Explorer::target_at` (row arithmetic + `in_name_column` for the list; `tile_span` on a 1 px rect for icons) is the one decision. `drag_over_list` (list `on_drag_move` for DragPaths, DragEntries, ExternalPaths) stores `drop_target` (`Row(p)` or `Here`); the row outline is drawn from that state (`row_mark`, `dnd::mark`), no longer from per-row `drag_over`, so the outline and the drop agree. A row's drop handler checks `drop_is_for_row` and otherwise forwards to the open folder (`drop_paths_here` / `drop_external_here` / `drop_entries_here`, the old list closures made methods). GPUI takes the drag before a `can_drop` predicate runs, so a predicate could not pass the drop up; hence the forwarding. The open folder gets an outline round the whole list (`drop_here_overlay`, fade with `QUICK`, none when the folder takes no drop).
- Item 16: rows and tiles (folders only) and, through `dnd::accept_drops`, sidebar places and breadcrumb crumbs of the host. After the wait the outline flashes (240 ms), then `SpringState` fires and the explorer of the active window opens it (`spring_open`: `Listing::activate`, or `goto::go_to_host`). `watch_drag` (100 ms loop while a drag is over the list) steps `Navigation::go_back` once per spring-opened folder when the drag ends (drop, release elsewhere, hand-over to the OS). `Listing::navigation()` accessor added.
- Not done / limits: sidebar rows that are not host places (disk volumes, devices, pinned non-folders) and crumbs of a disk path do not spring (`accept_drops` covers host paths only). A spring-opened folder needs a pointer move before the next spring starts. Unit F by eye: hold a file over a folder name 1 s (flash, opens, drag continues, drop, window returns); drop right of the name (goes to the open folder, list outlined); icons; sidebar place; breadcrumb crumb; Settings → General. **No screenshot: a drag cannot be driven from this session** (same limit as B4).
- Also: removed a `eprintln!` from B4's marquee timing test (clippy `print_stderr`).
- Checks: `cargo test -p disk-atlas spring` 5 pass, `settings` 41, `marquee` 10; clippy `-D warnings` clean.
- Unsafe asks: none.

## B6: the file picker (item 2)
- `lumen-select` merged (`--select`, `Request::Select`). New folder button (save and folder modes), search hits can be picked, `--filter-index` and the portal's `current_filter`, the dim fades on a filter change, no permission box in the picker. `docs/file-picker.md` updated.
- Found and fixed: picker runs wrote `start.last` and `history.folders` into the user's settings.
- Found by eye and fixed: B1's rename field was invisible on the selected row (`mark` on `mark`); the filter button's chevron was stretched to a square.
- Checked in the window (dark, `shots/x9/b6-*.png`, not committed): save, folder, open-multiple, open with a search; New folder named `my set` (so Space types, B1) and Enter did not accept the dialog; a picked search hit printed its full path.
- **How to drive the window while Julian is at the PC:** `PostMessage` WM_MOUSEMOVE / LBUTTONDOWN / LBUTTONUP (client = capture pixels) and WM_KEYDOWN / KEYUP to the process's main window. The real cursor does not move. Clicks, typing and Enter work. This unblocks most by-eye checks left from B1 to B5 (not drags).
- Checks: `cargo test -p disk-atlas picker` and `portal` pass; clippy `-D warnings` clean. Not checked by eye: the dim animation (a still cannot show it), the filter menu.
- **Seen once, not reproduced:** an open picker stopped responding (about 500 s CPU, 1.9 GB) after a search for `x9-lanes` while it was still updating the 7.8 M item index and being captured. Two repeats with the same input stayed responsive. Unit F: watch for it.
- Not changed: every picker launch updates the whole search index (7.8 M items, several cores, 1.5 GB in a debug build). Worth a decision whether a picker should only read the saved index.
- Left: B7b after Julian's pick.
- Unsafe asks: none.

## B7b: accent setting (item 22) and the `--select` cold start. Lane B is done.
- Julian: "Do all 3, let me choose in settings, blue by default". Setting `accent` (blue / teal / indigo), `theme::with_accent` over the built-in themes only; palettes, `assets/themes/*`, installer `ui.rs` and `ui-design.md` are blue.
- `--select` cause and fix: see the spec's "Changes during build".
- Checks: `cargo test -p disk-atlas -- theme settings pending_selection` (accent contrast for all three, both appearances); clippy `-D warnings` clean.
- Seen in the window (`shots/x9/b7b/`, not committed): cold `--select` selects the row; blue dark and light, teal dark, indigo light; Settings → Appearance. Real settings file unchanged (scratch `APPDATA`).
- Not checked by eye: switching the accent live (it goes through the same fade as a theme change), Quick Look and the storage bar marks in each accent, the installer window, `--select` to a resident process with no window. Unit F.
- Unsafe asks: none.
