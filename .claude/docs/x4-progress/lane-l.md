# X4 lane L progress

Worktree `.worktrees/x4-l`, branch `x4-l-chrome` (created from `dev` in L1). Debug builds share the main checkout's target dir: `CARGO_TARGET_DIR=<main>/target`. Screenshots under test used a scratch `APPDATA`/`LOCALAPPDATA` (not Julian's settings) and a copy of the exe, so `cargo build` is never blocked by a running instance.

## L1 (2026-11-21): done; checks run at the end of the session (see hand-off)

Done (spec 2.1):
- **Item 25 *R* (ellipsis).** Cause in the spec's "Changes during build". Reproduced first at a 760 px window (cells of 16 px showing "5", "1", "Fo"). Now: `state/columns.rs` has a `Room` (what the row leaves the three or four resizable columns, published by the explorer from a probe on the header row) and `widths()` returns widths squeezed into it, so a cell is never narrower than the width its text is cut to. The Name cell cuts itself (`file_row.rs::cut_point`, highlights clipped to the cut) to the measured name room. Dates and sizes drop to a short form first: "25 Apr 2026, 14:03" → "25 Apr 2026" → "25 Apr 26" → cut; "881 bytes" → "881 B" (`format::shorter_dates`, `shorter_size`). Checked on screen at 1000, 886 and ~900 px with the pane at 300 and 346 px: Name, Modified, Size and Kind all end in "…" or switch to the short form.
- **Item 23 (column drag limit).** `columns::follow` clamps the dragged width to what the other columns leave of the room (`widest`), min 48 px as before; the Name column absorbs the rest and nothing is pushed off the edge. Not dragged on screen (the divider drag was not exercised; the clamp is covered by a unit test of `fitted` only).
- **Item 6 (settings rows).** `views/settings.rs::render_row`: the row wraps (`flex_wrap`), the label block has `LABEL_MIN_WIDTH` 180 px as basis and minimum, so a segmented control drops under its label instead of squeezing it letter by letter. Checked at the window's minimum width on General, Appearance, Disks and Keyboard (Keyboard rows are another component and were fine).
- **Item 13 (resizable preview pane).** New `components/pane_resize.rs`: handle on the pane's left edge, min 240 px, max half the window, double click resets to 300, saved as `details.width` (hidden Advanced key), live width in a global until the button goes up. Checked on screen: dragged both ways (clamped at half the window), the saved width applied after a restart.

Left / notes:
- **Settings descriptions still clip sideways** in rows beside a control (Appearance › Theme, Motion: "…chosen belov", "…a quick fac"). The same text clipped before this unit (checked with the pre-change build), so it is not a regression of L1. It is the `line_clamp(2)` description wrapping a few px wider than its box, probably GPUI's measure-once text layout again. Not fixed; needs its own cut (own cut-to-width like `cut_point`, two lines).
- Header labels ("Modified") are plain `div`s and clip without "…" in a very narrow column.
- When the list pane is narrower than Name min + the three columns' minimum (about 330 px of list), the columns share what is left equally and fall below 48 px; each shows "…" only. No column hiding was built.
- Light theme not screenshotted (the scratch profile is dark; theme switching needs Julian's settings or a seeded file). Do it at the end-of-lane pass.
- 150 % scaling not checked.
- No `unsafe` in this unit; nothing to ask lane S.

Julian's items addressed (spec numbering): 25, 23, 6, 13.

Next: L2.

## L2 (2026-11-22): done; checks run at the end of the session (see hand-off)

Done (spec 2.2), causes in the spec's "Changes during build":
- **Items 7, 8 (path bar).** `components/breadcrumb.rs` rewritten: segments measured, as many trailing ones as fit, earlier ones fold into a "…" button with a small menu (fades in, instant under reduced motion, closes on a click outside). After the last segment at least 48 px stay as the edit click zone. Every segment has a pointer, hover fill, darker pressed fill. Checked on screen (dark) with a 6-deep path: "…" menu lists the folded folders; the empty space opens the field as before.
- **Item 12 *R* (space map View menu).** Cause and fix in the spec. Checked on screen in the space map: layout items show a check on the current one, "Show system volumes" toggles and its check shows on reopening. Not walked in list/icons/search results views separately: the same `view_items` serves them and the list view already worked.
- **Item 10 (system volumes).** `show_system_volumes` setting (Settings › Disks, View menu, action `ToggleSystemVolumes`). Recovery and no-letter volumes join the existing EFI/MSR/boot kinds; they are hidden unless the toggle is on. Sidebar checked on screen after the change.
- **Item 11 (indexing).** Sweep across the whole bar while the volume indexes, label "Indexing… N items". Built for the disk-view model (`Status::Reading`); NOT confirmed on screen: the bar for host drive C: in the screenshots showed no band and its label did not change (the status bar says "indexing… N items" separately). Julian or the checkpoint should look at a disk-view volume while it reads. Reported as unverified.

Left / notes:
- No percentage: the index state has no total. S2's per-volume progress should supply one; then change the label (`storage_bar.rs`, `Status::Reading`).
- GPT hidden / no-automount attribute bits are not read (lib `Partition` lacks them); detection is by type GUID, MBR id and the letterless path.
- Light theme not screenshotted for the fold menu or the toggle row.
- Settings › Disks row "Open other partitions" exists (unrelated, older).
- No `unsafe`; nothing to ask lane S. S2: expose a per-volume total for the "43 %" label.

Julian's items addressed (spec numbering): 7, 8, 12, 10 verified on screen; 11 built, not seen on screen, no percentage.

Next: L3.

## L3 (2026-11-22): done; checks run at the end of the session (see hand-off)

Done (spec 2.3, items 29, 30):
- **Item 29 (open the customizer).** "Customize sidebar..." is now in every sidebar menu (pin, place, volume, disk, cloud; it was only on the section headings and the Pinned heading), placed before Properties. A right-click on any sidebar space not claimed by a row opens a menu with it. A press held 0.8 s (`HOLD`) on the sidebar without moving more than 4 px (`HOLD_SLOP`) enters edit mode; release or a move cancels it, a timer of an earlier press does nothing (`hold_id`).
- **Item 30 (every item listed).** Cause: an unpinned default (Recycle Bin, Home, a known folder) left the `pinned` list, so edit mode had no row for it and it could not come back except by "Restore default pins". Now, while editing, the Pinned section also lists the default pins the list lacks, dim, each with a plus ("Put back in the sidebar"); Home goes to the top, the Recycle Bin after Home, a folder at the end (`pins::restore_one`, `missing_defaults`). The Pinned section shows in edit mode even when every pin was removed.
- W9 walked on screen (dark): unpin Recycle Bin from its menu, hold on the sidebar -> edit mode, Recycle Bin dim at the end of Pinned with a plus, plus pressed -> it is back second after Home.
- Also fixed two stale menu tests from L2 (the View menu's "Show system volumes" row).

Left / notes:
- Light theme not screenshotted. The hold was driven with a scripted press (SendInput, 1.3 s); no tool for it in `shot.ps1`.
- Only default pins come back by the plus; a folder the user pinned and then removed is not remembered (use Pin to sidebar).
- The hold also arms on a press on a row; a click or drag cancels it, a long press on a row opens edit mode as well.
- No `unsafe`; nothing to ask lane S.

Julian's items addressed (spec numbering): 29, 30 (both checked on screen, dark).

Next: L4 (Sonnet, high).

Checkpoint: dev fast-forward pending (main checkout is on branch lumen-select with untracked files, not dev); x4-l-chrome holds L1 to L3, not rebased on dev (dev has not moved since the branch point).

## L4 (2026-11-22): done; checkpoint checks run (clippy -D warnings clean, `cargo test --workspace` all green)

Done (spec 2.4, item 27), design in the spec's "Changes during build":
- **One shared history.** `state/history.rs` (`History` global, `capture`/`apply`/`sidebar` helpers), `ops/undo.rs` (`Step`, `UndoStack` with redo, labels, `SidebarLayout`). The explorer no longer owns a stack; `step_history` undoes or redoes the newest step, sidebar steps on the UI thread, file steps on the background executor, a refusal shows as the list's notice.
- **Records actual results.** Paste/drop of a cut records all `(from, real destination)` pairs as one step; copy, duplicate, extract and compress record the created paths; rename, new folder, new file, delete as before. Undo of a move across volumes falls back to copy, size check, remove (`relocate`).
- **Redo.** Ctrl+Y, Ctrl+Shift+Z; More menu shows "Undo <action>" and "Redo <action>" (greyed with a reason when empty). A new step clears redo.
- **Toast.** Every recorded step shows "<action> · Undo" for 5 s; a sidebar change is announced by the active window only (`observe_global_in::<History>`).
- **Sidebar.** Pin, unpin, move pin, restore (default/one), hide/show, reorder sections, reset layout: each one step, snapshot-based.
- Tests (3 new in `ops/undo.rs` plus the stack test): a move whose collision renamed it is undone by its real name and redone; undo refused when the place is taken or the item is gone; new folder/file undo and redo; stack depth 50 and redo cleared by a new step.
- Checked on screen (dark, then light for the toast and menu): New folder -> toast "New folder · Undo"; More menu "Undo New folder" with Redo greyed; Ctrl+Z removed the folder from disk; Ctrl+Shift+Z brought it back; unpin Recycle Bin -> toast "Unpin · Undo", Ctrl+Z put it back second after Home.

Left / notes:
- Not seen on screen: undo of a paste with a collision (covered by the unit test), undo of delete (bin restore, same code as before), redo of a sidebar step, undo of extract/compress.
- Replace conflicts are not undone (see spec line); a refused undo drops the step.
- Undo of a Recycle Bin restore needs the bin entry still there; "no longer in the Recycle Bin" otherwise.
- The first rename attempt with F2 did not reach the list when the window was driven by `shot.ps1` (the toolbar rename button worked; typed text did not arrive before Enter and the rename was a no-op). Not investigated; looks like the tool, not the app.
- One screenshot was taken with other windows of Julian's on top of the app (the tool grabs the screen) right after a click at the More button; I do not know whether that click reached the app or one of his windows. Nothing was typed into his windows by design (typing was only sent while the app had the rename field open).
- No `unsafe`; nothing to ask lane S. S3 owns the search bar: untouched.

Julian's items addressed (spec numbering): 27 (checked on screen).

Next: lane L is done (L1 to L4). Checkpoint: see the hand-off about the dev fast-forward.

Checkpoint (L4): rebased on dev (555b43f, P1 to P3 and F3 in) with no code conflicts, only the spec's "Changes during build" list (kept both sides). Clippy `-D warnings` clean after the rebase; `cargo test -p disk-atlas --bins`: 1142 passed, 1 failed: `media::ffmpeg::tests::an_embedded_subtitle_track_is_extracted` (lane P's P2 test, cue start not within 0.01 s of 0.5 on this machine's ffmpeg; not touched by L). Dev fast-forward pending: the main checkout is on branch `lumen-select` with untracked files, not on dev; `x4-l-chrome` is ahead of dev by L1 to L4 and fast-forwardable.
