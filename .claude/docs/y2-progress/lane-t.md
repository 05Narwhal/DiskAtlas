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
