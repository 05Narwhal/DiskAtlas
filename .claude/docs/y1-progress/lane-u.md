# Lane U progress

## U1 (items 23, 16, 25 settings) — DONE 2026-11-28 (check, 95 focused tests, clippy -D warnings, fmt clean; dark screenshot of Storage and cache taken; no advisor calls: none of its moments applied beyond the trace, which was one grep)

Done:
- Item 23 cause: `format::size` hardcoded 1024 and `Settings::size_unit_base` had no caller. Fix: `format::set_unit_base` (atomic), fed at startup (`main.rs`) and on every settings change (`Settings::update`); `size_with_base` is the pure formatter (tested). Known gap: the toolbar Size-menu thresholds (`toolbar.rs` MB/GB) stay binary.
- Audit: removed settings nothing read: finder_views, details_pane, folders_first, permission_notice, save_search_indexes, ql_remember_bounds, conflicts, log_level, keep_forks_on_copy, copy_system_items. (keep_forks/copy_system_items belong to lane T's transfers if wanted back.)
- Pages: General, Appearance, Files and folders (Browsing + folder sizes + copying), Quick Look, Keyboard, Disks and writing, Storage and cache (old Advanced), About.
- Item 16: `state/storage.rs` (measure and clear thumbnails, staged copies, saved indexes, logs), "Kept on disk" group with per-kind Clear and Clear all (inline confirm; T's modal not landed yet).

Build note: worktree needs Julian's uncommitted Cargo.toml/Cargo.lock copied in; never staged.

Left for U2/U3: accent picker; polish pass; swap the inline Clear-all confirm for T's modal once it lands; light screenshots in unit Z.
