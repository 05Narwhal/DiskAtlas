# Y2 lane L progress

## L1 (items 19, 20): per-window layout

**Design (advisor, moment 1):** one `Entity<WindowLayout>` per main window, made in `Workspace::new` from the settings and handed to the sidebar's handle, the pane handle, `StorageBar`, `Explorer`, `Listing` and `Search`. A change updates this window and is saved as the default for windows opened later; nothing else reads the saved keys while the window is open. `state/window_layout.rs` is plain data with pure setters that return the `Write` to save, so the two-window test needs no GPUI.

**Cause of item 19 (read, not guessed):** four process-wide globals shared the live value of a drag between windows: `sidebar::LiveWidth` (also never removed after a drag, so every window kept it for good), `pane_resize::LiveWidth`, `columns::Live`, and `columns::Room` (one window's measured room, overwritten every frame by whichever painted last). Hidden-item switches were read from `Settings` by every `Listing` and `Search` (`Visibility::current`), so one flip moved all windows. All four globals are gone.

### Audit of window-shared UI state (grep of every `observe_global` and settings read in `views/` and `components/`)

| State | Where it was | Verdict |
|---|---|---|
| Sidebar width | `sidebar::LiveWidth` + `sidebar.width` | **per window** (layout), saved as default |
| Preview pane width | `pane_resize::LiveWidth` + `details.width` | **per window**, default |
| Preview open | `Workspace.details_visible = true` | **per window**, new key `details.open` (default) |
| Column widths | `columns::Live`, `Room`, `columns.<kind>.<col>` | **per window** (`ColumnLayout`), default |
| Show hidden, show housekeeping | `Visibility::current(cx)` in Listing, Search, Explorer | **per window** (layout), default |
| Disk bar header open | `disk_view.header_collapsed` | **per window, not saved** |
| View mode | `ViewState.mode` (per window already, per tab in `TabSnapshot`) | stays where it is; **default for new windows: see "Left"** |
| Sort | `Listing.shown.sort` (per window) | stays; default for new windows: see "Left" |
| Icon size | none: `Density::default()` everywhere | no state exists, nothing to do (no zoom feature built) |
| Command bar collapsed (`command_bar.collapsed`), toolbar items/labels | Settings, read live | **stays global**: a preference of the bar, not of a window's layout (not in the spec's list) |
| Sidebar sections, hidden rows, extras, pins, `sidebar.show_hidden` | Settings | **stays global**: the user's own arrangement of places |
| Theme, accent, units, keyboard preset, spring delay, other Settings → General | Settings | **stays global and live** (spec) |
| `Sizes`, `IndexStore`, `Transfers`, `History`, `SpringState`, `DeviceAccess` | shared entities/globals | **stay shared**: data, not layout |
| Quick Look, Settings, Properties windows' bounds (`window.*`) | Settings | **stay global**: remembered bounds of other windows |

### Done
- `state/window_layout.rs` (new) with 4 pure tests; `ColumnLayout` in `state/columns.rs` replaces the `Live`/`Room` globals.
- Sidebar, pane handle, column dividers, `StorageBar`, `Explorer`, `Listing`, `Search`, `Workspace` read/write the window's layout.

- Session 2: view mode and sort defaults (`view.mode`, `sort.order` hidden keys; `WindowLayout::set_mode/set_sort/start_mode/start_sort`; Ctrl+1/Ctrl+2 in `app.rs`, `Explorer::remember_sort`; a new window applies them in `Workspace::new`). 2 more `window_layout` tests (6 in all). The spec's "Changes during build" lines are written.

### Verified
- `cargo check`, clippy `-D warnings`, `cargo fmt` clean. `window_layout` (6), and the Workspace-constructing suites one at a time: `quick_look_window` (10), `views::settings` (20), `state::settings` (21), `state::listing` (32), `state::search` (34): all pass.
- Driven by seeding a scratch settings file (`sidebar.width=333`, `details.width=420`, `view.mode=icons`, `sort.order=size desc`, `show_hidden=true`) and starting the app: the window opens with a 333 px sidebar, a 420 px preview, icons and hidden items shown (screenshot by pid). **Not driven:** two live windows with a mouse drag in one (Julian's mouse; the pure-logic test `a_change_in_one_window_leaves_the_other_alone...` covers the rule). The hand-check list has it.

### Left
- Hand-check line: Settings -> "Show hidden items" no longer changes open windows; a width, view or sort change in one window leaves the others alone and the next new window gets it.
- A tab's own mode (`TabSnapshot`) is unchanged: a new tab starts as before.

### Advisor calls
1. Before the approach: one `Entity<WindowLayout>` per window, kill the four globals, keep view mode and sort where they live and seed new windows from default keys; the Settings window's "Show hidden items" toggle sets only the default for new windows (literal spec).
2. Moment 3 (diff review): wiring sound; squash the commits with no trailer, run the Workspace-constructing tests before the fast-forward, write the spec lines. Session over budget: hand off with NEXT: L1.
3. Session 2, moment 3 (view/sort defaults): nothing blocks; check formatter spillover into the atlas crates, squash with no trailer, re-check after rebase (settings key table), tell y2-b, the two-window driven check is the spec's done condition (not driven: see Verified).

**L1 done, on `dev`** (fast-forwarded). `WindowLayout` is the API B3 builds on.

## L2 (item 21): Explorer's column resizing

**Cause (read from the code, not traced live):** the handle was on a column's *left* edge (so the divider resized the column to its right), `follow` inverted the direction, Name was `flex_1` and took every change, and X4's squeeze (`fitted`/`widest`/`Room`) re-fitted all columns into the row; Kind's right edge had no handle.

### Done
- `state/columns.rs`: every column has its own width (`Col::Name`, `Col::Folder` added, keys `columns.<kind>.name`/`.folder`), `begin` anchors on the stored width, `follow` is `width + dx` clamped to 40 px and a max (2000 for Name/Folder), non-finite pointers ignored. `Room`, `set_room`, `fitted`, `widest` and the row/name/folder probes are gone. `Widths::content` gives a row's width.
- `components/file_row.rs`: `name_cell(width)`, `folder_cell(width)`, `wide_row_frame(content)`; the handle is on the right edge of every cell. `views/explorer.rs`: the file list uses `ListHorizontalSizingBehavior::Unconstrained`, the header is a `wide_row_frame` shifted by the list's x offset, `in_name_column` adds the x offset, a double click on Name adds the icon and gaps. Checked in the GPUI source: Shift+wheel is horizontal on Windows; a stale x offset is reset when the list cannot scroll sideways (icon grid safe).

### Verified
- 6 `columns` tests (4 new: right-edge drag changes one column and moves the later ones by the delta, total may exceed any view, minimum and hostile pointer, Name saved/read back) plus the hostile-text test; `window_layout` (6, one adjusted for the direction). `cargo check`, clippy `-D warnings` (0 errors), fmt.
- Screenshot by pid (scratch profile, `columns.host.name = 700`): Name 700 px wide, the other columns pushed right past the view. **Not driven** (T3 held the UI lock): dragging, sideways scroll, double click.

### Hand-check (Julian)
- Drag a divider (the right edge of a column) both ways: only that column changes, those after it move, nothing else stretches; the list scrolls sideways when the total is wider than the view (Shift+wheel) and the header follows. Double click on Name's divider fits it. Kind has a divider now. The marquee under a sideways scroll is not adjusted (`content_point` ignores x).

### Advisor calls
1. Before the approach: check GPUI's horizontal list mode first; Explorer's model with fixed Name and Folder widths, delete the squeeze, header follows the x offset.
2. Moment 3 (shared `explorer.rs`): re-check clippy summary, Shift+wheel and the icon grid's stale x in the GPUI source (both fine), clean up the stray processes and seeded settings.

**L2 done, on `dev`** (fast-forwarded after a rebase; `cargo check` clean).


## L3 (items 7, 26, 22): path box click, search delete, Quick Look full screen

### Done
- Item 7: `Breadcrumb::on_edit` (click on the bar that is not a segment and not a drag) wired to `TitleBar::edit_path`. X9 B2 had removed it for the window drag; guarded with the drag's `press` state.
- Item 26: `Listing::selected_hit_entries`, `drop_hits` (uses `Hits::retain`), `ListingEvent::HitsDeleted`, Search trims `last.hits`; `OpOutcome.gone` set by Recycle and permanent delete.
- Item 22: `quick_look_fullscreen` command, `Scope::QuickLook`, Mac preset override `ctrl-cmd-f`; hard-coded bindings removed. 1 new keybinds test (7 pass).

### Verified
- `cargo check`, clippy `-D warnings`, fmt, `keybinds` tests. **Not driven** (no screenshot, no UI lock taken): clicking the empty space, deleting a hit, Settings → Keyboard row.

### Hand-check (Julian)
- Click the empty part of the path box and its padding: the path becomes a field with the path selected; dragging the same space still moves the window; clicking a crumb navigates.
- Search, select a hit, Delete (and Shift+Delete): it leaves the results at once, and typing another letter does not bring it back.
- Settings → Keyboard: "Quick Look full screen" (F11); in Quick Look F11 toggles.

### Advisor calls
1. Moment 3: guard the click against a finished window drag; Search's base must lose the deleted hits (event); write the cause lines; Win+Ctrl+F note.

**L3 done, on `dev`** (see below).
