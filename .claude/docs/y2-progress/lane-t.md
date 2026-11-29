# Lane T progress

## T1 (items 5, 17, 18): DONE
- Item 5: hover layer and `measure` canvas pinned to the tab corner (`tab_strip.rs`).
- Item 17: token `tab_inactive` (both palettes, `set`, `mixed`, contrast test). Inactive tabs fill with it, hover mixes it half way to `chrome` (tweened); the active plate is `chrome` and runs to the row's bottom edge with top corners rounded.
- Item 18: `TabItem.icon`; `icon_of` in `app/tabs.rs` (drive/Home at a source root, known folders and Home on the host, else the plain folder). The app has no per-folder custom icons beyond the known folders, so none was built. `disk_glyph` in `sidebar.rs` made `pub(crate)` (one word, B's file).
- Fix after the first screenshot: a host source's top (Home, a drive) is decided by its host path, not its label, so the Home tab shows the Home icon.
- Screenshots (dark, by pid, scratch profile): 3 tabs and 2 tabs, plates aligned, inactive fill, Home icon. Hover state not shot; hand-check.
- Advisor calls: 2 (after reading: confirmed the cause; before the commit: sound, listed the cleanups, all done).
- Checks: `cargo check`, `cargo test -p disk-atlas colors` (6 ok), clippy `-D warnings` clean (CARGO_BUILD_JOBS=2 after an earlier run was killed for low memory).

## For T2 (from y2-d, D1 is on dev)
Hold-a-tab-to-activate: in the strip's drag-over handling for DragPaths/DragEntries/ExternalPaths call `SpringState::over(cx, Key::Tab(id), window_id)` (add the `Key::Tab` variant in `state/spring.rs`) and on the fired key call activate_tab (`take_fired(cx, window)`). D1 did not touch titlebar.rs or app/tabs.rs. Not done in T1 (unit scope).
- The plate is about 4 px taller than the strip so it joins the toolbar. When the strip clips and scrolls, that clip would cut the join: make the strip as tall as the row, bottom-aligned.
- The plate slide on a tab switch was not watched. If the old tab's new fill hides it, hold that fill back until the tween ends.

## T2 (item 16): DONE (wheel, drag-to-edge and light theme not driven)
Wired in `components/tab_strip.rs` as the advisor planned (call 1, previous session): strip root `[left arrow][viewport][right arrow][+]`, 36 px tall with a 4 px top margin so it ends at the row's bottom; viewport clips, inner row `left(-scroll)`; overflow = `tab_scroll::overflows(n, 96, gap, viewport + 2*24*arrows_ease)`; tabs `w(96).flex_none()` and the inner row `w(content)` only in overflow; arrows tween 0..24 px and occlude; snap/step/reveal from `state/tab_scroll.rs`; reveal of the active tab held until the arrows settle; wheel on the viewport (tabs use `block_mouse_except_scroll`); edge auto-scroll one tab per 300 ms while a lifted tab is within 24 px of the viewport edge (also with the pointer still); `slot_for` left is relative to the inner row; lifted tab clamps to the viewport in overflow; titles use `middle_text::end_line`; below 120 px the close button shows on hover only, overlaid with the tab's fill; `TAB_WIDTH` 240, new tokens `TAB_NARROW`, `TAB_ARROW`.
- Drag area: the `flex_1().min_w(TAB_DRAG_GAP)` gap in `titlebar.rs` is 48 px (rule: 46), untouched.
- Screenshot (dark, by pid, scratch profile `t2` with 30 saved tabs): start (right arrow live, left dimmed), after 6 and after 14 arrow clicks (both live, left edge on a tab edge). Ellipsised titles seen.
- Checks: `cargo check`, clippy `-D warnings` clean, `cargo test -p disk-atlas tab_` (23 ok, incl. the 8 scroll tests).
- Not driven, hand-check: mouse wheel over tabs; dragging a tab to the strip's edge (auto-scroll) and a reorder while scrolled; light theme; hover-held reduced motion.
- Left open: tab widths in the non-overflow range are flex-shrunk, not tweened (only the arrows, scroll and plate are); a reorder slot is re-evaluated on pointer moves only, not on an edge step with the pointer still; hold-a-tab-to-activate spring (D's `Key::Tab`, not in T2's spec) not done.
- Advisor calls this unit: 0 (call 1 of the unit's plan was in the earlier session; no failure repeated, no shared engine file touched; `theme/scale.rs` got two consts and a width).
- Note: `atlas-fs-core` (lane H's uncommitted edit) briefly stopped every lane's build; y2-h fixed it on request.
