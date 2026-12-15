# Lane U progress

## U1: sidebar truncation priorities (2026-12-15)

Done. `state/row_priority.rs` ranks the texts of a sidebar row: name (last to give way), fact (size or format), note (drive letter, physical disk's name; first to go). Rows are flex rows; the ranks are shrink factors 1e-6 / 1e-3 / 1, so the lower rank takes the whole shortfall until it is gone. `name_least`/`NAME_MIN` and the old "fact beats name, name cut to 20 px" rule (the cause of "L…") are removed; the name now keeps its room down to `NAME_FLOOR`. The disk heading's drive letter and size are two items now ("C:" then "3.7 TB", no dot) so they rank separately. `distribute()` (tests only) states the rule; 4 tests pass. Gates: fmt, clippy -D warnings (disk-atlas, all targets) clean.

Screenshots (dark, scratch profile, pid-targeted, `X:\disk-atlas-testing\y5-u\u1-a.png`, `u1-w165.png`): at default width "Local Disk (C:)" whole with "Lexar SSD NM…" cut; at 165 px the note shrinks to "Lex…", then is gone for "Server & Data (X:)"; disk names keep their text.

**Verified in the follow-up (screenshots in `X:\disk-atlas-testing\y5-u\`):** light theme (`u1-light.png`, `u1-img.png`: sidebar rows and a disk-image heading in light) and the partition-expand case (`u1-img.png`: the opened image `hfsplus-c4b-map.img` is a heading with its partition open at a 165 px sidebar; the name stays whole, the size gives way, no "L…").

**Open.**
- missing: a size on "This computer" rows (they show only the format or the disk's name today; a size needs a statvfs-style call off the UI thread, which is a feature beyond U1, so U1 applied the order to what exists) -> U (a follow-up unit, Julian decides whether he wants it)
- unverified: that a note loses nothing to the name before it is fully gone (rank is flex-factor based; tests check the rule, screenshots at two widths looked right) -> U (final bug pass, Julian)
