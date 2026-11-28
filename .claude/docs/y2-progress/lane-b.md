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
