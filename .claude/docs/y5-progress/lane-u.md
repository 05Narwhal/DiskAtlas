# Lane U progress

## U1: sidebar truncation priorities (2026-12-15)

Done. `state/row_priority.rs` ranks the texts of a sidebar row: name (last to give way), fact (size or format), note (drive letter, physical disk's name; first to go). Rows are flex rows; the ranks are shrink factors 1e-6 / 1e-3 / 1, so the lower rank takes the whole shortfall until it is gone. `name_least`/`NAME_MIN` and the old "fact beats name, name cut to 20 px" rule (the cause of "L…") are removed; the name now keeps its room down to `NAME_FLOOR`. The disk heading's drive letter and size are two items now ("C:" then "3.7 TB", no dot) so they rank separately. `distribute()` (tests only) states the rule; 4 tests pass. Gates: fmt, clippy -D warnings (disk-atlas, all targets) clean.

Screenshots (dark, scratch profile, pid-targeted, `X:\disk-atlas-testing\y5-u\u1-a.png`, `u1-w165.png`): at default width "Local Disk (C:)" whole with "Lexar SSD NM…" cut; at 165 px the note shrinks to "Lex…", then is gone for "Server & Data (X:)"; disk names keep their text.

### Open
- Not verified by screenshot: **light theme**, and the partition-expand case itself (the two Lexar disks need the disk helper, so they show as unreadable whole-disk rows; no volumes to expand). Please check both in the final bug pass.
- "This computer" rows carry no size today (format or the disk's name only); the order is applied to what exists. Adding a volume size there would be a small follow-up if wanted.
- Rank is flex-factor based, so a note may lose a pixel or so to the name before it is fully gone; the tests check the rule, not GPUI's flex.
