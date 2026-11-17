# Lane E progress

## E1 done (2026-11-16)
- Icon set: no Lucide offline, so the 52 new icons are hand-drawn in the existing style (16 px grid, 1.4 px round strokes, like the `kind_*` glyphs): `assets/icons/ui_*.svg`. Names live once, in `ui_icons!` in `theme/glyphs.rs` (`theme::Icon`, `Icon::ALL`, `.path()`); `assets.rs` serves `ICON_ASSETS`. To add an icon: drop `ui_<name>.svg`, add one line to the macro. Reuse `Glyph` kind icons for Pictures/Music/Videos/Folder.
- Menu (`components/menu.rs`): `MenuItem::icon(Icon)` / `.glyph(Glyph)` fill the 16 px icon column (shortcut column already existed, read from the keymap); `MenuItem::icon_button(icon, tip, action)` consecutive items draw as the top action row with tooltips (shortcut appended). Row is one stop for Up/Down; Left/Right move along it. Keyboard focus ring (1 px `ink` border) only after a keyboard move; hover is a fill only.
- Tests: row stepping, row neighbour, item_top with heights; icon assets well-formed.

## Deviations / for later
- Menu entrance stays fade + 4 px rise (`motion::QUICK`), not fade + scale 0.98: GPUI 0.2.2 `Div` has no scale transform. E9's motion pass may revisit.
- Nothing uses the icons or action row yet (E2 does), so there was no running screen to screenshot; E2 must check dark and light.
- Some icons (pin, settings, folder_open) are simple approximations; E2/E9 should eyeball them in the app and redraw any that look off.

## Left
E2 onward. No asks for other lanes.

## E2 done (2026-11-17)
- Menus (`state/menus.rs`): file rows on the host get the icon row (Cut, Copy, Rename (single), Share, Delete), Open / Open with / Quick Look, Copy as path, space map rows, Set as desktop background (pictures), More > (Copy name, Mac path, node id), Properties. "Copy as" submenu and every "Show in Explorer" are gone. Folder menu: New folder, Paste (when `ops_clipboard` holds items), Refresh, Copy as path. Sidebar, disk, volume and crumb menus got icons. `BUILT.host_operations` is on.
- Settings: Light/Dark labels with `day`/`night` migration on read; defaults table (see spec "Changes during build"); motion: section slide+fade, switch thumb slide, choice fill cross-fade, filter fade, all via `Moved`/`content_moved` in `views/settings.rs`, reduced-motion aware.
- Checks: `cargo fmt`, clippy `-D warnings`, `cargo test --workspace` pass (754 app tests).

## E2 not done / deviations
- **No screenshots taken** (shot.ps1 targets by title and could hit the Claude window; see memory). Light and dark of the menu, action row and Settings still need an eyes-on check at the next checkpoint. The merge to `dev` is not done for the same reason.
- Choice pill cross-fades between options instead of sliding (a GPUI `Div` cannot measure neighbours). Help-text reveal not done: help text is always visible in the rows.
- Disk-image "Show in folder" row removed, not replaced: it needs navigating to a host folder, which E3's path field will provide (`VolumeFacts.image` is kept for it).
- Pin, Label, Compress rows are absent (E5, E9). Copy as path has no shortcut: Ctrl+Shift+C is Copy to this computer.
- Share, Open with, Set as background rows show a notice until W7 builds the shell calls.

## Left
E3 onward. Ask for lane W: none. Merge ◆ pending as above.
