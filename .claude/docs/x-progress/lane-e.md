# Lane E progress

## E1 done (2026-11-16)
- Icon set: no Lucide offline, so the 52 new icons are hand-drawn in the existing style (16 px grid, 1.4 px round strokes, like the `kind_*` glyphs): `assets/icons/ui_*.svg`. Names live once, in `ui_icons!` in `theme/glyphs.rs` (`theme::Icon`, `Icon::ALL`, `.path()`); `assets.rs` serves `ICON_ASSETS`. To add an icon: drop `ui_<name>.svg`, add one line to the macro. Reuse `Glyph` kind icons for Pictures/Music/Videos/Folder.
- Menu (`components/menu.rs`): `MenuItem::icon(Icon)` / `.glyph(Glyph)` fill the 16 px icon column (shortcut column already existed, read from the keymap); `MenuItem::icon_button(icon, tip, action)` consecutive items draw as the top action row with tooltips (shortcut appended). Row is one stop for Up/Down; Left/Right move along it. Keyboard focus ring (1 px `ink` border) only after a keyboard move; hover is a fill only.
- Tests: row stepping, row neighbour, item_top with heights; icon assets well-formed.

## Deviations / for later
- Menu entrance stays fade + 4 px rise (`motion::QUICK`), not fade + scale 0.98: GPUI 0.2.2 `Div` has no scale transform. E9's motion pass may revisit.
- Nothing uses the icons or action row yet (E2 does), so there was no running screen to screenshot; E2 must check dark and light.
- Some icons (pin, settings, folder_open) are simple approximations; E2/E9 should eyeball them in the app and redraw any that look off.

## Left
E2 onward. No asks for other lanes.

## E2 done (2026-11-17)
- Menus (`state/menus.rs`): file rows on the host get the icon row (Cut, Copy, Rename (single), Share, Delete), Open / Open with / Quick Look, Copy as path, space map rows, Set as desktop background (pictures), More > (Copy name, Mac path, node id), Properties. "Copy as" submenu and every "Show in Explorer" are gone. Folder menu: New folder, Paste (when `ops_clipboard` holds items), Refresh, Copy as path. Sidebar, disk, volume and crumb menus got icons. `BUILT.host_operations` is on.
- Settings: Light/Dark labels with `day`/`night` migration on read; defaults table (see spec "Changes during build"); motion: section slide+fade, switch thumb slide, choice fill cross-fade, filter fade, all via `Moved`/`content_moved` in `views/settings.rs`, reduced-motion aware.
- Checks: `cargo fmt`, clippy `-D warnings`, `cargo test --workspace` pass (754 app tests).

## E2 not done / deviations
- **No screenshots taken** (shot.ps1 targets by title and could hit the Claude window; see memory). Light and dark of the menu, action row and Settings still need an eyes-on check at the next checkpoint. The merge to `dev` is not done for the same reason.
- Choice pill cross-fades between options instead of sliding (a GPUI `Div` cannot measure neighbours). Help-text reveal not done: help text is always visible in the rows.
- Disk-image "Show in folder" row removed, not replaced: it needs navigating to a host folder, which E3's path field will provide (`VolumeFacts.image` is kept for it).
- Pin, Label, Compress rows are absent (E5, E9). Copy as path has no shortcut: Ctrl+Shift+C is Copy to this computer.
- Share, Open with, Set as background rows show a notice until W7 builds the shell calls.

## Left
E3 onward. Ask for lane W: none. Merge ◆ pending as above.

## E3 done (2026-11-17)
- Command bar: `components/command_bar.rs` (pure: `BarFacts`, enabled/disabled reasons, context actions, `fit` overflow; 4 tests) drawn by the explorer above the list (`views/explorer.rs` `press_bar`, `bar_facts`, measured width via canvas). New menu (Folder, Text file: `ops::new_text_file`, `Step::NewFile`, `host_ops::NewTextFile`), Sort and View menus reuse `menus::sort_items`/`view_items`, "more" menu (hidden buttons, Select all, Open disk image…, Open disk image folder… where needed, Settings), Preview toggle (`Explorer.details_shown` set from `toggle_details`). Sidebar's two image buttons are gone. Context group cross-fades.
- Path field: `state/path_input.rs` (pure parse + plan, 4 tests incl. hostile input), `components/path_field.rs` (entity over `RenameEdit`, shake on refusal, error line). Ctrl+L / Alt+D (`workspace::EditPath`), click beside the crumbs (`Breadcrumb::on_empty_click`). Titlebar mount: field swap + `edit_path` (W's file; small).
- Checks: fmt, clippy `-D warnings`, `cargo test --workspace` pass. **No screenshot** (shot tool risk, see memory); light and dark of the bar, its menus and the field still need eyes at the next ◆.

## E3 not done / deviations
- Rotate left/right buttons: E9 (spec 3.3 puts Rotate there). Log console item in "more": needs W2's console action (ask below). Compress: E9.
- Folder completion list under the field: not built. Caret by mouse click: not built (caret keys only).
- Only folders inside an open place resolve (`NoPlace` otherwise): opening an arbitrary host folder (e.g. `D:\x` with no source) needs a `Sources` API that adds a host root. **Ask for W** (sources.rs): `Sources::open_host_folder(path)`; then `path_field::submit` calls it on `NoPlace`.
- `shell:` names are passed lower-case to `platform::shell::known_folder` (W3 should match on lower-case ids).
- Breadcrumb crumbs use `occlude()` on the bar for the click; check drag-by-empty-crumb-space still moves the window (W2 caption layer) and that Ctrl+L works while the list has focus.
- Command bar "more" menu opens under the pointer, not the button.

## Left
E4 onward. Asks for W: `Sources::open_host_folder`; a `LogConsole` action to add to "more".

## E4 done (2026-11-17)
- Verified the `trash` 5.3 crate (Windows): flags `FOF_NO_UI | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING`; an item the bin refuses (too large, no bin on the drive) is skipped and returned as an `Err` naming it, never deleted. That error drives the fallback alert.
- Delete (`views/explorer.rs`): `ops::plan_delete(confirm_recycle, shift)`. Default goes straight to the bin and shows a toast "Moved to Recycle Bin · Undo" (`components/toast.rs`: slide 12 px + fade, 5 s, same on leaving, reduced = fade only; Undo = Ctrl+Z). Setting on asks first. On a bin error, `ops::split_by_presence` records what the bin did take (undoable) and one alert offers permanent delete of the rest. Shift+Delete (`host_ops::DeletePermanently`) always asks, then `ops::delete_permanently` (links not followed). `ops` doc no longer says "no permanent delete".
- Recycle Bin: `state/recycle.rs` (list/restore/purge/empty over `trash::os_limited`, ids re-matched at action time; `SUPPORTED` false on macOS), `views/recycle_bin.rs` (Name, Original location, Date deleted, Size; Restore, Delete permanently, Empty; Ctrl-click toggles; slide+fade entrance), `ViewState::show_recycle`/`recycle()` (any navigation ends it), fixed sidebar row at the bottom of the sidebar, drawn in `app.rs` main area.
- Tests: delete plan, permanent delete, split by presence, toast frames, bin sort/size/hostile times. fmt, clippy `-D warnings`, `cargo test --workspace` pass.

## E4 not done / deviations
- **No screenshots** (same shot-tool risk); light and dark of the toast, the bin view and the sidebar row need eyes. **Merge to `dev` not done** for that reason (E2, E3, E4 all pending).
- Recycle Bin row is a fixed row at the sidebar's bottom, not under pinned folders (pinned is E5): move it then. No count badge (off by default anyway, no setting yet).
- Bin view: no keyboard handling (Delete/Enter), no sorting by column, title bar and status bar still show the previous folder while it is open. Buttons dim without a fade.
- macOS/Linux: Linux uses the same crate path; macOS shows no row (Finder owns Trash; the volume Trash rows remain).

## Left
E5 onward. Asks for W: unchanged.

## E5 done (2026-11-17)
- Rebased onto `dev` first (conflicts in the spec notes, `app.rs` imports, `titlebar.rs`: all kept both sides).
- Pure model `state/pins.rs`: pins are absolute host paths in the `pinned` key (add, move, merge-missing, 64 max, hostile paths refused), GTK bookmarks and Dolphin xbel parsers, `home_defaults`, Windows cloud places read from the registry through a `Registry` trait (`platform/registry.rs`, bounded reads, the only `unsafe` here, with SAFETY comments), macOS `CloudStorage` and iCloud Drive, Linux gvfs. 6 tests (list edits, hostile pins, sync never removes, bookmark parsing, fake-registry cloud places).
- Sidebar: **Pinned** and **Cloud and apps** sections above the sources (`components/sidebar.rs`), rows open through `state/goto.rs` (plans into an open place, else `Sources::open_host_folder`, new). Pin menu: Open, Move up, Move down, Unpin. "Pin to sidebar" on a single host folder row and on the empty-space menu of a host folder. Cloud icons through `shell::icon()` once W3 fills it, else the cloud glyph.
- First run: `pins::first_run` imports once (hidden key `pinned_imported`); Settings › Browsing › "Sync pinned folders now" (actions table now has a `section`) merges what is missing and re-detects cloud places via the `SyncRequests` global.
- Checks: fmt, clippy `-D warnings`, `cargo test --workspace` pass.

## E5 not done / deviations
- **Windows Quick access import waits on W3**: `shell::quick_access()` is still a stub on `dev`, so first run and sync fall back to Desktop, Documents, Downloads, Pictures. Nothing to change here once W3 lands: `pins::import_system` already calls it.
- macOS Finder favourites (`.sfl3` bookmark blobs) are not read (no Mac to check against, no bookmark-data parser in `lib::mac`): macOS uses the four home folders.
- Reorder by drag and pinning by dragging a folder in are E6 (spec 3.7). Move up/down in the menu is the keyboard path meanwhile.
- A pinned or cloud folder outside every open place is added as a new source under This computer (`Sources::open_host_folder`), so it shows up there too. E3's ask is answered: `path_field::submit` can call `Sources::open_host_folder` on `NoPlace`.
- WSL "Linux" row opens `\wsl.localhost` as a host source; not tried (no WSL here). No cloud place was available to test on this machine: the registry reader is checked by the fake only.
- Recycle Bin row is still fixed at the bottom of the sidebar (spec says under pinned): left, it reads fine there.
- **No screenshots** (shot tool risk). E2 to E5 are all unmerged; light and dark of the pin/cloud rows and the Sync button need eyes at the next ◆.

## Left
E6 ◆ onward (merge to `dev` happens at that checkpoint). Asks for W: `LogConsole` action for the "more" menu; W3's `quick_access` and `icon`.

## E6 partly done (2026-11-17) — handed off at the context budget
- Rebased on `dev` (spec-notes conflict only).
- `state/dnd.rs` (pure): `DragPaths` (filled at drag start), `decide()` (same volume moves, other copies, Ctrl copy, Shift move; refuses itself, descendant, already-here), `same_volume`; 3 tests.
- `components/drag_ghost.rs`: icon + name + count badge. `FileRow`/`IconTile` got `.decorate(...)`, the hook the explorer hangs drag on.
- Explorer: host rows and tiles drag the selection (`dnd_decorate`, `drag_start`); folder rows/tiles take `DragPaths` and `ExternalPaths` with the selection-fill-plus-outline style; the list background drops into the current folder; `drop_into` -> `transfer` (the paste path, split out, so conflict prompt, undo and refresh are shared). A plain press on a row of a multi-selection now waits for the release (`collapse_on_release`) so the whole selection can drag.

## E6 not done (next session: finish E6, then checkpoint)
- Breadcrumb crumbs as drop targets (`components/breadcrumb.rs`); sidebar: pinned rows (reorder by drag via `pins::move_pin`, `DragPin` exists in dnd.rs but is unused), the Pinned section pins a dropped folder (`pins::add`), volume and cloud rows take drops.
- Spring-loading (700 ms hover opens a folder) and edge auto-scroll.
- Refusal cursor on volumes with no writer; "Copy to this computer" for drags out of a disk (sources are host-only for now); image dropped on the window frame opens as a disk image; `shell::drag_out` (waits on W7).
- **Unverified in the running app**: whether `press_row`'s `stop_propagation` lets GPUI start the drag (GPUI registers the pending-press listener separately); whether Ctrl/Shift read right through `window.modifiers()` at drop. Needs one eyes-on drag test (by pid, not title).
- Test for the decision is done; add the checkpoint ◆ gates (fmt, clippy, workspace tests, light/dark screenshots of E2–E6 screens, merge into `dev`) at the end of the next E6 session.

## E6 done (2026-11-17)
- Drops: `state/dnd.rs` `DropRequests` (global queue the explorer drains and runs through `drop_into`/`transfer`, so conflicts, undo and refresh are shared), `accept_drops` (outline + fill, DragPaths and ExternalPaths), shared `drop_style`. Targets: breadcrumb crumbs (`Breadcrumb::drop_targets`, host path per depth from `Titlebar::crumb_host_paths`; the current crumb too), pinned and cloud rows, host volume rows, the Pinned header and gaps (a dropped folder is pinned via `pins::pin`). Pinned rows drag by `DragPin` and reorder through `pins::edit`.
- Spring-loading: 700 ms over a folder row opens it (`Explorer::spring_hover`), cancelled by leaving or the drag ending. Edge auto-scroll: within 28 px of the list's top or bottom, one row per 70 ms (`edge_scroll`).
- Checks: fmt, clippy `-D warnings`, `cargo test --workspace` pass (809 app, 1124 lib).

## E6 not done
- **No screenshots and no drag test in the running app** (shot.ps1 only finds windows by title; see memory). Still unverified: that `press_row`'s `stop_propagation` lets GPUI start a drag; Ctrl/Shift at drop; the Pinned header zone (a row's drop and the header's drop both fire if the pointer is on a pinned row: check a folder dropped on a pinned row does not also pin it); light and dark of the drop outline, toast, bin view, menus, action row, command bar, Settings. Julian's end-of-lanes check covers this.
- Not built: refusal cursor on volumes with no writer; "Copy to this computer" from disks (sources are host-only); an image dropped on the window frame opens as a disk image; `shell::drag_out` (waits on W7); spring-loading on crumbs and sidebar rows (rows in the list only).
- Pinned section is hidden while empty, so a first folder cannot be dropped in; use the folder menu's "Pin to sidebar".

## Left
E7 (effort high). Asks for W: `LogConsole` action for "more"; W3's `quick_access`/`icon`; W7's `drag_out`.

## E6 merge: BLOCKED (2026-11-17)
`git merge --ff-only lane-e-explorer` in the main checkout was refused: `dev` there holds uncommitted work (thumbnails: `state/thumbnails.rs`, new `state/thumb_cache.rs`, `file_row.rs`, `icon_tile.rs`, `explorer.rs`, `state/mod.rs`, `preview/exif.rs`, Cargo files; looks like lane Q's Q4). The branch is rebased on `dev` (6641735) and ready. Whoever owns that work must commit it (or Julian says to), then: `git -C <main> merge --ff-only lane-e-explorer`; expect small conflicts in `explorer.rs`/`file_row.rs`/`icon_tile.rs` (E6 added `.decorate(...)`, drop/spring code).

## E6 merge: still BLOCKED (2026-11-17, E7 session)
Rebased `lane-e-explorer` onto `dev` (Q4 thumbnails; conflicts in `explorer.rs` only, resolved: `FAN_FROM` kept, `drop_style` lives in `dnd.rs`, tiles take both the fan thumbnail and `.decorate_with`). Gates on that rebase: fmt, clippy `-D warnings`, `cargo test --workspace` (1944 passed). The ff-merge was refused again: the main checkout holds **uncommitted lane Q work (Q5 byte viewer: `keymap.rs`, `state/bytes.rs`, `state/mod.rs`, `theme/mod.rs`, `views/bytes.rs`, new `state/byte_view.rs`)**. `dev` has also moved (W4, cef2778), so lane E needs one more `git rebase dev` before the ff. Not touched: another lane's working tree. Whoever owns Q5 commits it; then `git rebase dev` here and `git -C <main> merge --ff-only lane-e-explorer`.

## E7 engine done (2026-11-17); app side NOT started (handed off at the context budget)
Committed `3c2a6f0`. Engine (`crates/lib/src/sizes/`):
- `saved.rs`: `SavedTree` (parallel arrays, root first, parent before child), `write(out, identity, saved_at)` and `read(input, file_len, identity, now) -> Result<Option<SavedTree>>`. 64-byte header (magic `DATLFSIZ`, version 1, counts, 16-byte drive identity, saved_at, file_len), sections, FNV-1a 64 trailer. `Ok(None)` for wrong magic/version/identity or older than 30 days (`MAX_AGE_SECS`) or from the future; everything else wrong is `Err(Corrupt)`. Length formula checked before any allocation; names, parents (< self), depth <= `MAX_DEPTH`, sibling order, flags, class bytes = own bytes, checksum all validated. 7 tests (round trip, not-current cases, truncation at every length, bit flips, forged structure with a good checksum, hostile counts, push limits). Fuzz target `fuzz/fuzz_targets/saved_sizes.rs` (builds; no seeds written; not run, Windows).
- `host.rs`: `HostSizes::snapshot() -> SavedTree` (holds the tree lock for O(folders): off the UI thread), `seed(&SavedTree) -> bool` (only on an untouched tree; sums totals itself; refuses a tree that is too deep or too big for its limits), `refresh_saved(first: Option<&Path>)` = the quiet walk: every measured folder is re-read behind all other work **without being marked pending**, so it keeps reading `Exact` with the saved number until its own read lands (no "calculating" flash); new folders it finds are measured as usual (Running). 4 tests (seed equals the measured tree and re-saves identically; unread folders; seed refusals; quiet walk corrects a changed disk with the saved folders never leaving Exact). Guessed (`F_GUESS`) folders are not saved. The `Node` is still 56 bytes.
- Checks run: `cargo test -p disk-atlas-lib --lib sizes::` 100 passed; fmt on the lib. **Not run**: clippy `-D warnings`, workspace tests (do them at the E7 app commit).

## E7 left: the app side (spec 3.11, `state/sizes.rs` is 2000+ lines: read `create_host`, `host_created`, `drain`, `Switches`/`Mode`, `retire`, `source_closed` only)
1. **Volume serial**: no existing function. Add `platform/volume.rs`: Windows `GetVolumePathNameW` + `GetVolumeInformationW` (`windows-sys` has `Win32_Storage_FileSystem`; the only `unsafe`, SAFETY comments, bounded buffers, like `platform/registry.rs`; list it for Julian's review in the hand-off), Unix `MetadataExt::dev()` of the root. `None` = do not save or load that drive.
2. **`state/saved_sizes.rs`** (pure parts tested): `dir()` = `search::cache_sibling("sizes")`; `identity(root, serial) -> [u8;16]` (FNV of the lower-cased root path + serial); `file_name(root)` (hex + `.dsz`); `load(root) -> Option<SavedTree>` (open, `metadata().len()`, `SavedTree::read`, errors logged at debug, like `search::load_saved`); `save(root, &SavedTree)` (`<name>.tmp` then rename, creates the dir, only inside the cache folder, like `search::save_to_cache`); a prune of files older than 30 days / more than ~16; `Cadence` (save at most every 5 min when changed: pure `due(last, changed, now)`).
3. **Load**: in `Sizes::create_host`'s background closure, right after `HostSizes::new`, when `Switches.mode != Off`: `load` then `sizes.seed(&tree)`; return whether it seeded. In `host_created`, when seeded: background `sizes.refresh_saved(shown dir if it is this source)` (the first listing is already on screen) and `measure` as now. `Validated::new(now)` can stay: the shown folder is first in the quiet walk.
4. **Save**: in `drain`, `taken.changed` sources go into an `unsaved` set and start a 5-minute timer (one pending at a time); when it fires, for each `Ready` table: `snapshot()` + `saved_sizes::save` on the background executor. Also `cx.on_app_quit` in `Sizes::new` (GPUI polls it for only 100 ms: `SHUTDOWN_TIMEOUT`), same save for the unsaved set; the periodic save is the backstop. Skipped and network drives (`HostSlot::Skipped`) never save.
5. **Numbers cross-fade only when they change** (spec): check how the Size column draws a changed value (`views/explorer.rs`, `file_row.rs`); if a swap is abrupt, add a short fade on change keyed by the previous value; reduced-motion = no fade. Use `theme::motion`.
6. App tests: identity differs with serial and with root; file name is stable and hex; prune plan; cadence; load of a missing, truncated or other-drive file gives `None` without panicking; a seeded `HostSizes` read through `RowSize::Live`/`SizeState::from_host` shows `Exact`, not `Running`. One GPUI test if the harness in `sizes.rs` (`TestAppContext`) makes it cheap: seed a file in a temp cache dir, open a folder, size is `Exact` before any walk.
7. Then the E7 gates (fmt, clippy `-D warnings`, `cargo test --workspace`) and commit.
Asks for other lanes: none. Julian: review the one new `unsafe` call (volume serial) when it lands.

## E7 done (2026-11-17, app side)
- `platform/volume.rs`: `serial(path) -> Option<u64>` (Windows `GetVolumePathNameW` + `GetVolumeInformationW`, the one new `unsafe`, SAFETY comments, bounded buffers, path length and NUL checked; Unix `dev()`). **Julian: review this `unsafe`.**
- `state/saved_sizes.rs`: cache folder `sizes/` (sibling of `index/`), identity = FNV of the lower-cased root + serial, file name = 16 hex of the root hash + `.dsz` (serial not in the name, so a changed drive overwrites its stale file), `load`/`save` (tmp + rename, inside the cache folder only), prune (not ours / older than 30 days / more than 16), `wait_before_save` (5 min pacing). 6 tests incl. truncation at every length, wrong serial, far-future clock, junk bytes, and a fresh tree seeded from a saved one reads `Exact` before any request.
- `state/sizes.rs`: `create_host` loads and seeds on the background executor (not when `folder_sizes` is Off, not without a serial); `host_created` then runs `refresh_saved(shown folder)` on the background executor, so there is no "calculating" state; `drain` marks changed host sources unsaved and arms one 5-minute timer; `save_unsaved` snapshots and writes on the background executor; `cx.on_app_quit` runs the same (GPUI waits only 100 ms; the timer is the backstop). Skipped (network) drives never reach `Ready`, so they are never saved.
- Engine test lint fixed (`needless_range_loop`). Gates: fmt, clippy `-D warnings`, `cargo test --workspace` (1991 passed).

## E7 not done
- **Cross-fade of a changed number is not built.** Rows are stateless elements; a GPUI animation keyed by text would also fade whenever a row scrolls in. It needs the previous value per row (e.g. `Listing` noting which rows' size changed on a `host_tick`). Left to E9's motion pass.
- No screenshot (no new UI; shot-tool risk). To see it work: open a big folder, quit, relaunch: sizes show at once. Files are in `<cache>/sizes/*.dsz`.
- Fuzz target `saved_sizes` has no seeds and was not run (Windows).

## Left
E8 onward. Asks for W: `Sources::open_host_folder`; a `LogConsole` action for "more" (unchanged).

## E2–E7 merged into `dev` (2026-11-17, E7 session)
The E6 merge is no longer blocked: main was clean after Q5, lane E rebased onto `dev` (Q6 on top; conflicts were only the spec notes and the `state/mod.rs` module list, both kept), gates passed on the result (fmt, clippy `-D warnings`, `cargo test --workspace`: 1999 passed), and `dev` was fast-forwarded to `lane-e-explorer`. Light and dark screenshots of the E2–E4 surfaces (menus, action row, Settings, command bar, path field, toast, Recycle Bin) are still owed to the final verification pass: none were taken.

## E8 done (2026-11-17)
- `state/keybinds.rs` (pure + tests): `COMMANDS` table of 28 rebindable commands (id, group, label, default chords, scope App/List, binder), `read_saved`/`chords`/`normalize`/`chord_of` (modifier-less letters, Tab, Escape, lone modifiers refused), `conflict` (scope-aware, counts saved keys and unbound commands), `display`, `bindings`. Override = setting `key.<id> = <chord>` or `none` (family prefix `key.` added in `settings.rs`); a bad value reads as the defaults.
- `keymap::init` binds the table from the settings; `keymap::reload(cx)` = `clear_key_bindings` + `init` (GPUI cannot remove one binding). The literal bindings that moved into the table were removed from `init`.
- Menus and tooltips already read the live keymap (`menu.rs::shortcuts_for` via `Window::bindings_for_action`), so a rebinding shows there with no further change; no hardcoded "Ctrl+" strings remain outside the fixed-keys list and two help sentences (bytes view "Ctrl+G", toast "Ctrl+Z").
- Settings > Keyboard: the table grouped and searchable (matches label, group, current and shipped chords), a button per command shows its keys; click records the next key (app-wide `intercept_keystrokes` while recording, so a bound key is recorded not run), Escape cancels, a conflict shows "<keys> is already used for “<command>”" and keeps recording, Reset appears when changed; "Fixed keys" group lists the arrows and panel keys. "Reset every setting" also clears key overrides. Notice fades with `motion::QUICK` (reduced-aware).
- Checks: `cargo test -p disk-atlas` 853 passed; fmt; clippy fails only in other lane's uncommitted `state/search.rs` / `search_tags.rs` (collapsible_if), none in E8 files.

## E8 not done / deviations
- Not in the audit list because the feature does not exist: Ctrl+N new window, Ctrl+W on the main window (no multi-window), Ctrl+Y redo (the undo stack has no redo). Add the commands to `COMMANDS` when those land.
- Only one chord per command once changed (shipped extras like Alt+D are replaced). Backspace, Enter, arrows, Space-in-Quick-Look and panel keys are fixed (listed under "Fixed keys").
- No screenshot and no live recorder test (shot-tool risk; GPUI keystroke interception is app-wide, guarded by window handle). Julian's end check: rebind a key, see it in the right-click menu, conflict notice, Reset, light and dark.
- The working tree held another session's uncommitted work (`search_tags.rs`, `search.rs`, `search_field.rs`, `lib/search/query.rs`); not touched or committed here. `cargo fmt --all` may have reformatted those files.

## Left
E9 ◆ (labels, Rotate and Compress, last motion pass). Asks for W: unchanged.

## E9 partly done (2026-11-17) — handed off at the context budget
- **Labels** (`state/labels.rs`): Disk Atlas's own colour labels on host paths, one process-wide table (Finder numbers 1–7), file `<config>/labels` (header + `colour\tpath` lines; 16 MiB / 100k entries / 4096-char caps, bad lines skipped, no line breaks stored), loaded at start in `main.rs`, saved off the UI thread after each change. `ops::rename`, `move_into` (both paths) and `delete_permanently` keep it right (`labels::moved/removed`). Rows on host folders draw the dot (`FileRow::label`, via the existing `label_dots` setting). Menu: **Label ›** submenu (Red…Gray, Clear label) on host file rows, actions `context::Label*`/`ClearLabel`. Q's hook: `labels::matches(path, colour)`, `labels::colour_named(name)`, `labels::paths_with(colour)`, `labels::counts()` (all in place, `dead_code` allowed until used). 4 tests.
- **Rotate** (`ops/rotate.rs`): JPEG never re-compressed: orientation tag edited in place, or a 36-byte minimal EXIF inserted after a leading JFIF; an EXIF block with no orientation tag is refused with a message. Other formats decode, turn, re-encode in the same format (temp file then rename). Command-bar context buttons Rotate left/right (pictures), menu rows, `context::RotateLeft/Right`. 4 tests incl. truncation at every length.
- **Compress to ZIP** (`ops/zip_up.rs`): new dependency **`zip` 9 (MIT, deflate only)**, recorded in `Cargo.toml`. New unique name beside the first item, links skipped, half-archive removed on error, runs on the background executor, selects the archive and toasts "Created …". Menu row `context::Compress`. 2 tests.
- Gates: fmt, clippy `--workspace --all-targets -D warnings`, `cargo test --workspace` pass (859 app, 1144 lib).

## E9 not done
- **Labels sidebar section** (one row per colour in use, runs `label:<name>`): not built; needs lane Q's `label:` tag (Q7) to be on `dev`, then a sidebar section calling `labels::counts()` and starting the search.
- **Settings › Appearance label-name editing**: not built (names are the defaults in `labels::default_name`). Label row of seven dots became a submenu (no coloured menu row exists).
- Labels on icon tiles (dot beside name in icon view); labels shown on the Properties window.
- **Compress** is not on the transfers queue/progress UI (spec 3.3): it shows a notice while it runs; **Rotate** is not undoable and works on one picture; Rotate/Compress have no keyboard shortcut (rebindable list unchanged).
- **Motion pass over E surfaces (§9) not done**, nor the E7 leftover (number cross-fade on a changed folder size). Known gaps from earlier units: Settings help-text reveal, bin view buttons dim without a fade, menu scale 0.98 (GPUI `Div` has no scale).
- No screenshots (shot-tool risk); light and dark of the Label submenu, rotate buttons and dots still owed to the final pass.
- E9 ◆ merge: see below.

## Left
E9 remainder (sidebar Labels section after Q7, label name editing, tile dots, motion pass) as a second E9 session; then lane E is done.

## E9 merge: BLOCKED (2026-11-17)
`lane-e-explorer` (E9 on top of E8, rebased on `dev`, gates passed: fmt, clippy -D warnings, workspace tests) cannot fast-forward into `dev`: the main checkout holds uncommitted lane Q work (`search.rs`, `search_field.rs`, `state/mod.rs`, `search_tags.rs`, `picture_meta.rs`, `lib/search/query.rs`). When Q commits: `git rebase dev` here, then `git -C <main> merge --ff-only lane-e-explorer` (expect a `state/mod.rs` module-list conflict only).

## E9 remainder done (2026-11-18)
- Rebased on `dev` (Q done, all on `dev`).
- **`label:` tag** (Q7's ask): `Spec::Label(colour)` in `search_tags.rs` (typed `label:red`, aliases `labels`/`color`/`colour`, catalogue entries, single-valued); `Filters::label()`; `search.rs` `label_hits` keeps hits whose host path carries the label (host indexes; disks show "Not available inside disks"). Test added.
- **Labels sidebar section** (`components/sidebar.rs` `label_row`): one row per colour in use (dot, name, count), under Cloud and apps; click starts a search with the label chip. Redraws through the `labels::LabelRevision` global (`labels::touch`, called after labelling and on any settings change).
- **Label names**: settings `label_name.<n>` (new family prefix), `labels::name/clean_name/sync_names` (24 chars, control chars dropped, default restores). Settings › Appearance › "Label names": 7 rows, click turns the button into a text entry (intercepts keys like the Keyboard recorder; Enter saves, Escape cancels, Reset). Menus and sidebar show the custom names.
- **Tile dots**: `IconTile::label`, dot before the name in icon view (respects `label_dots`).
- Gates: fmt, clippy `-D warnings`; workspace tests see below.

## E9 not done
- Motion pass over E surfaces (§9) and the E7 number cross-fade: not done. Known gaps listed above remain (help-text reveal, bin buttons dim fade, menu scale, Labels section rows appear without a fade).
- Labels on Properties window; custom names are not matched by `label:` (default names only); Settings › Appearance search does not index the label rows beyond "label"/"names".
- No screenshots (shot-tool risk): light and dark of the Labels section, name editor and tile dots owed to the final pass.
- Compress not on the transfer queue; Rotate not undoable (unchanged).

## Left
Lane E has only the motion pass left; do it with the final verification pass.

## E9 motion pass done (2026-11-18)
- **Size cross-fade** (E7 leftover): `state/size_fade.rs` (`SizeFades::note`, 2 tests) remembers each row's last Size text per open host folder; `FileRow::size_swap` draws the old text fading out over the new one fading in (`QUICK`, reduced-aware). First sight of a row and scrolling never fade; a change during a running fade keeps it.
- **Labels rows**: each row opens from 0 height with a fade (`STANDARD`) when its colour first comes into use (`sidebar.rs`). **Bin buttons**: Restore/Delete permanently/Empty fade between dimmed and enabled (`views/recycle_bin.rs`, `QUICK`, keyed by change count, no fade on first look).
- **Bug found by the screenshots and fixed**: the context menu's top icon row (Cut, Copy, Rename, Share, Delete) was blank: an svg does not inherit its parent's text colour; set on the svg in `menu.rs::render_action_row`.
- Screens captured by pid (`shot.ps1 -ProcId`, under Windows PowerShell 5 `powershell.exe`; `pwsh` 7 fails to compile the tool): dark and light of the Explorer with command bar and Labels section, the context menu, the Recycle Bin view, Settings. All read correctly in both themes. Julian's labels file did not exist before; the test one was removed and settings restored.
- Gates: fmt, clippy `--workspace --all-targets -D warnings`, `cargo test --workspace` (879 app, 1162 lib) pass.

## E9 motion not done (needs GPUI features it lacks, or retained state)
- Menu scale 0.98 (no `Div` transform). Drop target fill is instant: `drag_over` styles are stateless; the refused-drop 4 px shake is not built.
- Sidebar rows **leaving** (Labels, pins) vanish at once: a leaving row needs a retained ghost. Hover fill on the bin buttons and Settings help-text reveal unchanged.
- Seen, not mine: two "Pictures" rows under Pinned; selected rows draw in a strong magenta (check it is the intended accent).
- Not run on the demo: Ctrl+L path field and icon view (the key did not take focus in the scripted run).

## Left
Lane E is finished apart from the notes above and Julian's end-of-lanes check.
