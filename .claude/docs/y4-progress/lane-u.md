# Y4 lane U progress (the app)

## U1: one card, one disk; the disk size that disappears (2026-12-02, 12-03)

Both causes are in `design/y4-app.md` "Changes during build", written before the fixes.

- **The SD card shown twice (§1).** Windows' WPD mass-storage shim (`swd#wpdbusenum` id, protocol `MSC:`, storage `M:\`) was listed as a camera. `platform/wpd.rs` `is_volume_backed` leaves it out by id, before opening it. Seen on Julian's card (elevated, read-only): one "Generic STORAGE DEVICE 119.1 GB" with one volume "NIKON D7100 exFAT".
- **The size that showed "…" (§2).** The flex row took its missing width out of the size (boxes of 9 and 26 px, reproduced as image 4). Facts are now `middle_text::whole_line`: whole, or faded out when even a 20 px name leaves no room. A disk heading says the twin's drive letter in the fact ("C: · 3.7 TB"). The This computer rows' disk model is a note: it still shares the row, and paints nothing where only "…" would be left. An APFS role name ("Macintosh HD System") now cuts the name with an ellipsis and keeps the role.
- At the narrowest sidebar (180 px) the removable card's size does hide: its Eject button keeps its width while invisible, and there is no room for both. Kept on purpose (design "Changes during build", 12-03).
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas --all-targets --all-features -D warnings`, focused tests (31 passed, the ignored probe run by hand). Screenshots in `X:\disk-atlas-testing\y4-u\shots\` (`before-240`, `after-dark-clicked`, `after-light-clicked`, `after-narrow2-clicked`).
- **For later units.** Disks need elevation to show their volumes: `X:\disk-atlas-testing\y4-u\elevated-shot.ps1` (admin runner; `-Tag`, `-Theme night|day`, `-Width`, `-Clicks 'x,y'` posted to the window) starts the build on the lane profile `X:\disk-atlas-testing\profiles\y4-u` and screenshots it. Pass its arguments as `-ScriptArgs @('-Tag','x')`. `tools/screenshot/shot.ps1` fails under `pwsh`; run it with `powershell.exe`.

**Open.**
- unverified: a real phone or camera still listed with the shim filter in place (none plugged in; their `usb#vid_` ids are covered by a test) -> hand-check
- unverified: the size's fade watched in motion while the sidebar is dragged; "Writing on" and an APFS role name at narrow widths (no such row in the test sidebar) -> Z

```
NEXT: U2 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U2)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U2: tear-off and docking as real windows (2026-12-03)

The previous U2 session left the whole rewrite uncommitted and unreported (a crash); it compiled, so I kept it (`73e49bc`), audited it against §3 and §4 and drove it. Mechanism and its reason are in the design's "Changes during build" (U2, 12-03).

- **Seen by hand-driving the running build with a real mouse** (non-elevated, lane profile, dark and light):
  - *Tear-off:* pulling a tab out of a multi-tab strip makes a real window at once, morphing out of the tab and following the pointer; release leaves it where it is. A single-tab window is lifted itself.
  - *Whole window onto another strip:* the source window follows, shrinks into a placeholder tab in the target's strip, the target adopts the tab on release and the source window closes (2 windows -> 1, both tabs in the target).
  - *Item 9, a tab of a two-tab window carried to another window* (`run6` dark, `run7` light): pulled out, it followed as a window, entered A's strip (the window shrank into the strip, the held tab followed along it), left the strip downward (the window came back under the pointer), re-entered and was released: A has "fixtures" and "Julian", B has one tab, 2 windows.
  - *Esc* mid-drag: both tabs back in the source window, no extra window.
  - `TabSnapshot` is the same one Y1's tear-off used: history, cursor row, view mode, search text.
- **Timing (debug build, rule 5):** the floating window had drawn 408-467 ms after the pull (the two-frame signal fired every time; the 500 ms timer did not); `SetWindowPos` per pointer move mean 1.4-2.3 ms, worst 8.6 ms (22-73 moves per drag).
- **Checks:** `cargo fmt --all`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas tab` 65 passed (the new `state/tab_drag` arithmetic tests among them). Removed the unused `Frame::contains`.
- **Evidence:** `X:\disk-atlas-testing\y4-u\shots\u2-tear-held.png`, `u2-dock-held.png`, `u2-dock-released.png`, `u2-multi-dark-sheet.png`, `u2-multi-light-sheet.png`; recordings and sheets in `X:\disk-atlas-testing\y4-u\u2\run3`, `run4b`, `run6`; driver `X:\disk-atlas-testing\y4-u\u2\multi.ps1` (takes `ui.lock`, always releases the button).
- **Slip, recorded:** my first drag runs (12:15-12:22) used real mouse input without `X:\disk-atlas-testing\ui.lock`, with lane C's windows on screen (they show in `run4b`). One aborted run left the left button held until I released it; one run's clicks landed on the wrong window of my own app. Nothing outside the lane profile and its fixtures folder was written. The driver now takes the lock and releases the button in a `finally`.

**Open.**
- unverified: the dock and strip-entry frames were looked at in 9-12 fps contact sheets (about 1 frame in 5 to 7), so "no empty frame" and "the placeholder within one frame of entry" are not counted at 60 fps -> Z
- unverified: a maximized source window, a second monitor with another scale, and the slot between two existing tabs of the target (A had one tab in the item 9 run) -> Z
- unverified: macOS and Linux keep the Y2 release-time behaviour; the non-Windows arms of `platform/tab_window.rs` are written but not built -> Z

```
NEXT: U3 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U3)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U3: tab look, Settings hover, palette icon, sideways scrollbar (2026-12-03)

Built in one session (cut short by the usage limit) and finished in a second one.

- **Item 15 cause (design §6):** `hover_tween` wrapped the whole row in `with_animation`, so a hover change reset the row's state. `hover_fill` in `components/hover_tween.rs` puts the fade on its own layer; the Settings sidebar uses it.
- **Item 16 (§7):** new `assets/icons/ui_palette.svg`, `Icon::Palette`, used by the sidebar's Appearance row.
- **Item 11 (§8):** `components/h_scrollbar.rs` (overlay, fade, drag, page on track click; 3 tests), wired into the Explorer's Details list.
- **Seen in the running build** (non-elevated, lane profile, dark and light; screenshots in `X:\disk-atlas-testing\y4-u\shots\`):
  - *Tabs, the two variants asked about:* A was not joined (see the design's "Changes during build"); fixed first. Both variants: `u3-tabs-choice.png` (Transparency off), A with Transparency on: `g-night-glass.png`, `g-day-glass.png`.
  - *Settings hover:* reproduced on a build with the fix reverted (`k-sheet.png`, left), gone with it; hover still lights the row under the pointer.
  - *Palette icon:* sidebar, dark and light.
  - *Sideways scrollbar (Details):* wakes at the bottom edge, thumb drags, a click on the track pages both ways, hides afterwards; the header scrolls with the rows; real Shift+wheel and a posted sideways wheel still scroll (`sb-night.png`, `sb-day.png`, `v-sheet.png`, `sw-sheet.png`).
- **Tab choice, asked and answered** (e1203154743627, recommended A): Julian chose "accent line style but without the blue line at top at all". Built: B's flatter tabs with no line; A, the line, the switch and the env var removed (`titlebar.rs` is back to its pre-U3 form). Screenshots dark and light, with and without the blur: `shots\f-sheet.png`. In light, the active tab's fill is close to the inactive ones; the shape, the text and the close button carry the selection.
- **Checks:** `cargo fmt --all`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas -- tab scrollbar thumb dragging` 91 passed, 1 ignored (after the answer).
- **Driver:** `X:\disk-atlas-testing\y4-u\u3-shot.ps1` (steps at its top and in its `switch`; the real-mouse ones wait for 6 s of idle; take `ui.lock` around it).

**Open.**
- missing: the sideways scrollbar in the Columns view (the view does not exist yet) -> U5
- unverified: the selection's slide between tabs, the scrollbar's fade, and the bar waking from a wheel scroll alone, watched in motion -> Z

```
NEXT: U4 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U4)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U4: closing from the taskbar thumbnail, selectable text in the preview (2026-12-04)

The previous U4 session ended without a hand-off after committing both parts (`b40d758`, `e91c69c`) and leaving one fix uncommitted; I verified that fix, ran the gates and wrote this entry.

- **Item 17 cause (§9):** Julian runs Disk Atlas elevated and his dock (Seelen UI) is not; UIPI drops the `WM_CLOSE` / `WM_SYSCOMMAND` it sends. `platform/close_filter.rs` allows those two messages on every window we open, only when the token is elevated. Measured with the real mouse on the dock's thumbnail X, elevated (admin runner): without the filter both windows stay open, with it the clicked one closes. Non-elevated, one and two windows already closed (the app's own close path is sound). Cause and numbers are in the design's "Changes during build".
- **Item 14 (§10):** `components/selectable_text.rs`, one component for the Quick Look text tab (also Markdown and HTML *Source*) and the Details pane's peek: drag, double-click word, triple-click row, Shift+click, Ctrl+A, Ctrl+C, right-click Copy / Select all, theme selection colour; the copy is a slice of the file's own text. Driven in the running build (non-elevated, lane profile, posted input plus real Ctrl chords, clipboard read back; `shots\q*`, `r1`–`r7`).
- **This session:** after the pane's right-click menu closed, keys stayed on the pane and the list's arrows did nothing. The menu now gives focus back to where it was unless the close was a click elsewhere (`details.rs`). Driven: right-click, Esc, Down moves the list selection (`shots\r7-menu.png`, `r7-down.png`).
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas -- selectable close_filter details menu` 58 passed.

**Kept as built.** Julian (e1204095314c63): "Keep the 256 KiB preview prefix" (`MAX_TEXT_BYTES`, the pipeline's limit before U4), so Ctrl+A and a selection cover what the preview loads and §10's "huge files" is met by that prefix. A drag held still past the list's edge scrolls per pointer move, not on a timer (§10 does not ask for hold-to-scroll).

**Open.**
- unverified: Alt+F4 and the taskbar's right-click "Close window" on one and on several windows while elevated (the thumbnail X was the measured path; they use the same two messages) -> Z

```
NEXT: U5 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U5)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U5: the Columns view, first part (2026-12-04)

Not done: the plumbing and the row are built; the strip itself is not. The session's budget went to reading the Explorer (6,400 lines, one `Listing`) and to the approach, which the advisor reviewed. The decisions are in the design's "Changes during build" (U5, 12-04) so the next session builds from them.

- **Built (compiles, clippy clean):** `ViewMode::Columns` with its saved name (`"columns"` in `view.mode`), the `ShowColumns` action and `App::show_columns`, `FileRow::compact(folder)` (name only, chevron after a folder) and `Widths::name_only`. The View menu entry and the `secondary-shift-4` keybind are **not** added yet, so no one can pick a mode that still draws as the list; both are one line each (`menus.rs` `view_items`, `keybinds.rs` after `show_space_map`).
- **Not built:** the column trail, the private listings, the preview column, the keys, resizing, the sideways scroll and its bar, the fallback in search results and the Recycle Bin, timing, screenshots.

**Open.**
- missing: the whole Columns strip (trail, listings, preview column, keys, resize, animated scroll, fallback, timing against Details, dark and light screenshots) -> U5, next session
- missing: the sideways scrollbar in the Columns view (carried from U3; `components/h_scrollbar.rs`) -> U5, next session

```
NEXT: U5 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U5)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U5: the Columns view (2026-12-05)

The previous U5 session committed the strip (`fe03a69`) and left two small edits uncommitted, with no entry; I kept both, drove the whole view and finished the rest. The mechanism and the per-action decisions are in the design's "Changes during build" (U5, 12-04 approach and 12-05 as built).

- **Built:** the Columns mode (View menu entry, `secondary-shift-4`, saved name), one column per folder level from the window's root crumb, private listings for the ancestor columns and the child column, the preview column (the Details pane), Left (back a column, the folder just left selected) and Right (into the folder with its first item selected, or the preview), click, double-click and right-click in a non-active column, resize by the right edge (Shift: all), animated sideways scroll to keep the active column whole, the sideways bar (`h_scrollbar`, carried from U3), Search results and the Recycle Bin draw Details with the menu entry disabled and saying so.
- **Drag from any column (the supervisor's hold, Julian: Fix now):** a private column's row is a drag source of its own row, and its click, not its press, makes the column active; driven with a real drag from a non-active column (f.txt moved into the open folder), clicks, right-click and the slow second click (rename) unchanged. Julian had first accepted the active-column-only limit (e12051604272f7).
- **Drop onto another column:** a host folder row of any column takes drops (dnd::accept_drops, as the breadcrumb does); driven with a real mouse drag, f.txt went from the active column into a folder of the first column (outline and ghost while over, the folder opened by the hold, the file moved).
- **Driven this session with posted and real input** (u5w-*, u5y-resize, u5z-p0, u5dg-p0): resize by the right edge, right-click menu on a row of a non-active column, F2 rename and type-to-select (D -> delta) in the active column, the bar's thumb dragged with the real mouse.
- **Seen in the running build** (non-elevated, lane profile, dark and light; `X:\disk-atlas-testing\y4-u\shots\u5u-right3.png`, `u5v-light.png`, `u5t-left1/left2/right2/down.png`, `u5s-r0.png` for the bar, `u5j-*` for the scrolled strip, driver `X:\disk-atlas-testing\y4-u\u5-shot.ps1`): clicks through three levels, Left twice, Right three times, Down; the bar wakes under the real mouse and shows the thumb at the right end.
- **Timing (rule 5, debug build, 20,000-entry folder, the listed folder log line, four runs each):** the window's folder: first page Details 7.2 / 5.2 ms, Columns 4.1 / 4.6 ms; done 239 / 239 against 228 / 238 ms. As the private child column: first page 2.5 to 16 ms, done 183 to 222 ms, against the list's 3.4 to 13 and 206 to 222. Columns is not later; the done times overlap within the run-to-run noise.
- **Also fixed:** the chevron sizes are metrics::COLUMNS_CHEVRON_* constants; `assets/icons/ui_palette.svg` (U3) ended in a newline and failed `every_ui_icon_is_embedded_once_and_well_formed`; the menu tests now expect the Columns entry.
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas --all-targets --all-features -D warnings` clean; `cargo test -p disk-atlas` 1445 passed, 14 ignored.

**Open.**
- unverified: dragging a row of a non-active column onto a folder row of ANOTHER column (driven: onto the open folder's empty area, and from the active column onto another column's folder row) -> Z
- unverified: Enter and Space on a file in Columns, and Shift+drag of a resize handle (all columns), not driven -> Z
- unverified: the strip's animated scroll and the bar's fade watched in motion, and a folder with thousands of children scrolled with a held key -> Z
- unverified: macOS and Linux (nothing in the Columns code is platform specific, only Windows was built) -> Z

```
NEXT: U6 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U6)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```
## U6: Settings › Storage, the scanner and the page (2026-12-06)

The previous U6 session left the engine module and the model uncommitted with no entry; I kept both, fixed the lint, tested, measured and added the index path. Julian then answered the hand-off check with "Fix now" (e1206201627936), so the page itself was built in this unit too. Decisions and numbers are in the design's "Changes during build" (U6, 12-06).

- **Built (committed):** `disk_atlas_lib::storage` (categories, location rules per system, the breakdown algebra with `over`, `partial` and `scaled()`, the saved record, `scan_host` over the folder-size tree, `scan_index` over a finished search index) and `state/storage_scan.rs` (`StorageScan`: a row per local drive and per volume of an open disk or image, cached results shown at once, one background task per volume, Disk Atlas's own parts, the combined bar scaled to what the disks use, `start`, `rescan`, a re-plan when drives come or go, a rescan when a drive's index becomes ready).
- **The page** (`views/settings/usage.rs`, top of Settings › Storage and cache): "Where your space goes": the combined bar (used by category, then free), "About X of Y" when a split is an estimate, the legend list largest first with size and share, "Includes folders Disk Atlas could not read" under Other when a tree was partial, Rescan, "Show each disk" / "Show one bar" (a bar per volume with its name, Removable mark, used of total and its measuring note; the choice kept in `storage.expanded`), a fade on opening and closing (reduced motion respected). The page starts the scan when it first draws and watches the model.
- **Seen in the running build** (lane profile, `X:\disk-atlas-testing\y4-u\shots\`, driver `u6-shot.ps1`): `u6d-auto.png` and `u6e-night-one.png` (measuring, dark), `u6d-expanded.png`, `u6e-day-each.png` (light, a bar per disk), `u6f-done-each.png` (finished after the walk of C: and X:, "About", scaled). It found one bug on the way (a page opened at launch planned before the drives were known and never measured: the model now re-plans when the sources change) and one display fix (while a tree grows, what it has not reached is left unmeasured, not counted as Other).
- **Measured (rule 5):** walk of C: 509.5 s (6.16 M files), X: 75.5 s (5.41 M), first progress 1 to 3 ms; from an index of 6 M entries 174 ms. A drive with its index is instant; the walk is the fallback, and the model measures again from the index once it is ready.
- **Fixed from the earlier draft:** an open volume without an index showed 100 % free; it now has no numbers.
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas -p disk-atlas-lib --all-targets --all-features -D warnings` and `clippy -p disk-atlas-lib --lib -D warnings` clean; `cargo test -p disk-atlas` (1451) and `-p disk-atlas-lib --lib storage` pass.

**Open.**
- missing: the clean-up squares (Temp files, Disk Atlas data, Recycle Bins, Large and old files), each category's detail with its biggest folders and the Disk Atlas row's parts with their own Clear, and removing the tips from the disk bar (design 12.4 items 2 and 3, 12.5, 12.6) -> U7, next session
- unverified: a removable disk, an open image's volume and a drive plugged in while the page is open, in the running page (the C:, X:, D: rows were seen) -> Z
- unverified: the fade of the per-disk bars watched in motion -> Z
- unverified: cause of C:'s 799 GB `over` (hard links, placeholders, sparse files) -> Z
- unverified: macOS and Linux rules and page (written from the design's table, only Windows built) -> Z

```
NEXT: U7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U7)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U6: the clean-up squares, the details and the disk bar (2026-12-11, finishing the 12-06 unit)

The previous session of this unit committed the page, the bar without tips and the cards' engine (`f9eb887`), and left `views/settings/cards.rs` (1,217 lines) uncommitted and not wired in, with no entry. I kept it, wired it in and drove it. Design notes: "Changes during build" (U6, 12-06, the squares).

- **Built:** the four squares under the list (Temp files, Disk Atlas data above the threshold, Recycle Bins, Large and old files) each with one confirmation that names what goes and a result line; the review (nothing preselected, deletes to the bin); a category row opens its detail (biggest folders and files, Open in Disk Atlas and Reveal; the Disk Atlas row lists its parts with their own Clear); the visible setting `storage.own_threshold` (default 2 GB); the old tips' dead code (`cleanup` groups, `recycle::load`) removed (§12.6).
- **Found by driving it:** the review sat on "Looking..." for over 25 s on C: and X: because it hashed duplicates before showing anything. It is now two steps: large and old lists at once, duplicates joined when hashed. `pagefile.sys`, `hiberfil.sys` and `swapfile.sys` were offered as "large files"; they are left out. The threshold row sat on the page's heading with no gap; fixed.
- **Seen in the running build** (non-elevated, lane profile, dark and light; `X:\disk-atlas-testing\y4-u\shots\u6h-a`, `u6j-review`, `u6l-review1` (the list), `u6m-temp` and `u6m-bins` (the two confirmations, cancelled), `u6n-top` and `u6n-cards` (light), `u6o-own`, `u6k-temp` (a category detail); driver `u6-shot.ps1`, new steps `sh:` (shot of the focused window) and `v:` (vertical wheel)). The confirmations were cancelled: no file of Julian's was deleted. **The Disk Atlas data square was driven to the end** on the lane profile (threshold set to 100 MB, a 3 MB log made 30 days old): the square showed 3.0 MB, the confirmation listed thumbnails and the one old log, Clear removed them ("Cleaned up: 2 items removed", the square 0 bytes, the Kept on disk rows lower; `u6p-before`, `u6q-modal`, `u6r-after`).
- **Advisor findings fixed:** a closed review's late result is dropped by comparing the request's flag with the current one (also for the duplicates); a category detail that found no index is looked for again on the next open.
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas -p disk-atlas-lib --all-targets --all-features -D warnings` and `clippy -p disk-atlas-lib --lib -D warnings` clean; `cargo test -p disk-atlas` (1453) passed on four of five runs; the one failed run (12 s, load from the driven app) was not identified and three reruns were clean; `-p disk-atlas-lib --lib storage` passes.
- **U7's squares, details and §12.6 were built here** (the previous session had left them uncommitted); U7 is left with what is carried to it from the 12-06 entry.

**Open.**
- missing: C:\Windows\Temp deleted through an elevation helper (design 12.4); Julian chose "Keep as built" (only what the running app may delete, the result line says what stayed) -> Julian e1211135926f05
- unverified: a real delete from the Temp, Recycle Bins and review squares was not run, to keep Julian's data (the confirmations were driven and cancelled; the delete paths are unit-tested on scratch folders) -> Z
- unverified: the review's duplicates list appearing after the hashing, a category detail on an open disk's volume, and the fades watched in motion -> Z
- unverified: macOS and Linux temp rules in the squares (written from the design's table, only Windows built) -> Z

```
NEXT: U7 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U7)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## U7: Settings › Storage, the view, clean-up and the disk bar (2026-12-11)

U7's whole scope (design §12.4 to §12.6: the squares, the review, the category details, the Disk Atlas parts with their own Clear, the disk bar without tips and legend) was **built and driven under U6** (`a452562`, `4db7832`, `817bd9a`). This session audited it against §12.4 to §12.6 and the Rules, and fixed one real gap. Notes: design "Changes during build" (U7, 12-11).

- **Fixed (rule 1, §12.5):** the guard "a host operation never targets a disk or image the app has open" ran only when the review and temp lists were built. An image opened between the list and the confirmation could then be deleted (a >1 GB `.vhd`, `.img` or `.dmg` is exactly what the review offers). `space_cleanup::touches_open` (is, is inside, or holds an open path; case and `\\?\` normalised) is now checked inside `delete_items` (Temp) and `trash_paths` (review, refused whole with a message naming the file), with the open set read when the confirmation is accepted. New unit test of both paths. **Also fixed:** `ops::normal` (used by Replace's guard too) stripped `\\?\` written with one backslash (`r"\?\"`), so a verbatim path never matched a plain one and the guard did nothing for canonicalised paths; now `r"\\?\"`, asserted in the test.
- **Audited, no change:** every delete runs on the background executor; Temp's age cutoff is one day; the old tips' code is gone (search for `storage_tips`, `cleanup::Group`, `recycle::load` finds nothing); the per-disk bars carry the source label and Removable. One deviation recorded: a text button "Show each disk" instead of a chevron (design note).
- **Checks:** `cargo fmt --all --check`, `clippy -p disk-atlas -p disk-atlas-lib --all-targets --all-features -D warnings` and `clippy -p disk-atlas-lib --lib -D warnings` clean; `cargo test -p disk-atlas` run twice, 1454 passed both times (the earlier unidentified failure did not come back in 2 runs).
- **Decision recorded:** `C:\Windows\Temp` through an elevation helper stays out (Julian e1211135926f05, "Keep as built").

**Open.**
- unverified: the new open-image guard was unit-tested but not driven in the running page (an opened scratch image listed in the review and refused) -> Z
- unverified: a real delete from the Temp, Recycle Bins and review squares (the confirmations were driven and cancelled, to keep Julian's data) -> Z
- unverified: the review's duplicates joining after the hashing, a category detail on an open disk's volume, and the fades watched in motion -> Z
- unverified: macOS and Linux temp rules in the squares (only Windows built) -> Z

```
NEXT: U8 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U8)
MODEL: sonnet   ADVISOR: opus   EFFORT: high
```

## From lane X (X4, 2026-12-11)
- `components/sidebar.rs` `writing_mark`: the "Writing on" fade is keyed by the volume's source id instead of the row index (a row moved by an unplugged disk restarted its fade from nothing; Julian's "Fix now" on e1211143135f46), and the row's own id too (`("sidebar-row", index)` became the source id: gpui keys animation state by the whole id path). Keep both when touching the sidebar.

## From lane F (F4, 2026-12-11)
- `state/settings.rs` has two Int rows on the Disks page, `linux_owner.uid` and `linux_owner.gid` ("Owner for new files on Linux formats"), and `state/portable.rs` has `set_bin_context` (it passes the bin context to a portable device's volume). Both are F4's, in lane U's files: keep them if the Disks page or the portable state is reworked, and restyle the two rows with the page. Their dark and light screenshots are Z's, with the other F4 screens.

## U8: `atlas-picker` client crate (2026-12-11)

The previous U8 session hit the usage limit after reading only (no code); this session built the unit. Decisions in design "Changes during build" (U8).

- **Crate** `Libraries\Rust\atlas-picker` (new repo, `main` plus worktree `atlas-picker-y4u` on `y4-u`, version `26.1.0-a`, GPL-3.0-or-later, README with a Tauri example, CHANGELOG). `Dialog::open_file / open_files / save_file / folder` with title, start folder, default name, filters, starting filter, `parent` (raw-window-handle; Win32 and X11 passed on), `allow_disks`, `program`; `pick()` and `pick_async()` (thread and one-shot future); `status()` and `is_available()` through `--pick status`; finds Disk Atlas through `ATLAS_PICKER_PROGRAM`, the installer's registry entries (HKCU then HKLM), App Paths, `PATH`, macOS bundle id `com.julianloy.diskatlas`, Linux `diskatlas.desktop`. Feature `native-fallback` (default): rfd 0.17 when Disk Atlas is missing, gone or turned off. Dependencies (rule 7): `raw-window-handle` 0.6, `serde_json` 1, `rfd` 0.17 (optional), `winreg` 0.56 (Windows), `windows-sys` 0.61 (dev, the example's window).
- **App**: General row "Let other apps use Disk Atlas as their file dialog" (default on); `--pick` exits 3 when it is off; `--pick status` (no window); the Linux portal is exempt through `DISK_ATLAS_PICK_VIA_PORTAL`; `docs/file-picker.md` documents exit 3, `status` and the crate.
- **Tests**: crate 12 unit (answer parsing with hostile answers, command line, desktop-file `Exec`, async panic), 14 contract cases against a fake `disk-atlas` (this test binary, `harness = false`): every exit code, multi-file, every option passed, malformed and 20 MiB answers, an 8 MiB stderr flood, a missing install with the fallback (seam) and without (`--no-default-features`), status on/off/too old, `pick_async`; the §13 snippet as a doc-test. App: 3 new tests in `picker.rs`; `cargo test -p disk-atlas` 1457 passed.
- **Gates**: crate clippy `-D warnings` with all features and with none (Windows and WSL Linux), `cargo test` on Windows and Linux (WSL kali), `cargo clippy --target x86_64-apple-darwin` clean, `cargo package` clean (16 files). App clippy clean, fmt.
- **Driven (Windows, lane profile, worktree build)**: `--pick status` answers in 45-70 ms; with the row off `--pick open` exits 3 at once and status says `enabled:false`; with the portal variable set the pick opens anyway. The example (`cargo run --example pick`) shows the picker owned by and centred over its window: `X:\disk-atlas-testing\y4-u\shots\u8-picker-over-example-dark.png` (open-files, Images filter), `u8-picker-over-example-light.png` (save, `export.zip`, Zip archives); the fallback with no Disk Atlas: `u8-fallback-system-dialog.png` (Windows dialog with title, filter, owner). The row: `u8-settings-row-dark.png`, `u8-settings-row-light.png`. Script: `X:\disk-atlas-testing\y4-u\u8-drive.ps1`.
- **Linux (WSL kali, a mirror of the worktree with the `X:/` crate paths as `/mnt/x/`: `X:\disk-atlas-testing\y4-u\u8-linux-build.sh`)**: the app did not compile on Linux before this unit (pre-existing, not U8): `preview/image.rs` used gpui's `From<gpui::ImageFormat>` for `image::ImageFormat`, which gpui 0.2.2 defines only on Windows (now an explicit Jpeg/Tiff mapping), and an `hfs_writer.rs` test had Windows-only variables (now `cfg(windows)`). Now it builds, and `cargo test -p disk-atlas picker` (11) and `portal` (8) pass there. WSL's newer clippy (0.1.102; Windows has 0.1.98) flags three lints in `preview/exif.rs` (562, 815) and `state/menus.rs` (1166), not touched here. **Driven in WSLg** (`u8-linux-drive.sh`): the crate example found the Linux build through `ATLAS_PICKER_PROGRAM`, `status` answered (`enabled:true`), and the pick opened as its own X11 window with the crate's arguments; on WSLg's Wayland GPUI panics (`wayland/client.rs:151 UnsupportedVersion`, the compositor), which the crate reported as `Failed { code: 101 }`. No screenshot: WSLg's root window cannot be read from inside WSL. Without Disk Atlas the example's fallback returned "cancelled" (no portal answering in WSL). macOS: the app's `cargo check --target x86_64-apple-darwin` stops at `ring`'s C build (no SDK); the crate checks clean.

**Open.**
- unverified: the picker's window on Linux seen (WSLg allowed no screenshot; it opened under X11) and the rfd fallback through a running xdg portal -> hand-check
- unverified: the crate on macOS (only type-checked: `mdfind` lookup, bundle id, rfd fallback on the main thread) -> hand-check

```
NEXT: U9 (the manager relaunches; by hand: tools\y4\launch-lane.ps1 -Lane U -Unit U9)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## U9: the website clipping (2026-12-12)

The previous session left nothing (website repo clean, no U9 entry). Cause and fix are in design "Changes during build" (U9).

- **Cause:** the hover pin sat in its chip's flat plane inside the 3D ring; its wide family-name label was sliced where planes cross and overlapped the family chip. **Fix:** the pin is its own plane (sibling, 2.5 rem out along the normal), hangs below the chip, hidden while idle; `Pin` has a `below` prop. Website `main` `e683506`.
- **Checks:** `yarn lint`, `yarn build` (524 pages) clean; looked at in headless Edge at 1440 and 390 wide (hover ISO 9660: the pin whole below the chip, no overlap). Preview: https://disk-atlas-g1e5h6f20-jl-studios.vercel.app (review filed to Julian). Production left to Z.

- **Julian's "fix now" (e1212161828155):** the hairline on the family chip was real, not a software artefact (same with the D3D11 flags): neighbouring chip planes split it. Family chips now sit 1.5 rem out on their normal (`a55b87d`); a pixel scan of the chip row shows no seam. The site is dark only (no light rule exists) and the pin is limited to a fine hovering pointer, so there is no touch or light case. New preview: https://disk-atlas-c5uwdck2p-jl-studios.vercel.app (Julian's review was filed; production is Z's release step, not an open item of this unit)

**Open.** none

```
NEXT: Z (when all six lanes are done; lane U has no unit left)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
```

## From lane B (B5, 2026-12-12)
- `state/navigation.rs` has `History::name_paths`, `History::rebase`, `resolve_names` and `Navigation::rebase`: after the filesystem of an image is swapped for another one whose node ids differ (Enable writing, Apply, Discard, Turn writing off on a SquashFS or cramfs image), every history entry of the source is found again by its folder names on the background executor (a missing name stops at the deepest folder still there, else the root). `swap_fs_in_windows` (`state/sources/writing.rs`) calls it for those images; `Navigation::swap_fs` is unchanged for every other format. Keep it when the navigation is reworked (the Columns view, tab tear-off).
- `components/pending_bar.rs` (B5's) is the strip above the footer for a SquashFS or cramfs image with unapplied changes (Apply and Discard, each with its question in the bar; the busy state). It sits in `StatusBar` beside the fork and password strips and uses `picker_bar::primary_frame` (now `pub(crate)` with an id argument). Restyle it with the other strips.
- Wording on a SquashFS or cramfs image under write: the delete question (`portable::delete_prompt`) says "This cannot be undone." and the no-bin notice says "Shift+Delete deletes for good", while the delete only enters the pending list and Discard undoes it until Apply. Kept as it is (the conservative text; the image is never changed before Apply). Restyle or reword when the prompts are reworked.

- (from E5, 2026-12-12) UI need: the transfer notice "Instant (shared until changed)." (`state/transfers.rs`, `end`) shows for every copy within one volume, but only APFS clones; a copy within an ext volume reads and writes (no block sharing), so the text is wrong there. Carry a count of cloned files from `HfsWriter::apply_within` (`clone_file` returned Ok) through `CopyInReport`, `CopiedIn` and `CopySummary`, and show the text only when it is above 0.
- (from E6, 2026-12-13) UI need: `format.rs` has no `qcow2` and `qcow` rows in its extension table (next to `vhd`, `vmdk`, `vdi`: `("qcow2", "Disk image")`, `("qcow", "Disk image")`). `views/explorer.rs` `is_disk_image` takes its answer from that table, so without the rows a qcow2 file gets no kind label and no "Open in Disk Atlas" (the engine side is done: `image::detect` sniffs `QFI\xfb` and `image::open` / `open_image_writable` handle it, tested). Also `search/kind.rs` has no `qcow2` in its `KindClass::DiskImage` rows.
- (from E7, 2026-12-13) UI need: `format.rs` extension rows for the new archive formats (next to `zip`, `7z`): `("cpio", "cpio archive")`, `("a", "ar archive")`, `("cab", "Cabinet archive")`, `("lzh", "LHA archive")`, `("lha", "LHA archive")`, `("sit", "StuffIt archive")`. The engine and the open-as-folder list (`.sit` included) (`state/archives.rs` `EXTENSIONS`, `STEM_ENDINGS`) are done; without the rows a `.cab` or `.lzh` gets no kind label.
- (from B6, 2026-12-13) UI need: `format.rs` has no `adf` and `hdf` (Amiga) rows in the disk-image table, nor `lfs`, `sqfs` and `cramfs`: such a file in the list is a plain document, a double-click asks Windows for an app, and the open button does not appear. B6's check copied them to `.img`.
- (from F8, 2026-12-13) UI to look at: the **Burn** action is B5's pending bar with a disc's words (`components/pending_bar.rs`: "n changes not burned to <disc> yet", the Burn question, "Burning… 41%", "Verifying…", a determinate band and Cancel). The design's burn *sheet* (speed, time left, Finish disc and Verify toggles, eject when done) is not built; it needs U's components and a look in dark and light. F8 will drive the bar on an emulated drive in slice 3 and add screenshots.

- (from F8, 2026-12-13) `state/portable.rs` got `PortableWriter::set_binless` (a 7-line pass-through to `HfsWriter::set_binless`, which makes `can_trash` false): Delete on a disc's change list records a removal, as a bin folder would be burned with the rest. Keep it when you rebase; nothing else of yours is touched.
- (from C6, 2026-12-13) UI need: a lock glyph (`theme/glyphs.rs` has none): the volume menu's "Unlock…" and "Lock" items (`state/menus.rs`) carry no icon until one exists, and a locked sidebar row could show it next to "Unlock…". Properties › General now lists "Encryption: <format>, unlocked" for a volume unlocked here (`state/properties.rs`).
- (from F8, 2026-12-14) Seen driven on the emulated burner (shots in `X:\disk-atlas-testing\y4-f\f8shots`, dark `01`–`15`, light `L1`–`L5`): (1) **Delete on a disc** asks "Delete "readme.txt" from Emulated disc? This cannot be undone." (`views/explorer.rs:4571`, `portable.rs:371`), but on a disc it records a removal that Discard takes back until Burn, and after the burn the file stays on the disc's earlier session: the words should say so (e.g. "Removed from the disc when you burn; its data stays on the disc"). (2) The sidebar's disc rows show only "E…" at the sidebar's width, so the three emulated burners cannot be told apart without the tooltip (a real disc row has the same problem with long model names). (3) The options (Finish disc, Verify, speed, eject when done) have no control yet: F8 builds none; the design's burn sheet is the pending bar here.

- (from F8, 2026-12-14) UI to look at: the Burn bar now carries **three option buttons** before Discard and Burn (`components/pending_bar.rs` `option_buttons`: "Finish: off", "Verify: on", "Eject: off", each an `outline_button` whose words say its state, with a tooltip; a fourth, "Skip changed", shows only after a burn stopped because host files changed). The running bar adds the speed and time left ("Burning… 41% · 6.2 MB/s · 2 min left"). Check the widths at the default window size (the "n changes not burned to <disc> yet" words truncate first), the on/off emphasis (on is `ink`, off `ink2`; no accent), and whether a toggle should be a real switch component once one exists.

## Note from C6 (2026-12-14): three small changes in files U owns

Made by C6 (the unlock sheet and the encrypted flows are C's), in the explorer and sidebar:
- `views/explorer.rs`: the unlock sheet is now the **last** child of the list area, so it draws above the empty-state text of a locked or unreadable volume (the text sat over the card's buttons once the card grew by its error line).
- Volume menu: a new item "Open as VeraCrypt system volume…" (`menus.rs` `LockOffer::OpenAsVeraCryptOrSystem`, `keymap.rs` `OpenAsVeraCryptSystem`, `sidebar.rs` handler), shown with "Open as VeraCrypt volume…" on an Unknown partition of a disk with a map. No lock glyph exists yet for either (as before).
- `state/sources.rs` `become_locked` now emits `SourcesEvent::Replaced` like `relock`, so an open window shows "is encrypted" and its Unlock… button instead of "cannot read Unknown yet" after "Open as VeraCrypt volume…".
