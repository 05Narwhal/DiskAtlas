# Lane U progress

## U1: sidebar truncation priorities (2026-12-15)

Done. `state/row_priority.rs` ranks the texts of a sidebar row: name (last to give way), fact (size or format), note (drive letter, physical disk's name; first to go). Rows are flex rows; the ranks are shrink factors 1e-6 / 1e-3 / 1, so the lower rank takes the whole shortfall until it is gone. `name_least`/`NAME_MIN` and the old "fact beats name, name cut to 20 px" rule (the cause of "L…") are removed; the name now keeps its room down to `NAME_FLOOR`. The disk heading's drive letter and size are two items now ("C:" then "3.7 TB", no dot) so they rank separately. `distribute()` (tests only) states the rule; 4 tests pass. Gates: fmt, clippy -D warnings (disk-atlas, all targets) clean.

Screenshots (dark, scratch profile, pid-targeted, `X:\disk-atlas-testing\y5-u\u1-a.png`, `u1-w165.png`): at default width "Local Disk (C:)" whole with "Lexar SSD NM…" cut; at 165 px the note shrinks to "Lex…", then is gone for "Server & Data (X:)"; disk names keep their text.

**Verified in the follow-up (screenshots in `X:\disk-atlas-testing\y5-u\`):** light theme (`u1-light.png`, `u1-img.png`: sidebar rows and a disk-image heading in light) and the partition-expand case (`u1-img.png`: the opened image `hfsplus-c4b-map.img` is a heading with its partition open at a 165 px sidebar; the name stays whole, the size gives way, no "L…").

**Open.**
- missing: a size on "This computer" rows (they show only the format or the disk's name today; a size needs a statvfs-style call off the UI thread, which is a feature beyond U1, so U1 applied the order to what exists) -> U (a follow-up unit, Julian decides whether he wants it)
- unverified: that a note loses nothing to the name before it is fully gone (rank is flex-factor based; tests check the rule, screenshots at two widths looked right) -> U (final bug pass, Julian)

## U2: storage bar legend (2026-12-15)

Done. Opened, the bar lists every kind of the current partition under the labels: swatch, name, size, share of the partition (`legend_list` in `components/storage_bar.rs`, columns by width, 1 to 3, a column about 260 px; the numbers come from the existing `legend()` fold, so they add up to the used space). Hovering a legend row highlights it and dims the other rows and bar segments; hovering a bar segment does the same to its row (both set `self.hover`); a row has the tooltip, click (search that kind) and right-click menu the old chips had; the keyboard stops are unchanged. The "18 % of Local Disk" share is gone from the selection line ("1 selected · 63.4 GB" stays). Row sizes are in `theme::metrics` (`STORAGE_LEGEND_*`). Test: `the_legend_keeps_every_kind_in_any_width`. Gates: fmt, clippy -D warnings (disk-atlas, all targets), 3 legend tests pass.

Also finished the U1 carry-over: "This computer" rows show the drive's size (`fs.info().total_bytes` once per drive on the background executor, `Sidebar::ask_host_sizes`), the order name, size, physical disk's name holds; and `MiddleText` re-cuts its line to the width it was finally given (a name stuck at "J…" with room to spare).

Screenshots, pid-targeted, own scratch instance `y5-u2` (`X:\disk-atlas-testing\y5-u\`): dark `u2-t.png` (image volume, two kinds), `u2-y.png`, hover `u2-z.png` (row lit, the other dimmed, tooltip "Other: 7.8 MB, 3 % of the disk, 86 % of what is used"); light with seven kinds `u2-l2.png`. A note loses nothing to the name before it is gone: seen in `u2-l1.png`/`u2-l2.png` ("Local Disk (C:)" whole, "Lexar…" cut, "2.8 TB" kept).

Driving note: a second launch with the same `DISK_ATLAS_INSTANCE` hands over to the running window (another lane's, at one point), so use a tag of your own and check the pid.

**Open.**
- missing: a disk-image heading in "Disk images" shows its name cut ("hf…") while its size ("256.0 MB") stays whole, against the name-first rule (`u2-y.png`); the heading row needs the same rank treatment as the Disks rows -> U (U4, sidebar design pass)
- unverified: the legend with more than 3 columns' worth of kinds or below 600 px window width (columns drop to 1 by the width rule; the test checks the rule, no screenshot at a narrow window) -> U (final bug pass, Julian)
