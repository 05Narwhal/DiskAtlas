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
