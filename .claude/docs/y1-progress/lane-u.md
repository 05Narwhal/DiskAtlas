# Lane U progress

## U1 (items 23, 16, 25 settings) — DONE 2026-11-28 (check, 95 focused tests, clippy -D warnings, fmt clean; dark screenshot of Storage and cache taken; no advisor calls: none of its moments applied beyond the trace, which was one grep)

Done:
- Item 23 cause: `format::size` hardcoded 1024 and `Settings::size_unit_base` had no caller. Fix: `format::set_unit_base` (atomic), fed at startup (`main.rs`) and on every settings change (`Settings::update`); `size_with_base` is the pure formatter (tested). Known gap: the toolbar Size-menu thresholds (`toolbar.rs` MB/GB) stay binary.
- Audit: removed settings nothing read: finder_views, details_pane, folders_first, permission_notice, save_search_indexes, ql_remember_bounds, conflicts, log_level, keep_forks_on_copy, copy_system_items. (keep_forks/copy_system_items belong to lane T's transfers if wanted back.)
- Pages: General, Appearance, Files and folders (Browsing + folder sizes + copying), Quick Look, Keyboard, Disks and writing, Storage and cache (old Advanced), About.
- Item 16: `state/storage.rs` (measure and clear thumbnails, staged copies, saved indexes, logs), "Kept on disk" group with per-kind Clear and Clear all (inline confirm; T's modal not landed yet).

Build note: worktree needs Julian's uncommitted Cargo.toml/Cargo.lock copied in; never staged.

Left for U2/U3: accent picker; polish pass; swap the inline Clear-all confirm for T's modal once it lands; light screenshots in unit Z.

## U2 (accent picker) — DONE 2026-11-28 (check, clippy -D warnings, fmt, 47 focused tests; dark screenshot by pid, swatch click and square drag driven live; no advisor calls: none of the Rules' moments applied)

Done:
- Eight swatches (blue, teal, indigo hand-tuned; violet, rose, orange, green, graphite fitted) plus Custom: SV square, hue strip, hex field, live preview ("Selected item", pin link), "Adjusted to stay readable" note when nudged. Code: `views/settings/accent.rs`; `Colors::set_accent(id, custom, night)` / `set_accent_rgb` fit lightness (400 steps, nearest to the pick) so on_mark ≥ 4.5, mark ≥ 3 and pin ≥ 4.5 on the surfaces; never rejects. Test covers all swatches and 11 extreme customs (black, white, yellow...) in both themes.
- Settings: `accent` gained the new ids and `custom`; hidden `accent_custom` (RRGGBB). The `accent` row is replaced by the block; search counts it.
- Hex field uses the label-name key interceptor (F's text field has not landed): swap it when F1 is on dev (caret placement, click-outside ends editing).
- Not done: light-theme screenshot (unit Z); selection ring has no animation (the palette itself cross-fades on change).
- Flaky under parallel load, unrelated: `settings::tests::flush_waits_for_the_worker...` (passes alone).

Left for U3: polish pass (after W1 on dev).

## U3 (polish pass) — IN PROGRESS 2026-11-28

Before shots (dark, by pid): `X:\disk-atlas-testing\shots-u3\before-*.png` (main, settings General/Appearance/Storage). Light in unit Z.

List of screens and what changes (written before building):
1. Settings (all pages): rows sit on one soft card per group (`colors.chrome` well, `radius::well`, hairline dividers) instead of a bare list; one left edge on every page (Storage rows were flush-left, others 14 px in because of the "changed" dot); control column right-aligned and the same height; hover tint on rows; nav items get hover/press and a focus ring on keyboard only (a mouse click now leaves a ring); wider default window (the 762x562 default wraps most help text).
2. Sidebar: the "disks need permission" paragraph becomes a small tinted notice card; disk rows give the name room and set the size in the right edge.
3. Main window: only spacing/hover fixes found in the audit below; the tab strip and top row are W's and are left alone.
Audit notes from the before shots: help text wraps at ~40 chars in Settings, Storage values/Clear buttons use three different widths, a mouse click on a nav item leaves a focus ring.
Apple-design review of the before shots (short): High: the context menu is translucent so row text shows through it (legibility); the sidebar permission paragraph is a bare wall of text and disk names collide with their size. Medium: Settings has no grouping, mixed control placement, a mouse click leaves a focus ring on a nav item. Quiet utility look is right, no template problem. (Correction to the list above: the top row IS polished here, after `git log y1-w-window -- titlebar.rs`; tokens, hover, spacing only.)

U3 done in this session (first slice; commit "Y1 U3"):
- Settings: group rows now sit on one card (`Self::card`, `colors.raised`, `radius::well`, hairline dividers) on every table page, Storage and cache, Actions and System integration (incl. the global-shortcut row); default window 900x660 (saved bounds still win); nav focus ring shows for keyboard input only (a mouse click leaves none). Storage sizes right-aligned.
- Context menus and cards are opaque: `shown_colors` no longer veils `raised` under glass (GPUI blurs only behind the window, so the menu showed rows through its text; `menu_alpha` is now unused but kept in the theme file format).
- Sidebar: the permission notice is a card (`raised`, `radius::well`, 12 px padding, 8 px side margin).
- Shots: before/after in `X:\disk-atlas-testing\shots-u3\` (before-*, after-*), dark only.
- Apple-design review: as above.
Left (next session, same unit): (a) settings blocks still bare: themes, label names, accent, keyboard key lines, permission, about; wrapped segmented controls sit 14 px left of their label (the "changed" dot indent); (b) sidebar disk rows: name vs "C: · 3.7 TB" and This computer detail clip ("Lexar SSD N"): V1's rows, needs a layout decision; (c) audit grep: `rounded_*` vs `radius::*`, `px(` literals, clickable without hover; (d) top-row hover/press tokens (W1's code, no structural change); (e) hover animation: GPUI `.hover()` is instant, no hover-tween pattern exists in the codebase, not building one (gap noted); (f) light screenshots in unit Z.
Advisor calls: 1 (after reading: add apple-design review + more before shots, own the top row, make the audit a grep, wrap custom blocks in cards, keep render_row stable, neutral tokens, no hover framework).
Note for the next session: test that `X:\disk-atlas-testing\ui.lock` does not exist BEFORE writing it (this session's first after-run overwrote another lane's lock with `Set-Content`, which probably sent that run's input nowhere). `theme::track_input` is on the aux-window root (`aux_window.rs:773`), so the Settings nav ring does show for keyboard input.

## U3 second slice — DONE 2026-11-28 (check, clippy -D warnings, fmt, 43 settings tests; dark shots by pid in `X:\disk-atlas-testing\shots-u3\a2-*.png`: General, Appearance, Keyboard, About; no advisor call: no moment applied, `views/settings.rs` is lane U's own file)
- Keyboard groups (both the rebindable and fixed keys), Label names, the custom start folder, the disk permission row and About now sit on the same soft card as the table rows (hairline dividers, `ROW_HEIGHT`).
- The "changed" dot moved into the card's left gutter (absolute), so a wrapped segmented control now starts at the label's left edge (General's "Size units" shows it).
- Audit grep: no literal `rounded(px|N)` or `rounded_sm/md/lg` anywhere in `crates/app/src` (radius scale holds). The hover/press audit of the 108 click handlers in `components/` was not done (too broad for the budget): list it for unit Z or a later pass.
- Not verified by eye: the Disks page (a click on its nav item did not land in the driven run; code compiles and `every_section_draws` passes). Themes block left bare on purpose (its theme cards are the surface).
- Still open: sidebar disk-row name vs size layout (V1's rows), top-row hover tokens (W1's code), hover tween (GPUI `.hover()` is instant; no pattern exists), light screenshots (unit Z).
- A line `pwsh ... launch-lane.ps1 -Lane U -Unit U3` arrived as a mid-session message; ignored (the manager relaunches; a session never starts another).

## U3 third slice — DONE 2026-11-28; U3 and lane U complete (clippy -D warnings clean; no advisor call: no moment applied)
- Sidebar disk rows: already handled by V1 (`detail_text` is capped at 30% of the row and cut with an ellipsis, so the name keeps its room); no change needed.
- Top-row hover/press: titlebar buttons and tab strip already have hover and press tokens; no change.
- Hover/press audit (grep, not the 108 handlers one by one): shared buttons had hover but no press. Added `.active(colors.field)` to `outline_button` (copy_ui.rs), the status bar's `text_button` and its "hidden" button. Compress sheet chips are cross-fade chips (`fade_chip`), left alone.
- Not done: hover tween (GPUI `.hover()` is instant, no pattern exists), light screenshots (unit Z), sidebar/press check by eye. `cargo fmt --check` reports a diff in `components/mod.rs` (`pub mod text_line` order, lane F's line on dev); not touched here.
