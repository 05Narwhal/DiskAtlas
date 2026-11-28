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

## T2 (item 16): IN PROGRESS (usage limit hit mid-unit; relaunch T2)
Done and committed: `state/tab_scroll.rs` (pure snap/step/reveal/overflow/wheel maths, 8 tests pass, `cargo test -p disk-atlas tab_scroll`). Not wired into the strip yet. `tab_strip.rs` is untouched.
Advisor call 1 (after reading) made. Its plan, which I adopted:
- Keep flex sizing; no computed tab widths. Titlebar: keep the strip `flex_shrink().min_w_0()` and the `flex_1().min_w(TAB_DRAG_GAP)` gap (already 48 px, meets the 46 px rule).
- Strip root: `[left arrow slot][viewport][right arrow slot][+]`, root `h = (TAB_BAR+CONTROL)/2 = 36`, `.self_end()`, `items_start` so the plate keeps its join under the viewport clip. Viewport: `flex_shrink min_w_0 overflow_hidden relative`, inner row `left(-scroll)`; plate and `measure` stay inside the inner row. Record `viewport` and `content` bounds in `Layout`.
- Overflow = `tab_scroll::overflows(n, 96, gap, viewport_w + 2*arrow_w*arrows_ease)` (that sum keeps the mode from flapping when the arrows appear). Only in overflow: tabs `w(96).flex_none()`, inner `flex_none w(content_width)`. In the viewport canvas prepaint, if the mode differs from what render used, `window.request_animation_frame()`.
- Arrows must `occlude` (the row is a caption drag layer). Slot width and opacity tween 0..24 px (`Ease`). Use `icon::BACK` / `FORWARD`; dim at the ends. The wheel (`on_scroll_wheel`; vertical counts as horizontal, delta negated, `WheelStep`) works over tabs only if tabs use `block_mouse_except_scroll()` instead of `occlude()` (exists in gpui 0.2.2; checked). Wheel consumed only when overflowing.
- Scroll target is always a snap point; `scroll_to` starts an `Ease` from the shown value. Re-snap in render when the viewport changes. Reveal the active tab (`tab_scroll::reveal`) after an active change; hold it until the arrows stop animating.
- Drag: `slot_for` left must be relative to the inner row's origin (`content.origin.x`), not the strip's. The lifted tab clamps to the viewport in overflow. Edge auto-scroll: while dragging within ~24 px of a viewport edge, one step per ~300 ms from render with `request_animation_frame` (works with the pointer held still). `torn()` now uses the 36 px strip's bottom.
- Titles: swap `.truncate()` in `face` for `middle_text::end_line(title).flex_1()` (GPUI's truncate clips with no ellipsis; B1's cause). Below 120 px width the close button shows on hover only (also for the active tab), overlaid at the right with the tab fill, no 20 px spacer.
- `TAB_WIDTH` 220 -> 240 (spec). Keep T's own hover tween (U2's helper not on dev).
- Screenshot: seed 30 tabs through the scratch profile's saved session if possible rather than 30 Ctrl+T (UI lock). Mid-scroll = scrolled to the middle, both arrows live.
- Hold-a-tab spring (from D, above) is not in T2's spec; only if budget remains, else leave open.
Not run yet: clippy, a screenshot. Nothing pushed to dev (nothing new to fast-forward beyond the module).
