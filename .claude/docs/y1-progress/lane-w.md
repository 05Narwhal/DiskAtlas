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
