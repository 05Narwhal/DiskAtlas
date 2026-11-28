# Lane W progress

Worktree `.worktrees/y1-w`, branch `y1-w-window`. Julian's uncommitted `Cargo.toml` and `Cargo.lock` are copied into the worktree (atlas crate versions) and never staged.

## W1 (tab model, strip, window buttons up, path bar to the search box)

Done:
- `state/tabs.rs`: `Tabs<S>` (pure: open right of active, activate, close with right-then-left neighbour, close others / right, move, cycle, nth) with six tests.
- `state/navigation.rs`: `NavSnapshot`, `Navigation::snapshot` / `restore` (one change event, no new history entry, empty snapshot clears), `retain_sources` (drops an ejected source's entries) with a test.
- `components/tab_strip.rs`: the strip (`TabStrip`, `TabItem`, `TabRequest`): folder icon, title, close button (active or hover), middle-click closes, `+` button, new tab grows in, active and hover fills fade (reduced motion honoured). Tokens `size::TAB_BAR` / `TAB_WIDTH` / `TAB_WIDTH_MIN` / `TAB_DRAG_GAP` / `TAB_NEW`, icon `plus.svg`.
- `components/titlebar.rs`: two rows. Upper: tabs, `>= 48 px` empty drag area, Settings + window buttons (moved up). Lower: back, forward, path to the search box. Only the upper row carries the caption drag layer.
- `app/tabs.rs` (`Workspace`): `TabSnapshot`, capture / restore, `sync_tabs` (titles follow the folder), `new_tab`, `activate_tab`, `close_tab` (last tab closes the window), `step_tab` for W3's keys.

Decisions: a new tab opens the start folder (no This PC location exists). The tab's scroll is the explorer's existing 10-minute folder memory, not new plumbing. Selection is saved as the cursor row name and put back through `Arrival.focus`.

Left for W2: reorder, tear-off, merge, close-shrink motion, tab context menu (New tab, Duplicate, Move to new window, Close others, Close to the right; the model methods exist), session restore of tabs. W3: Ctrl+W/T/Tab/1..9 call `Workspace::close_tab` / `new_tab` / `step_tab` / `activate_tab`.
Hidden tabs follow the sources: `NavSnapshot::refresh` (drops an entry whose source is gone, points one at the source's current filesystem) runs over every tab on `SourcesEvent::Replaced`, `Removed` and `WritingChanged`, and again at restore, so a hidden tab never browses a stale mount or keeps a writer's filesystem alive.
Closing the last tab runs the window's own close guard (`CloseGuard`, the question about a copy still running), shared with the close button; W3's Ctrl+W uses `Workspace::close_tab`.
Known limits: an archive open only in an inactive tab can be closed by the 8-archive LRU (Sources only tracks the live navigation); that tab then falls back through `refresh`. The Recycle Bin and the disk view are not in a snapshot: a tab that was showing one returns to its folder. Selection is the cursor row only.

Advisor calls: (1) before the approach: one live entity set plus snapshot swap, restore order, occlude every tab over the drag layer, accent only for selection; (2) before the commit: stage `plus.svg` by name, hidden tabs must follow `swap_fs`/`Removed` (fixed with `refresh`), last-tab close must go through the copy guard (fixed), a `TAB_CLOSE` token (fixed), reword the drag line (done).

## W2 (reorder, tear-off, merge, tab motion, tab menu)

Done:
- `state/tab_drag.rs` (pure): `lefts`, `slot_for` (slot under the dragged tab's middle), `torn` (40 px above or below the strip), `on_strip` (another window's top band), `DRAG_START` 4 px; three tests. `state/tabs.rs`: `take` (a tab out, with the neighbour to show) and `insert_at`, two tests.
- `components/tab_strip.rs` rewritten around motion: one plate that slides between tabs on a switch (replaces W1's per-tab fade), grow-in kept, shrink-out of a closed tab (ghost in its slot), neighbours slide aside during a reorder and the dragged tab settles into its slot on release, a placeholder holds the slot and collapses when torn off. Pointer: press, then past 4 px a drag; window-level listeners registered from a canvas so moves and the release arrive outside the strip and the window (Windows captures). Reduced motion: no slides, grows or plate travel. The strip measures every tab with a canvas (`Layout`) and reads it one frame later; one trailing frame after any motion measures the rest.
- Tab context menu (right-click): New tab, Duplicate tab, Move to new window, Close other tabs, Close tabs to the right; disabled rows when they would do nothing.
- `app/tabs.rs`: `Move`, `Drop` (merge into another window's strip, else tear-off at the pointer), `Duplicate`, `ToNewWindow`, `CloseOthers`, `CloseRight`, `take_tab`, `adopt_tab`, `seed_tab`. `main.rs`: `open_main_window_with_tab` (origin or cascade, shows the tab instead of the start folder). `views/aux_window.rs`: `main_windows`. A window's only tab can be merged (the window then closes through the copy guard) and cannot be torn off.

Checked: `cargo check`, focused tests (`tab`), clippy `-D warnings` on `disk-atlas`. In the running app (scratch profile, posted mouse messages): tabs open and grow in, reorder by drag (screenshot mid-drag: lifted tab, neighbours), tear-off by a drag 180 px down (screenshot mid-drag: slot collapsed; after release the new window opened with the tab).

Checked by eye after the rebase (scratch profile, posted messages, PrintWindow shots): the context menu (all five rows shown; Duplicate, Move to new window and Close tabs to the right ran), a merge of a window's only tab into another window's strip (tab joined and active, source window closed; with other windows open the copy guard closes at once, so a declined guard cannot leave a tab twice), tear-off (slot collapsed, lifted tab, new window). Found and fixed: a click faster than a frame left its press pending (the window-level listeners exist only from the next paint), so the next move started a drag with no button down; the tab's own left mouse-up now ends the press. Not checked by eye: light theme (unit Z), mixed-DPI monitors. Not done: **session restore of tabs** (spec §4 line 90) is **W3's first job** (nobody else owns it): persist host paths of every tab plus the active index under a dynamic settings key next to `start.last`, and reopen them in `show_start` when `start_at` is `last_place` and the window has no `here`.

Local note: the worktree's `Cargo.toml` and `Cargo.lock` were refreshed from the main checkout (Julian's atlas crate versions moved to 26.0.3-a); never staged.

Advisor calls: (1) after the reading: `Sources` is shared by every window, so a snapshot moves between windows unchanged (no host-path carry); custom pointer tracking beyond the strip, not GPUI `on_drag`; slide the plate; defer cross-window work; add tests for slot, tear distance and band hit test; session restore under a dynamic key.

Advisor (2): before the commit: check the last-tab merge when the guard declines (cannot happen: it asks only for the last main window), amend the message without trailer (done), look at merge and the menu by eye (done), re-check after the rebase (done: check, 48 tab tests, clippy), session restore passed to W3.

## W2 re-run (2026-11-28)

W2 was already done, committed and fast-forwarded into `dev` (HEAD `7fda7d1` is an ancestor of `dev`); nothing was rebuilt. The worktree holds **uncommitted W3 work from an earlier attempt** that is not in any commit and not described above: `keymap.rs`, `state/keybinds.rs` (a `Preset` enum, 321 lines), `state/settings.rs` (a `key_preset` choice), `views/settings.rs`, `app.rs`, and `main.rs` (`show_start` -> `start_window`, which needs a matching `Workspace::start_window` in `app.rs`). W3 should read that diff first, finish or discard it, and not trust it as checked. Session restore of tabs is still W3's first job.

dev fast-forward pending: this progress note (`7554ef8`) sits on `7fda7d1`, which `dev` already contains; `git rebase dev` is blocked by the uncommitted W3 edits above (not stashed, not committed). W3 should rebase once it has committed or discarded them.

## W3 (Ctrl/Cmd+W and the tab keys, presets, Settings → Keyboard, session restore)

Done: the earlier uncommitted attempt was kept and finished. `Preset` (Windows, macOS, Linux; `auto` follows the OS) in `state/keybinds.rs`, setting `key_preset` (Settings → Keyboard), `keymap::reload` on a change, so menus and the shortcut list follow live. Tab keys: Ctrl/Cmd+T, W, Tab, Shift+Tab, 1..8, 9 = last tab (Linux preset: Alt+1..9; macOS: Cmd+Shift+[ and ], no Cmd+N because Finder gives those to views). View keys moved to Ctrl+Shift+1..3 on Windows. Enter is the rebindable `open_item` (the Mac preset gives Enter to rename). Ctrl+Tab cycles Quick Look's tabs while it is open, else the window's. `Workspace::go_to_tab`, `new_tab_key`, `close_tab_key`.
Session restore: `start.tabs` = `shown|path|path|...` (one line; host folders only, disk/archive tabs left out, paths with `|` skipped), written from `sync_tabs` and the navigation observer. `start_window` (replaces `show_start` in `main.rs`) reopens them when `start_at` is "Last location", no place was handed over, and this is the process's only main window. Opening a folder is async, so hidden tabs hold a `pending` folder and open it when first shown. Checked by eye on the scratch profile: 3 saved tabs came back, second active (screenshot). Not checked: Ctrl+W by key press, Mac and Linux presets live (tests cover the tables), light theme (unit Z).
Checks: cargo check, clippy -D warnings, `tab` (48) and `keybinds` (6) tests pass.

Advisor calls: (1) before the commit: key collisions Ctrl+2..8 (already shifted; Mac drops tab_N), async navigation breaks one-by-one restore (fixed with pending), stale `start.tabs` (now from `sync_tabs`), first-window-only (done), `command.defaults` readers and the static shortcut list follow the preset (fixed).
