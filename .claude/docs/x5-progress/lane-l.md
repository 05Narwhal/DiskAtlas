# X5 lane L progress

Worktree `.worktrees/x5-l`, branch `x5-l-bar` (created from `dev` in L1). Debug builds share the main checkout's target dir (`CARGO_TARGET_DIR=<main>/target`). Screenshots used a copy of the exe and a scratch `APPDATA`/`LOCALAPPDATA`.

## L1 (2026-11-24): done; dev fast-forward pending lane S's `unsafe` review

Done (spec 4.1), causes in the spec's "Changes during build":
- **Item 2 *R* (storage bar while indexing).** The host-drive model never read the index state, so no sweep or label could show on C:/X:. It does now: the used part is "not measured" with the sweep (theme `relief` at low alpha, `SWEEP_PASS` loop), label "Indexing… N %" when the drive has a saved total (`Search::index_progress`), else "Indexing… N items"; "Measuring…" until the kinds are cut, then the category segments grow in from the left (existing grow animation). Whole-bar sweep removed; reduced motion shows the label only. Seen on screen (dark, host drive C: while indexing): sweep band across the used part, "Indexing… 49,152 items".
- **Item 19 (stuck hover).** GPUI sends no mouse-exit on Windows, so hit tests and `on_hover` flags keep the last in-window position. `platform/hover_guard.rs` posts one out-of-window `WM_MOUSEMOVE` when the window stops being hovered; called from `Workspace::render` and `AuxFrame::render`. Seen on screen: pointer on the red close button, then a fast jump out of the window: the button is back to rest (before/after crops compared; the pre-fix build was not re-run to see the red, the cause is from GPUI's source).

Left / notes:
- **Not seen on screen:** the "N %" label (the scratch profile has no saved index for C:; it shows after a second launch), the sweep fading out and the category segments growing in on completion (indexing C: did not finish within the shot window). The sweep disappears with the piece instead of fading.
- The free part keeps its hatching (it is the normal free look); the spec's "no hatching" was read as "not-measured part is not hatched".
- Hover guard checked for the close button only; maximize, minimize, sidebar and list rows share the mechanism (root fix) but were not each exercised. Linux has no equivalent (no `unsafe` path); the hover can still stick there.
- Light theme not screenshotted (final session).
- Per-category sizes arrive only when the whole index is ready (kinds are cut from the ready index), so the bar does not grow category by category during the build; S2's per-volume sizes would allow that. Ask S2: expose running category totals if wanted.

**Ask lane S (`unsafe`):** `crates/app/src/platform/hover_guard.rs::post_outside_move`, one `PostMessageW(hwnd, WM_MOUSEMOVE, 0, lparam)` on the window's own HWND (same handle pattern as `window_drag.rs`). Needs review before the fast-forward into `dev`; record "accepted" or the fixes here.

Julian's items addressed (spec numbering): 2 (built; label percentage and fade not seen), 19 (checked on screen, close button).



## L2 (2026-11-24): done; dev fast-forward pending lane S's `unsafe` review (L1's hover guard)

Cause (spec "Changes during build"): `Thumbnails::want` re-armed the SETTLE timer on every call; two render passes per frame call it with different sets, so the timer never fired and `pump` never ran, for every thumbnail kind. Fix: `armed_for` key set, only a new key restarts the wait. Also from the first L2 attempt: model thumbnail size cap 48 to 128 MiB. Seen on screen (dark, list view of the GLB folder): models have thumbnails. Test folder is `X:\DocumentsD Printingd models\GLB files` (the earlier path in notes was mangled).

Left / notes:
- Icons view and light theme not re-screenshotted; the 766 MB GLBs stay generic; no Details reason text for skipped files.
- Folder list shows Kind "Document" for .glb (not in this unit's scope).
- A repaint loop calls `want` ~100 times a second while indexing; harmless now, but a cheap early-out if the set is unchanged would save work.
- No new `unsafe`. Julian's item addressed: 4.
