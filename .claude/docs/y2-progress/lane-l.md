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
