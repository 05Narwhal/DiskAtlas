# Lane B progress (Y2)

## B1 (items 3, 4, 29 light sidebar)
- Row text rule (`components/sidebar.rs`): name `flex_1` with `min_w(NAME_MIN = 64px)` and an ellipsis; detail `flex_shrink` + `min_w_0` + ellipsis, so the detail keeps its width until the name is at ~8 characters; 12 px between them (8 gap + `DETAIL_MARGIN` 4). The old 30%-of-row cap on the detail is gone (it cut "Lexar SSD NM790 4T" without room).
- Audit of two-text rows: `row` (This computer, volumes, whole-disk rows), `disk_heading` (Disks) share `detail_text`, so both follow the rule. `writing_mark` uses `detail_text` too. Other sidebar rows (places, tags) have a single text.
- B4 proposal (no code change; Julian picks with the checkpoint shot). Today in `theme/colors.rs` DAY: `chrome` 0xE4EAE8 (veiled to 72% over the blur for the sidebar) against `sheet` 0xFAFBFA, and `hover` 0xEBF0EE is *lighter* than chrome, so a hovered or current sidebar row barely shows.
  - Option 1 (gentle): chrome 0xDCE4E1, and the sidebar's own hover/current fill the existing `field` 0xD9E1DE darkened to 0xCFD9D5.
  - Option 2 (firmer edge): chrome 0xD5DDDA (the `line` tone), hover/current 0xC8D2CE; the sidebar and the sheet then separate without needing the divider line.
  Both keep ink 0x15201D above 7:1 on the sidebar. Sidebar-only hover would need a separate `sidebar_hover` colour; changing global `hover` also affects list rows.
- Cause found: GPUI's `truncate()` shapes a nowrap line once at its natural width and returns that cached size when a flex row later gives it less, so the text clips with no ellipsis. Fix: `middle_text::end_line` / `end_label`, an element that re-shapes on every layout and cuts the end. `NAME_MIN` is 96 px, not 64 (8 chars): at the default sidebar width 64 left "Local Dis…". Screenshot (dark, default width, scratch profile): rows ellipsize, 12 px gap; three-width and light shots left to unit Z. The disk bar under a Disks row already ends at the row padding.
- Checks: cargo check, clippy -D warnings, focused test `end_elision` pass.
- Advisor calls: none (medium unit, no engine or shared-file change).
- Left for B2/B3: see spec §6. Julian's decision needed: B4 option 1 or 2.

## B2 (item 23, R)
- Cause and fix as the spec's "Changes during build" line. `storage_bar.rs`: `ensure_kinds` also runs for Volume sources (drive = `same_volume_drive(live_volume)`); the Volume model takes `shared_kinds` from that drive's cache for the current part and for the status (no more "Measuring…").
- Checks: clippy -D warnings (app) pass. Not run live (no test volume driven); screenshot and X: from Disks check left for the hand-check. No new test (pure wiring over GPUI state).
- Advisor calls: none (cause was one reading; skipped to save budget).

## B3 (item 13), first session: Suggestions built, rest open
- **Done:** `state/cleanup.rs` (candidate folders, bounded measuring, `takeable` filter, trash/purge, 5 tests) and `components/storage_tips.rs` (the Suggestions block in the bar's details: size, Open, Clean up with a modal). Hooked into `storage_bar.rs` with four additive edits (field, `let tips` block, one subscription at the end of the vec, `.child(self.tips)` plus its height). clippy -D warnings and `cargo test -p disk-atlas cleanup|storage_tips` pass.
- **Groups:** Temporary files and Browser and app caches go to the Recycle Bin in one `trash::delete_all` call (modal says the space returns when the bin is emptied; "N items stayed" if any stay); Disk Atlas caches (thumbnails, staged) and the Recycle Bin purge are permanent and say so (Critical modal). Cancel is listed first so the modal focuses it.
- **Safety:** a clean-up takes only entries older than 24 h, not hidden on unix, plain files or folders, not links, and never a Disk Atlas folder (`own_folders`: every `storage::Kind`, drag stage, media extract) or one holding one. The size in the modal is the sum of exactly those entries. Candidate folders must be 2+ levels deep (or the temp dir) and never the profile or `%LOCALAPPDATA%`.
- **Expansion per window (item 20):** delivered by L1's `WindowLayout` (`disk_view.header_collapsed` moves there). I did not touch that code.
- **Categories:** the existing ten kinds (Pictures, Movies, Audio, Documents, Applications, Code, Archives, Disk images, 3D models, Fonts), Other and System already give coloured segments, hover size and share, legend and grow-in. Caches, temp and the bin are in Suggestions only, not bar segments: the index splits by file type and a walk's bytes subtracted from it would double-count.
- **Open:** lands on the group's largest folder via `open_host_folder` (adds a root source for a folder inside a drive; check it leaves no stray sidebar row or saved source); the bin opens the Recycle Bin view.
- **Not done (B3 continues):**
  1. Screenshot (spec 1.5). Cheap route: pre-seed the scratch profile settings with `disk_view.header_collapsed = off` (or L1's key after rebase), no input needed. NEVER click Clean up in a driven run: `%TEMP%` and the bin are Julian's real ones.
  2. Keyboard path: Open and Clean up have no tab stop yet (app-ui rule).
  3. dataviz validator on the palette (12 tints) in both themes: not run.
  4. Rebase on `dev` once L1 lands; resolve `storage_bar.rs` (L1 adds `layout` to the struct, `new` and subscriptions).
  5. No test of the view (GPUI); Windows trash of a locked file untested.
- Advisor calls: (1) approach, before building; (2) before commit: filter what Clean up takes, Cancel first, stage by name, subscription order, honest open items. All applied.

## B3, second session
- Rebased on `dev` (U1 only; **L1 is still only on `y2-l-list`, not on `dev`**), so nothing of L1 was touched or merged. Item 20 (per-window expansion) stays L1's `WindowLayout`; B3's `storage_bar.rs` rebase against it is left for when L1 reaches `dev`.
- **Keyboard path done:** `storage_tips.rs` rows' Open and Clean up are tab stops (`FocusHandle` per row, kept in `StorageTips.focus`), `BUTTON` key context, `controls::Press` (Enter / Space) calls the same code as the click, ring only on keyboard focus (`keyboard_only`), as in `copy_ui::outline_button`. clippy `-D warnings` (app) passes.
- **dataviz validator (kind tints, glyph order, both themes): FAILS.** Day on `#FAFBFA`: chroma floor (7 of 12 read gray: Folder, Picture, Archive, Font, Disk image, Other, Application-ish), adjacent CVD ΔE 2.4 (Code ↔ Movie), normal-vision floor 6.8 (Document ↔ Folder). Night on `#172124`: lightness band (all 12 above L 0.73), chroma floor, CVD 2.3 (tritan, Code ↔ Movie), normal 5.0. Contrast vs surface passes in both. The 12 tints are the app's file-kind icon tokens (`theme/colors.rs`, shared) and 12 exceeds the skill's 8-hue categorical limit, so no single palette can pass. The bar's mitigation: segments carry a 2 px gap, a legend with names, and hover size and share (secondary encoding). **Not repainted:** changing the shared kind tokens also repaints every file icon; Julian's call (open decision below).
- Lock-step with another lane: `atlas-fs-core` (outside the repo) had H's uncommitted `batch` edit that did not compile for a while; waited for it, did not touch it.
