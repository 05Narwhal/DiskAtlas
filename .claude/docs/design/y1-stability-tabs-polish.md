# Y1: stability, direct copy, tabs, fields, shell, settings

Julian's 25 findings and wishes on 2026-11-27 after testing X9. Written by the Opus lead on 2026-11-27. Plan, lanes, sessions and start prompts: `../y1-lanes.md`. **Read §0, §1 and only your lane's section.** Each lane section is self-contained: it says what is known, what to build, and when it is done.

**Intent.** The app must stop freezing first. Then: long tasks as fast as Rust allows, copies that go straight to where they land, Explorer-style tabs, text fields that behave like a browser's, the app reachable from the shell, and a Settings page and look that feel designed, not assembled.

**Non-goals.** New filesystem writers. APFS. Per-shortcut rebinding (presets only). A terminal panel inside the app. Publishing the atlas crates.

**Anti-goals.** Any fix that moves disk work onto the UI thread (rule 4). Registry or default-app changes made without the user turning them on in Settings, or that cannot be undone cleanly. A whole-system freeze surviving Y1.

## §0 Julian's list (numbers used everywhere)

*R* = bug: cause first, one line under "Changes during build" before the fix.

| # | Item | Lane |
|---|---|---|
| 1 | *R* Going back into a visited folder still selects the folder you came from (X9 item 12, not fixed) | F |
| 2 | Copy off HFS+ and other disks without a temporary stage; paste goes straight to the destination. Where a stage cannot be avoided, the label "copying to another app" becomes "Preparing copy" | T |
| 3 | The speed goal (in `.claude/CLAUDE.md` rule 11), and a sweep of long tasks under it | S (sweep) |
| 4 | Long names in the rename field: the edited part stays visible; text and caret never run behind the next column | F |
| 5 | *R* A named volume (X: "Server & Data") opened from Volumes builds a second index of the same data as X: from This PC. One volume, one identity, one index. This PC shows names: "Local Disk (C:)", "Server & Data (X:)" | V |
| 6 | Search results: thumbnails generated for files without one; drag one or many out; every standard view action (select, marquee, context menu, copy, Quick Look, rename, delete) | V |
| 7 | Ctrl+W closes the tab, the window when it is the last tab (Cmd+W on macOS) | W |
| 8 | *R* Freezes: 3 freezes, 2 that froze the whole system (media keys too), 1 "not responding" when dragging the folder `small` from `da_shot` | S |
| 9 | *R* RAM grows very high while it should not, and Task Manager shows no process holding it | S |
| 10 | Delete every test file and folder made during development; one testing folder on X: and one on C: with all test data, big files included | Setup (lead) |
| 11 | Custom modal alerts in the app's design for every prompt (delete permanently, replace / skip / keep both, Enable writing, errors): they block the window until answered | T |
| 12 | Keyboard presets per platform (Ctrl on Windows and Linux, Cmd on macOS, each system's own conventions), a Settings choice of preset so a Windows user on a Mac can pick the Windows preset | W |
| 13 | *R* Dragging the sidebar divider counts as a "customise sidebar" action | F |
| 14 | Tabs like Explorer's (see §4) | W |
| 15 | *R* Thumbnails keep loading and appear only after Quick Look opens (X9 item 15, cause inferred, not traced, not fixed) | S |
| 16 | Settings: clear Disk Atlas's temporary files and caches, with the size shown | U |
| 17 | Shell: an `atlas` command on PATH on all three systems, and "Open terminal here" (menu and toolbar) | V |
| 18 | The rename field: cleaner look; moving the caret must not shift the text right of it by a pixel | F |
| 19 | Slow second click on a selected item's name starts rename (timings in §5) | F |
| 20 | Click inside any text field places the caret there (drag selects); clicking outside ends editing | F |
| 21 | `ii .`, folders opened by other apps, and Win+E open Disk Atlas: a system-wide default folder handler, off by default, turned on in Settings, undone cleanly | V |
| 22 | The marquee is invisible: selection and marquee use the same accent. Make it stand out, same accent | F |
| 23 | *R* The size unit setting "1 GB = 1024 MB" does nothing | U |
| 24 | *R* The sidebar's resize handle (shown on hover and drag) runs into the rounded corner of the panel | F |
| 25 | Settings revamp (every setting works, unbuilt ones removed, e.g. themes), an accent colour picker with suggested swatches, and a polish pass over the whole UI: "clean, very nice, like it was built in React" | U |

Also in lane T, from the X9 hand check (data loss, flagged as worth fixing first): a move across drives of a folder holding symlinks or junctions loses the links; Replace can send an open image to the Recycle Bin.

## §1 Rules for every item

1. **Speed (rule 11).** A long task is as fast as the machine allows: stream, don't stage; parallel where the device allows it; no copy or allocation per item that can be avoided; progress from the first millisecond. Any speed claim is a traced timing (rule 5). The search index is the model to match.
2. *R* items: trace before fixing. A guess is labelled as a guess in "Changes during build".
3. Lean tests: the one or two that pin the bug or the hostile case. Pure logic only in the app (state machines, timing rules, layout maths).
4. Checks per unit: `cargo check -p <crate>`, focused `cargo test -p <crate> <filter>`, `cargo clippy -p <crate> --all-targets -- -D warnings`. Workspace checks once, in unit Z.
5. Visible change: one dark screenshot by pid (`tools/screenshot/shot.ps1 -ProcId <pid>`). Dark and light in unit Z.
6. Motion: every new state change animates (open, close, switch, reorder, hover), honours reduced motion, and never blocks input. Dark and light always (memory: design quality).
7. GPUI from source (rule 6). A fix that needs GPUI patched is a stop-and-ask.
8. Shared pieces have one owner (see `../y1-lanes.md` "Shared files"): the modal (T), the text field (F), the settings layout (U), the keymap (W), the list view (F for input, V reuses it).

## §2 Lane S: stability, memory, thumbnails, speed

**Item 8, freezes (S1).** Known: X9 changed drag-out (`state/dnd.rs`, `state/drag_stage.rs`), the transfer queue, the clipboard's COM thread (`platform/com_thread.rs`), the device helper and HFS writing. The `small` drag hang is a repro: start there. A whole-system freeze (media keys dead) is not an app UI hang: suspects in order are memory exhaustion (item 9, paging storm), a raw device read through the helper that stalls the storage stack, GPU memory, a COM call that blocks Explorer's shell (OLE drag loop held while we stage). Evidence: `disk-atlas.log` (UTC), Windows event log (local time), Resource Monitor, a `PresentMon` frame trace only with Julian's OK. Fix every cause found; each freeze path gets a watchdog log line so a future freeze names itself.

**Item 9, memory (S2).** "Task Manager shows nothing" means memory not charged to a process's private working set: kernel pools (a handle or driver leak, e.g. our helper's overlapped I/O or pipe instances), mapped files and the standby list (memory-mapped images or index files), GPU shared memory, or processes that outlive the window (helpers, thumbnail workers, cargo or rust-analyzer from other work). Measure with RAMMap or `Get-Counter '\Memory\Pool Nonpaged Bytes','\Memory\Committed Bytes'` before and after a scripted session (browse, thumbnails, Quick Look, copy, close). Prove which component holds it before changing code. Also check the app's own growth: caches without a bound (thumbnails, listings, previews, the transfer log). Every cache gets a byte bound. **Known leak (found in setup):** `ExtractionCache` (`crates/lib/src/archive/mod.rs` ~line 211) makes `%TEMP%\disk-atlas-archive-<pid>-<nanos>` per run and never removes it (70 were left, 56 MB), and `archive/tests.rs` `temp_dir()` left 6,696 `da-archive-test-*` folders. Fix: the cache removes its folder on drop, the app sweeps stale `disk-atlas-archive-*` folders of dead pids at start, and the tests clean up after themselves. Lane U's Storage and cache page counts and clears these.

**Item 15, thumbnails (S3).** Thumbnails stall until Quick Look opens, so something Quick Look does wakes the thumbnail work: a missed notify, a queue that only drains on a redraw, a worker parked behind a preview lock, or a priority inversion. Trace the queue with timings; don't infer.

**Item 3, speed sweep (S4).** Time the long tasks against `performance.md`: folder open (local, HFS+, NTFS image), folder sizes, copy to and from each source, thumbnails per 1,000 images, Quick Look first frame, index load. Fix the slowest against the budget. Report a table: task, before, after.

**Done when:** the `small` drag and a scripted 30-minute session run without a hang; memory after the session is back within 10% of its start (process and pools); thumbnails arrive with Quick Look never opened; the speed table is in the progress file.

## §3 Lane T: direct copy, alerts, data loss

**Item 2 (T1).** Copying out of an image or a foreign disk today stages the files in a temp folder before Explorer or our own paste sees them. Build it like this:
- **Paste or drop inside Disk Atlas:** the transfer queue reads from the source filesystem and writes the destination directly, no stage. Same for paste into a writable HFS volume.
- **To Explorer and other apps:** offer virtual files (`CFSTR_FILEDESCRIPTORW` plus `CFSTR_FILECONTENTS` as an `IStream` per file), so the target pulls bytes straight from our engine through the COM thread. Folders become descriptor paths. Keep `CF_HDROP` (the stage) only as the fallback for targets that refuse virtual files, labelled "Preparing copy".
- macOS and Linux: compile only; note what's left.
- `unsafe` in the `IStream`: `// SAFETY:` on each block, the advisor's review recorded in `lane-t.md` (this replaces lane C's review in X9).

**Item 11 (T2).** One modal component, owned here and used by every lane: it dims the window, traps focus and input, Esc means the safe choice, Enter the default, Tab moves between buttons, it animates in and out, and it has an optional "Do this for all" checkbox. Replace every native prompt (grep `MessageBox`, `rfd`, `prompt(` in `crates/app`). Dialogs: delete permanently; replace / skip / keep both, with the two files' size and date; Enable writing; errors with Details.

**Data loss (T3).** Move across drives keeps symlinks and junctions as links (or refuses to remove the source if it can't), and the size check counts them. Replace never sends an image the app has open to the Recycle Bin.

**Done when:** a 2,000-file copy off the HFS+ image to Explorer starts with no stage (log shows no temp folder) and pasting into Disk Atlas does the same; each prompt shows the new modal (dark screenshot each); both data-loss cases have a test.

## §4 Lane W: tabs, title bar, keys

**Item 14, tabs.** The window's top row becomes the tab strip, as in Windows 11 Explorer:
- The row holds the tabs, a `+` button after the last tab, a gap of at least 48 px of empty drag area, then settings and the window buttons (minimise, maximise, close), moved up from the toolbar. The empty area drags the window, double-click maximises (Windows hit-test: check GPUI's window-control area API in source).
- The path bar below then runs all the way to the search box. Clicking it opens the path editor as before.
- Each tab has its own navigation state (history, selection, scroll, view, search). The tab shows a folder icon, the folder name and a close button on hover or when active. Middle-click closes. New tab opens This PC (or the current folder with Ctrl+click on `+`?, the builder's call).
- Animations: a new tab grows in, a closed one shrinks out, switching slides the active highlight, reorder moves the neighbours smoothly under the pointer.
- **Reorder** by dragging along the strip. **Tear-off:** dragged more than 40 px vertically outside the strip (well past a reorder wobble) becomes a new window under the pointer. **Merge:** dropped on another Disk Atlas window's strip, it joins that window. If GPUI can't make a window mid-drag, the window is made on release (record it). Context menu: New tab, Duplicate, Move to new window, Close others, Close to the right.
- Session restore: tabs reopen with the window if "restore last session" is on.

**Item 7.** Ctrl/Cmd+W closes the active tab, then the window. Ctrl+T new tab, Ctrl+Tab and Ctrl+Shift+Tab cycle, Ctrl+1..9 picks one (Cmd on macOS).

**Item 12, presets.** `state/keybinds.rs` and `keymap.rs` hold the bindings. Make three presets: Windows (Explorer's keys), macOS (Finder's: Cmd, Cmd+Delete to the Trash, Cmd+Shift+. hidden files, Space for Quick Look, Enter renames), Linux (Ctrl, GNOME Files' keys, F2 rename). The default follows the OS. Settings → Keyboard: the preset choice and a read-only list of the active shortcuts. Menus show the active preset's keys.

**Done when:** tabs open, close, switch, reorder, tear off and merge with smooth motion (dark screenshots of the strip at rest and mid-reorder); the window drags from the empty strip area; Ctrl+W behaves as above; switching the preset changes the menus' keys live.

## §5 Lane F: text fields, rename, list input

**Items 20, 4, 18, the shared text field (F1).** One text field component used by rename, the path editor, search, Settings and the picker (B1's word helper in X9 stays its core):
- Click places the caret at the nearest glyph boundary; drag selects; double-click selects a word, triple-click all. Clicking outside commits rename and blurs other fields.
- The field scrolls horizontally to keep the caret visible with a 12 px margin, clipped to the field. Nothing draws past its column.
- Glyph positions come from one shaped line per edit, so moving the caret never re-lays-out the text (the 1 px shift is a re-shape or a rounding per caret move: find which).
- Rename look: the text sits where the name was, with a soft accent-tinted background (about 10% alpha), a 1 px accent underline, a 4 px radius, a 2 px caret. No box. Selection in the accent at about 30% alpha.

**Item 19, slow click rename (F2).** A click on the name of an item that is already the only selection, without a drag, starts rename after the system double-click time (Windows `GetDoubleClickTime`, about 500 ms; macOS and Linux 500 ms) if no second click comes in that time. A double-click opens instead. A click that selects the item never renames. The item must have been selected for at least the double-click time. Pure logic with a test.

**Item 1 (F3).** On return to a folder, nothing is selected; the scroll position stays (X9 item 20). Trace why X9's fix didn't hold (likely the "focus the folder you came from" path in history or `listing.rs` runs after the clear).

**Item 22.** Marquee: accent fill at about 12% alpha plus a 1 px accent border at 80%, drawn above the rows; selected rows stay at their alpha so the rectangle reads on top of them.

**Items 13, 24, the sidebar handle.** Dragging the divider changes the width and nothing else (find what fires "customise sidebar"). The hover handle is inset so it stays inside the straight edge of the panel and clears the rounded corners top and bottom.

**Done when:** each item has its screenshot (the rename field, a long name scrolled, the marquee over selected rows, the handle at the corner); F2's timing rule has a test.

## §6 Lane V: volumes, search results, shell

**Item 5 (V1).** A volume has one identity whatever way it's opened: drive letter, Volumes list, mount point. Key indexes and saved state by the volume's stable id (Windows volume GUID path / serial; macOS and Linux UUID) and map letters and names onto it. Opening "Server & Data" from Volumes reuses X:'s index. This PC lists drives with names as Explorer does: "Local Disk (C:)" when unnamed, "Server & Data (X:)". Old duplicate indexes are dropped on the next load.

**Item 6 (V2).** Search results use the same list and icon views as folders (F's input handling, the thumbnail queue, drag-out, marquee, context menu, Quick Look, rename, delete, copy and cut), with a "Folder" column. No separate results widget.

**Item 21 (V3a).** Settings → General: "Open folders with Disk Atlas" (off by default). On: per-user registry (`HKCU\Software\Classes\Directory\shell`, `Drive\shell` and `Folder\shell` default verb, plus the Win+E `opennewwindow` command under `HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}`), so `ii .`, other apps and Win+E open Disk Atlas. Off, and the uninstaller: remove exactly what was added. Before writing, save the prior values to the config folder. Shell paths that only Explorer can show (Control Panel, Recycle Bin, `shell:` folders) go to Explorer. Dev runs test against a saved export of the keys, restored at session end. macOS and Linux: Linux `xdg-mime default ... inode/directory`; macOS can't replace Finder, so skip it and note that.

**Item 17 (V3b).** `atlas` on PATH: Windows installer adds the app folder to the user PATH (or a small `atlas.exe` launcher); macOS a symlink in `/usr/local/bin` offered from Settings; Linux the package's `/usr/bin/atlas`. `atlas [path]` opens it (in a new tab of the running window, via single-instance forwarding), `atlas search <text> [--in <path>]` opens the results, `atlas --help`. "Open terminal here" in the context menu and the toolbar overflow: Windows Terminal (`wt -d`), else `pwsh`, else `powershell`; macOS Terminal.app (`open -a Terminal`); Linux `$TERMINAL`, `x-terminal-emulator`, `gnome-terminal`, `konsole`. On a foreign volume (image, HFS+) it's greyed out.

**Done when:** X: from both places shows the same index (log names one id); This PC shows names; search results drag to Explorer and show thumbnails; `ii .` and Win+E open Disk Atlas with the setting on and Explorer with it off, registry identical to before after off; `atlas .` works in PowerShell.

## §7 Lane U: settings, temp files, look

**U1, items 23, 16, 25 (settings).** Audit every setting: works, fix it, or remove it (unbuilt themes go). Group into a few pages (General, Appearance, Files and folders, Keyboard, Disks and writing, Storage and cache, About). Item 23: the size unit setting must reach every size formatter (list, Properties, storage bar, transfers, status line); find which path ignores it. Item 16: Storage and cache shows the size of thumbnails, previews, staged copies, saved indexes and logs, each with Clear, plus Clear all (with T's modal); it never deletes the settings file.

**U2, accent picker.** Eight suggested swatches tuned to the dark and light palettes (the X9 three included), a custom picker (hue strip, saturation/value square, hex field using F's text field), live preview. The chosen colour drives every accent token; contrast is checked against the backgrounds and a too-light or too-dark pick is nudged, not rejected.

**U3, the polish pass (after W's tab strip has landed for the top row).** "Like React, not native": consistent 4/8 px spacing scale, one radius scale, soft layered surfaces, hover and press states on everything clickable, 120 to 200 ms ease-out motion, crisp type hierarchy, generous padding in Settings, focus rings. Start with a written list of screens and what changes, screenshots before and after. Load the `apple-design` skill once for a review of the before shots; keep the review short.

**Done when:** every remaining setting changes something visible or measurable; 1024 MB changes the shown sizes everywhere; Clear all frees the cache folder; before/after screenshots of each main screen.

## Changes during build

(Lanes add one line each: date, lane, what changed and why.)

- 2026-11-28, S1 (item 8, cause traced, not yet fixed): the `small` "not responding" is an endless effect loop on the UI thread, not slow disk work. `Explorer` observes the global `SpringState` (`views/explorer.rs` ~777) and its observer calls `SpringState::take_fired` (`state/spring.rs`), whose `cx.default_global::<SpringState>()` pushes `Effect::NotifyGlobalObservers` every time in gpui 0.2.2 (`app.rs:1486`), so the observer re-triggers itself inside `flush_effects` for ever (comment said "Does not notify anyone"). X9 B5 introduced it; the first drag over a row sets it off. Evidence: DbgHelp stack samples of the live hung process (UI thread 85% CPU, `flush_effects` → `observe_global_in` → `Explorer::new` closure → `take_fired` → `default_global`, called from `handle_mouse_move_msg`).
- 2026-11-28, lane U, item 23: cause was `format::size` counting 1024 always and `size_unit_base` having no caller; now a process-wide base set at startup and on each settings change. Toolbar Size-menu thresholds stay binary (filter values, not shown sizes).
- 2026-11-28, lane U, item 25: removed settings nothing read (finder_views, details_pane, folders_first, permission_notice, save_search_indexes, ql_remember_bounds, conflicts, log_level, keep_forks_on_copy, copy_system_items); pages now General, Appearance, Files and folders, Quick Look, Keyboard, Disks and writing, Storage and cache, About.
- 2026-11-28, lane F (item 18, R): the rename caret was a `w(HAIRLINE)` flex child between three separately shaped text divs, so each char that crossed the caret moved the text after it by the caret's width (certain from the code; the shaping runs losing kerning at the joins is a guess, not traced). Fixed by construction: one shaped line with the caret and selection painted as quads (`components/text_line.rs`), so moving the caret cannot move a glyph.
- 2026-11-28, lane W (W1): tabs are one live set of views per window plus a per-tab snapshot (history, cursor row, view mode, search text) swapped in on switch, not an entity set per tab: `Workspace::new` is shared by every lane, N copies of thumbnails/sizes/search would multiply background work, and snapshots are what W2's tear-off and merge need. A new tab opens the start folder (`show_start`), as there is no This PC location in the app. The top row (tabs, drag gap, caption buttons) is `TAB_BAR` = 40 px and carries the window's caption drag layer; the path row below is `TOP_BAR` and keeps only the breadcrumb's own press-and-drag on its empty part (the same flag makes a click there open the path editor).
- 2026-11-28, V1 (item 5), cause found by reading (not yet by a trace): a named volume opened from Volumes is a second `SourceKind::Volume` source whose `NativeFs` reads `\?\Volume{GUID}\` (`through_windows` / `read_through`), while `X:\` in This PC is a `SourceKind::Host` source. `IndexStore` keys by `SourceId` and shares only through `covers`, which `covering_drive` fills for host folders only (it returns at `host_root(id)?`), so the Volume source is queued eagerly and builds a second index of the same files. `NativeFs` does not override `FileSystem::identity` (None), so that second index is never saved and rescans on every launch. Fix: record each such source's GUID path and mounts, answer it from the host drive's index (alias through `covers`, empty names), and key saved host-drive indexes by the volume GUID instead of the drive letter's path (old files migrated, not rescanned).
- 2026-11-28, lane U, U2 (item 25): accent picker built (8 swatches, custom square/hue/hex, live preview); `accent` choice gained the new ids and `custom`, hidden `accent_custom` holds the hex; colours are fitted to the surfaces by lightness, never refused.
- 2026-11-28, S2 (item 9): the "memory no process holds" is the OS's per-file kernel bookkeeping, not a leak of ours (nonpaged pool 1.8 GB with the app closed: tags `FMsl/File/MmCa/NtxI`, ~360k files; our process holds 55 KB of it and ~1,000 handles, flat; opening 100k files adds ~350 B per file that Windows keeps after we exit). Real leak fixed: the archive preview's private `ExtractionCache` folders in `%TEMP%` were never removed (`ExtractionCache::temporary` removes on drop, `archive::sweep_stale_temp_caches` at start, tests clean up). The suspected Quick Look image leak is **not a leak**: the earlier +6.7 MB per image was the X: search index being built in the same process; with the index's refresh transients sampled as troughs, 70 photos stepped through plateau at +260 MB private (and GPU 41 → 169-201 MB) and fall to +113 MB (+8%) and 97 MB GPU after Quick Look closes, flat for 110 s (debug build, see lane-s.md). What does make the process big is the live index refresh: every refresh rebuilds the whole index, so two indexes of 7.9M and 5.6M entries swing private memory by 0.6-1 GB every 20-60 s.
- 2026-11-28, lane F (item 1, R, by reading): `Listing::load` fell back to `remembered`, the cursor row stored per folder on leaving, whenever the arrival had no focus. Opening a child and coming back (Back, Forward, re-open) put the cursor on the child. X9 B3 only stripped the focus in `Navigation` (`Arrival::unfocused`), so it held. Fix: the fallback is used only when the folder is the same one (F5, re-sort, leaving results): `arrival_focus`.
- 2026-11-28, lane F (item 13, R, by reading): the sidebar handle overlaps the sidebar's right 8 px without occluding it, so a press on it also reached the sidebar root's `on_mouse_down` → `begin_hold`, and holding about 0.8 s (a slow drag that leaves the sidebar sends it no moves) opened the customizer. Fix: the handle `occlude()`s (`HitboxBehavior::BlockMouse`).
- 2026-11-28, lane F (item 24, R, by reading): the hover fill was on the full-height hit area, so it ran into the sheet's rounded top-left corner. Fix: the visible line is an inner 3 px pill inset by `radius::sheet()` top and bottom; the hit area keeps the full height.
- 2026-11-28, lane F (item 22, decision): the spec assumes selected rows are drawn at an alpha; in the code they are solid `colors.mark`, and the marquee selects rows as it covers them, so an accent edge vanishes over them. The rectangle keeps the spec's 12% fill and 1 px accent edge at 80%, with a 1 px `on_mark` ring at 70% inside it.
- 2026-11-28, lane U, U3 (item 25): `shown_colors` no longer veils `raised` under glass. Menus, popovers, toasts and Settings cards are opaque: GPUI blurs only what is behind the window, so a translucent in-window menu showed the rows beneath it through its own text (seen on the context menu). `glass.menu_alpha` stays in the theme file format but is unused.
- 2026-11-28, lane T (T1, item 2), STOP-AND-ASK, found with a real Explorer window (Ctrl+V, 2,000 files): **Explorer takes CF_HDROP whenever it can be served and uses the descriptor + contents only after CF_HDROP failed** (log order: four `GetData(CF_HDROP)` failures at Ctrl+V, then the descriptor). A system process also asks for CF_HDROP about 0.1 s after every set (clipboard monitor, in spite of the not-for-monitors formats), so with CF_HDROP on offer every Ctrl+C starts a full stage. The spec's "keep CF_HDROP as the fallback" therefore cannot give "no temp folder". The virtual files themselves work: 2,000 x 4 KiB served in 18.9 s (about 9.4 ms per file, unoptimised, one clipboard STA thread). Julian's choice: (a) virtual files only when the flatten fits, CF_HDROP and the stage only when it does not (apps that take file paths only get nothing for selections that fit); (b) keep CF_HDROP and accept a stage on every Ctrl+C. Slice 3 (virtual files on the drag) waits for the answer. Numbers for the choice (2,000 x 4 KiB, native source, same Explorer paste): virtual files 14.3-14.6 s, stage as a plain host copy 13.0 s, so (a) costs about 10% on a native source and nothing on an image (the stage must read the whole image first); (b) leaves a stage on every Ctrl+C. The Done-when ("log shows no temp folder") needs (a). Lane T recommends (a).
- 2026-11-28, Julian answered the T1 stop-and-ask: **(a)**. Virtual files only when the flatten fits; CF_HDROP and the stage only when it does not. Lane T builds the late-object wait (about 500 ms) for the flatten verdict, leaves CF_HDROP out of the format list before `OleSetClipboard`, tests the enumerated formats, then slice 3 (virtual files on the drag). Also owed: HFS+ image paste timing, and tuning the virtual-file path (one clipboard thread, about 9.4 ms per file) under rule 11.
- 2026-11-28, lane W (W2): a tear-off window is made on release, not mid-drag: the platform keeps the pointer captured by the window the press began in (Windows `SetCapture`), so a window made earlier would never receive the drag's moves. Merge is decided on release too, from the pointer's screen position against each other main window's top `TAB_BAR` band (`state/tab_drag.rs::on_strip`; windows on monitors of different scale are compared in logical pixels, not corrected). A tab moves between windows as its `TabSnapshot`, unchanged, because `Sources` is one per process. The drag is the strip's own pointer tracking (window-level listeners from a canvas), not GPUI's `on_drag`, so file-drop targets and lane T's drag code never see it. The tab context menu is the strip's own small popup (it owns its five rows), not `components/menu.rs`, because those menus dispatch actions to the focused element and a row here needs to know which tab was clicked.
- 2026-11-28, V3 (item 21): the default folder handler and its Settings row were built in X1 (`platform/integration.rs`: saved prior values, undone exactly); V3 added `Drive\shell\open\command` (the spec names Drive; `ii C:\` is a drive) and a hand-back to Explorer for `shell:` and `::{CLSID}` arguments (Control Panel, Recycle Bin), which Disk Atlas cannot show. Win+E stays the X4 hook in the resident process, not the registry `opennewwindow` redirect: X4 retired that redirect (it needed Explorer's class overwritten and broke when the app was not installed), so Win+E works while Disk Atlas runs. Turning the folder switch on after V3 writes one key more; a switch turned on before V3 reads as off until it is turned on again.
- 2026-11-28, V3 (item 17): `atlas` is a std-only second binary of the app crate that forwards `--tab` / `--search` to `disk-atlas`; the Windows installer puts the install folder on `Path` (and takes it off); Linux packages carry `/usr/bin/atlas`. The macOS `/usr/local/bin` symlink offered from Settings is not built.

- T2 (2026-11-28): one modal through `set_prompt_builder` (`components/modal.rs`), so every `window.prompt` shows it; `modal::ask` adds facts, a "Do this for all" checkbox and a Details disclosure. The last two have no caller yet: errors are notices, not prompts.
- 2026-11-28, S3 (item 15, R, traced): thumbnails stalled because the settle timer was cancelled every frame. The views call `Thumbnails::want` in three passes a frame (n=1, n=1, then the 17 visible rows); each call drains the queue, and a call that leaves it empty (the n=1 pass, whose row is already made) set `settle = None`, cancelling the 60 ms timer. While a spinner animates there is a frame every 16 ms, so the timer never reached 60 ms: log of a scrolled folder of videos showed 1,700 `want` rounds in 20 s, `running=0`, no `make`. It looked like "Quick Look wakes it" because opening Quick Look changed the frame pattern. Fix: an empty pass leaves the timer alone (`state/thumbnails.rs`), test `an_empty_pass_each_frame_does_not_keep_the_settle_timer_from_firing` (fails without the fix). Re-run: same folder, thumbnails arrive with Quick Look never opened.
- 2026-11-28, S4 (item 3): the sweep found everything a script can time inside budget by 5-30x (list 2,000 in 1.5 ms, 100k-file folder sizes 36-168 ms, index of 100k entries 38 ms) except two: picture thumbnails ran on a fixed 4 workers (1,000 photos in 4.3 s; 8 workers 2.45 s, near-linear to 12), now `thumb_jobs()` = half the cores, 4 to 8; and `extract::copy_out` is single-threaded at 1,379 small files/s, 1.9x slower than robocopy at 16 threads: handed to the lead as engine work (table in `y1-progress/lane-s.md`).

- 2026-11-28, lane T (T1, item 2), after Julian's (a): built for the clipboard (`128b35d`). The clipboard worker waits up to 500 ms for the flatten verdict before `OleSetClipboard`; when the selection fits, CF_HDROP is left out of the data object entirely (the shell store answers `QueryGetData` yes for formats it was never given, so the object refuses them itself); otherwise as before (stage, "Preparing copy"). Real Explorer, 2,000 x 4 KiB: no render, no stage line, 2,000 pasted in 15.1 s (stage as plain host copy 13.0 s). Cost of (a): path-only apps get nothing from a Ctrl+C that fits. Slice 3 (virtual files on the drag) is not built: a virtual-only drag gives GPUI's drop target no CF_HDROP, which breaks the in-app direct drop of slice 1; entry conditions in `y1-progress/lane-t.md` "T1, session 8".
