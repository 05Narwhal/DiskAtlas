# Lane D progress (Y2)

Worktree `.worktrees/y2-d`, branch `y2-d-drag`.

## D1: spring-loaded folders (item 25) , 2026-11-28

**Cause (traced).** Every window's `Explorer` observes the one `SpringState` global, and the oldest runs first. Its `take_fired` emptied the cell, then `spring_open` returned early because that window was not the active one (`!window.is_window_active()`). The window that was hovered never saw the target, so the outline flashed (timer and flash are global) and nothing opened. Same early return for a drag coming from another program: the hovered window is not the active one. Single window, rows and sidebar: the hold opened the folder (log: `spring fire ready=true`, `spring_open active=true drag=true`, screenshot mid-hold shows C:\ open with the ghost `big` over the sidebar row).

**Fix.** `SpringState` remembers the window of the held target (`over(cx, key, window)`, `leave_all`); `fired` carries `(Key, WindowId)`; `take_fired(cx, window)` takes only its own window's target and puts another's back (a `Cell`, so no notification, the Y1 loop stays fixed). `spring_open` checks only `has_active_drag`. Tests: `a_fired_target_waits_for_its_own_window`; the loop test still passes.

**Not done / left.**
- Hold on a tab to activate it: `Key::Tab` belongs with lane T's strip (`titlebar.rs`, `app/tabs.rs` are T's). Hook for T: in the strip's `on_drag_move` for `DragPaths`/`DragEntries`/`ExternalPaths`, call a spring `over` and on fire call `activate_tab`. Not edited by D.
- Breadcrumb segments already use `accept_drops` (`Key::Path`), covered by the window fix.
- Flash outline is keyed by `Key` only: two windows with the same sidebar path both flash. Cosmetic.

## Advisor calls
1. After trace: root cause is take-then-check across windows, not only external drags; fix shape as above; clean the fixture.

## Housekeeping
- My test drags released over the sidebar row `Local Disk (C:)` once and copied `big` to `C:\big` (10 small files, created 22:09 on 2026-11-28). The shell refused to delete it (protected path). **Julian: delete `C:\big`.**
- Fixture `X:\disk-atlas-testing\fixtures\da_shot` restored.

## Verification (D1)
- `cargo test -p disk-atlas --bin disk-atlas -- spring`: 7 passed. `cargo clippy -p disk-atlas --all-targets -- -D warnings`: clean.
- Driven (scratch profile `y2-d`, throwaway fixture under `profiles\d\fix`): in a second window (Ctrl+N), a held drag over the folder row `aaa` opened it mid-drag with the drag ghost still in the list (screenshot taken mid-hold, nothing dropped). Earlier, single window: sidebar `Local Disk (C:)` and a row both opened.
- Not done: the pre-fix failure was not reproduced in the second window (a 22 min rebuild of the old tree); the cause line rests on the code and the advisor's reading, the fix on the driven result above.
- Advisor moment 3 not used: the change touches only drag call sites in `explorer.rs` and D's own `dnd.rs`/`spring.rs`; no unsafe, no engine.

## D2: drop on the Recycle Bin row (item 27, host part), 2026-11-28

**Built.** `dnd::accept_bin_drops` on the sidebar's bin row (`sidebar.rs` place_row): host rows (`DragPaths`) and files from other programs (`ExternalPaths`, OLE) queue in `DropRequests::bins`; each explorer's observer drains them through `guard_open` then `recycle` (same path as Delete: toast, undo step, permanent-delete offer on refusal). New `spring::Key::Bin`: a hold over the row opens the bin (`spring_open` calls `show_recycle`). Rows of a disk/image/archive (`DragEntries`) show the not-allowed cursor and do nothing.
**Left.** A writable foreign volume's own bin needs H3's `trash_dir` (not on dev yet): wire `DragEntries` drops to it once H3 lands. Read-only refusal is the not-allowed cursor today, no text.
**Verification.** clippy `-D warnings` clean; `cargo test -p disk-atlas --bin disk-atlas -- spring dnd`: 11 passed. **Not driven** (no drag run against the real window; no screenshot): Julian's check or D3's session should drag a file onto the bin row.
**Advisor:** none used (no unsafe, no engine; approach followed the spec directly).

## D3: Windows' conflict flow (item 24), 2026-11-28, DONE, 2026-11-29

**Built.** `ops/merge.rs`: `Resolve` (default rule, merge flag, per-destination-path answers, open images), `scan` (file-level clashes, recursive; folders that meet merge), `merge_dir` (copy and move; skipped files stay in the source; Replace onto an open image refused). `host_job` measures only what will be written and records merged pieces (`Copying::Made`/`Relocated`) so undo names only new items, never the existing folder. `undo::relocate` creates a missing parent. `components/conflict_list.rs`: tick rules, header boxes, "Skip N same date and size", cursor, step-1 texts. `components/modal.rs`: large option rows (step 1) and the grid (step 2: arrows move, Space ticks, Enter continues, Esc cancels, header boxes tick a column). `views/explorer.rs::transfer`: Merge question, then step 1 (Replace / Skip / Let me decide / Cancel), then step 2. Neither box ticked = skip; Continue waits for one tick (guess at Windows, to confirm).
**Verification.** 57 focused tests pass (`merge`, `conflict_list`, `host_job`, `ops::`), clippy `-D warnings` clean, cargo fmt applied. **Not driven, no screenshots**: fixture `X:\disk-atlas-testing\profiles\d\fix2` (copy folder `src` into `dst2` gives the Merge question and 4 clashes) is ready, app built; run it with the scratch profile.
**Left.** Both-step screenshots. Thumbnails in the grid (needs Thumbnails `want` shared with the explorer's, which replaces queued wants: do it carefully). Advisor moment 3 (copy/move/undo semantics, `transfers.rs`) not used; `git rebase dev` and the fast-forward not done: dev fast-forward pending. Undo of a Replace does not restore the binned old file (as before).
**Advisor:** 1 call (approach: per-file Resolve, merge, undo records, result slot).

**D3 finish (2026-11-29).** Rebased on `dev`. Driven on the scratch profile (copy `src` onto `dst2`): the Merge question, step 1 (three rows), step 2 (grid, header boxes, "Skip 2 files with the same date and size", Continue disabled until a tick). Fixed: the right column's checkboxes drifted per row (cells sized to content); header and cells are now a fixed half each (`modal.rs`). Keep both on `notes.txt` gave `notes (2).txt`; the incoming `photo.png` replaced the old one (old to the bin); untouched rows were skipped; undo removed only what the merge made (`fresh.txt`, `notes (2).txt`, the new `photo.png`) and left the `src` folder. Screenshots: scratchpad only (dark), light in unit Z.
**Not done.** Thumbnails in the grid (needs the Thumbnails `want` shared with the explorer's, which replaces queued wants). Undo of a Replace does not put the binned old file back (it stays in the Recycle Bin). D2's bin-row drop is still not driven.
**Build note.** While lane H edited `atlas-fs-core/src/fs.rs` (uncommitted, outside our tree) every lane's build failed for a few minutes; waited it out.

**Advisor (moment 3), 1 call:** found Replace could bin a whole folder when a file met a same-named folder, and a cancel gap between binning and copying. Fixed both (`merge.rs`, a test `replace_never_bins_a_folder_for_a_file_of_the_same_name`; `place` bins after its cancel check). Symlinks inside a merged folder are skipped on a copy, same as the plain copy path ("links are not followed and not copied").
**What Julian will see on the hand-check.** Undo of a Replace leaves the name empty (the new file is removed; the old one sits in the Recycle Bin).
**Housekeeping.** My fixture's old `photo.png` (29 KB, 2026-11-28 23:06) went to Julian's real Recycle Bin: delete or ignore. Fixture `fix2\dst2\src\photo.png` is now 29 KB of zeros, not a PNG.

## D4: drag gather and spread (item 28), 2026-11-29

**Built.** `state/drag_flight.rs` (pure maths and shared state): `pick` (grabbed first, then the nearest selected rows in view, at most 8, O(visible)), list and tile deltas, `progress` (180 ms OutCubic, 15 ms stagger, tokens `DRAG_GATHER` / `DRAG_STAGGER` in `theme/motion.rs`), a drop counter and a hand-over flag, `Flight` (held by the ghost) and the `Spread` global. `components/drag_ghost.rs`: `DragGhost::rows` draws the flight (bare icons fly from their rows to the stack at the pointer, the card and up to four cards behind it fade in, a count badge); `DragGhost::plain` is the old ghost (sidebar pins). Its release (`observe_release`) sets `Spread`: Drop (a drop target called `note_drop`) shrinks and fades the stack into the pointer; Cancel flies each icon back to its row. `views/explorer.rs`: `gather_flight` (built in the drag sources, bounded by the rows in view), `spread_overlay` (deferred, anchored, no input), `leave_window` marks the hand-over so the OS drag gets no in-window flight. `note_drop` is called from every drop handler (dnd.rs accept_drops and the bin row, the explorer's row and list handlers, the sidebar's pin drop). `picture()` (the OS drag image) now draws the stack too (up to 5 cards).
**Verification.** 21 focused tests pass (`drag_flight`, `drag_ghost`, `spring`, `dnd`), clippy `-D warnings` clean, fmt applied. **Driven** on the scratch profile with `DISK_ATLAS_DRAG_SLOW=40` (a test knob read in every build, `drag_flight::slow`, that stretches both flights; 1 when unset): a 5-file selection grabbed on `file-03.txt`: mid-gather screenshot shows the icons flying from rows 01 and 05 (and the others) toward the pointer with the card fading in; the settled stack shows the card, 4 cards behind it and the badge `5`; a release on the list (drop, "Already in this folder") shrinks and fades the stack into the pointer; a release on the toolbar (no target) flies the icons back toward their rows. Screenshots (dark) in the session scratchpad only; light in unit Z.
**Not done / guesses.** (1) Icon start spots are computed: list icon at the cell's left, centred; tile icon centred at the tile's top (`tile - icon) / 2`); the list case matched the screenshot, the tile case was not driven. (2) A drop's "into the target" is the stack shrinking into the pointer (the target is under it), not a flight to the target's rect. (3) Cancel returns to the grab-time row positions; a folder change or scroll during the drag only makes the icons land elsewhere while fading. (4) A drop handler that does not call `note_drop` plays as a cancel. (5) The OS drag image's stack is tested for size only, not driven. (6) Pointer-leaves-window: no in-window flight (hand-over flag); not driven. (7) Reduced motion: settled stack, no spread (code path; not driven).
**Advisor:** 2 calls: before building (approach: deltas from the grabbed element, spread overlay, drop counter); moment 3 on the shared-file edits (explorer.rs, sidebar.rs call sites): no issues.

## D5: the Recycle Bin row takes rows of a writable disk (D2 follow-up, item 27), 2026-11-29

No unit in the design (it says D has no leftover beyond H5); the manager named it D5: wire `DragEntries` drops to H3's bin and drive the bin-row drop.

**Built.** `transfers::Selection` carries `bin: Option<BinRoute>` (the volume's `PortableWriter` and the folder the rows are in), set in `from_listing` only when the volume is open for writing and `can_trash()`. `dnd::accept_bin_drops`: a `DragEntries` drag whose selection has a route gets the drop outline and the hold-to-open spring; any other (read-only disk, archive, phone) keeps the not-allowed cursor and never opens the bin. A drop queues the selection in `DropRequests::disk_bins`; the explorer's observer drains it into `trash_dropped`, which runs `writer.trash` (a rename into `.Trashes/<uid>`, no copy) through `run_op`, with the same error words as Delete. `DropRequests` now derives `Clone`, so the four hand-written copies of the queue in the push functions are one line each.
**Verification.** Focused: `dnd`, `spring`, `transfers` 42 tests pass (new: `each_kind_of_bin_drop_waits_in_its_own_queue`); clippy `-D warnings` clean; fmt applied. **Driven** (scratch profile, copy of `hfsplus-c4a-harness-hfsplus.img`, a non-journaled HFS+ image): (1) read-only volume, `plain` dragged onto the bin row: nothing happened (29 items). (2) Enable writing confirmed, same drag: `plain` left the list at once (28 items); the image now holds `.Trashes` (the original image had none) and `fsck.hfsplus -fn` in WSL says "appears to be OK". Screenshots (dark) are in the session scratchpad only.
**Not driven.** The host-file drop onto the bin row (D2's other half, `DragPaths`/OLE): no host-side drag was run. A journaled image and the `.Trashes/<uid>` choice rule are H3's tests. The cursor itself cannot be captured by the screen grab, so "not allowed" while hovering is by code, not screenshot. Light theme in unit Z.
**Not done / guesses.** The list refresh after the drop is the current window's listing; a second window showing the same folder updates only if it watches the volume (not checked). No undo step is recorded (same as Delete on a disk).
**Housekeeping.** `X:\disk-atlas-testing\profiles\d\fix4.img` is a scratch copy now holding `.Trashes`. UI lock taken and released.
