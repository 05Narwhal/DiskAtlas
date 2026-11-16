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
