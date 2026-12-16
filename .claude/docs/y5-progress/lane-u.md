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

## U3: column view to Finder's standard (2026-12-15)

Done (two driving rounds of the three; dark and light). `state/column_strip.rs` holds the arithmetic (13 tests): per-column widths with a base that "resize all" sets (Alt or Shift while dragging), the preview column's own width (240 to 420, default 280, handle on its left edge), `fitted_width`, `settle_kind` (a change of place glides, a change of size snaps). `views/explorer/columns.rs`: one `edge_handle` for every column edge and the preview's, drawn after the list (the list took the pointer over it before; a drag never started), a grip at the foot that lights with the pointer, double click fits a column to its widest name (measured at the row's own size, `fit_width_at`) and gives the preview its usual width, widths belong to the column (the window size never stretches them), shrinking the window scrolls the strip to keep the active column and what follows it whole, the path to the active column is drawn grey (`quiet_selection`) and the active column in the accent. `components/details.rs`: the same pane as the side Details pane, laid out as the preview column (large thumbnail that follows the width, centred name, kind and size, the three dates, "More…" with the size, exact bytes and folder behind it, opening and closing with a movement; a click on it does not take the keyboard, so the arrows and Space stay with the columns). The Preview button hides the preview column and keeps the folder columns. Names in a column are cut in the middle (`middle_text::file_name`) so the end (the number, the extension) stays. The storage bar header's title is cut with an ellipsis at the minimum window width (it used GPUI's `truncate`; `middle_text::end_title`, shots `v4-dark.png` dark, `v2-narrow.png` light) and the disk headings show their name whole whenever it fits ("Julian's iPhone", `v5-dark.png`, `v2-narrow.png`). A leftover debug write of the previous session (`dbg.txt` on every mouse move) is removed.

Keyboard in Columns driven: Left goes back a column, Right into the selected folder, Down moves, `s` selects `src` (type-select works; the shot tool's `type` sends no key_char, use `key`). Space opens Quick Look as in the list (not driven in this session after the focus fix; the unit test in `app.rs` covers it).

Shots in `X:\disk-atlas-testing\y5-u\`: round 1 dark `r1-d` (preview column, 1300 px), `r1-e` (900 px: the strip scrolls, columns keep their widths), `r1-o`/`r1-p` (double-click fit), `r1-r` (drag a handle narrower: middle cut), `r1-s`/`r1-t` (preview and More… open); round 2 light `r2-a`; round 3 light `r3-a` (grey path, accent active column, preview column).

Driving notes: shot.ps1 clicks land about 8 px left of what the screenshot shows (the capture includes the invisible window border): aim 8 px left of a handle. Idle CPU is the background indexing of X:, with or without the preview column (about 8 CPU seconds per 5 s either way). The window has a minimum width of about 762 px, so "below 600 px" cannot be reached.

**Open.**
- missing: a disk heading with a name longer than the sidebar (a disk image such as `hfsplus-c4a-harness-fragmented-journaled.img`) is clipped at the sidebar's edge with no ellipsis and loses its size (`X:\disk-atlas-testing\y5-u\v6-dark.png`). Cause found: the heading's name leaf reports "…" to flex's minimum-content probe, so the name frame resolves to 20 px ("hf…", "J…" for "Julian's iPhone"); `middle_text::end_title` answers that probe with the whole width, which fixes every name that fits, but then the heading row is wider than the sidebar and the name frame never shrinks (rows with the same frame do shrink; `w_full` on the heading changes nothing, `min_w_0` + `overflow_hidden` on its top row stops the bleed). Left for the design pass -> U (U4, sidebar design pass: build the heading as the rows are built, one flex row with the padding on it)
- unverified: the legend with more than 3 columns' worth of kinds: the index of the open image was still running when the window was at its minimum, so no legend could be shot there (the width rule is tested, the window cannot go under about 762 px) -> U (final bug pass, Julian)
- unverified: Alt-drag resizing every column (the shot tool cannot hold a modifier during a drag; the code reads Alt or Shift) -> U (final bug pass, Julian)
- unverified: Space for Quick Look after a click in the preview column, by screenshot -> U (final bug pass, Julian)

## U4: sidebar customising (2026-12-16)

Done. The carried heading fix first (`e2f24caa`): a disk image's long name now ends in "…" (`h1-dark.png`, `s15-light.png`); its size drops out, which is the plan's order (name outranks size), and the disk view header still shows it.

**What is new** (`components/sidebar/sections.rs`, the saved form in `state/sidebar_layout.rs`, hostile-text tests there):
- Every section, built-in or the user's, can be closed (click the heading; chevron on hover), renamed, reordered (drag the heading, or Move up/down in its menu), hidden; its menu also has New section and Reset sidebar.
- User sections (up to 16): made from a heading menu, a row's "Move to > New section", or by dropping a dragged row on the "New section" box that shows during a drag. A new one is placed above Pinned with its name field open.
- Rows move between sections by drag or "Move to": pins, cloud places, "More places", recent folders (as a folder shortcut; into Pinned it is pinned) and the drives of This computer. A folder dragged from the list onto a user section becomes a shortcut there.
- Recent folders section, 10 by default, 5 to 30 in Settings (Files and folders). "Pin to sidebar" on its rows.
- Disks and disk images stay in their sections (Julian, e12161534332e2: "Keep disks fixed").
- Nearby is a section like the others (lane H: the special case after the others is gone; `nearby_rows` gives its rows).
- New keys `sidebar.user`, `sidebar.titles`, `sidebar.collapsed`, `sidebar.moved`, `sidebar.recent_count`; all but closing are undo steps, and Reset clears them.

Screenshots, pid-targeted, scratch profile (`X:\disk-atlas-testing\y5-u\`): dark `s2` (closed sections, Recent folders), `s4`/`s5` (row menu), `s12`/`s13` (new section, renamed), `s14` (pin dragged in), `s26` (Nearby and Recent moved to the top); light `s15`, `s16` (heading menu), `s17` (customize mode), `s18` (drive dragged in), `s21` (the setting), `s25` (after Reset), `s23` (Space opens Quick Look after a click in the preview column, the U3 item).

Gates: fmt, clippy -D warnings (disk-atlas, all targets); the app's tests: 1549 pass, 4 fail in code U did not change (see Open).

**Open.**
- missing: two tests of `state/menus.rs` fail on `dev` since H3 (`a_host_file_has_the_action_row_opens_with_and_never_names_a_file_manager`, `several_rows_have_no_open_and_plural_copy_labels`): their expected lists lack "Send with Hop…" -> Z (gates)
- missing: two tests of `state/sources/rebuild.rs` fail (`the_view_after_apply_covers_the_whole_new_file`, `changes_made_through_the_explorers_writer_are_in_the_rebuilt_image`) with `VerifyFailed { "0 bytes were written, 300000 read back" }`: the read-back check of A2 (verify after write) makes Apply of a rebuilt image fail; nothing is lost, but the change is refused -> A (A6 has the rebuild read-back)
- unverified: the drag feedback in flight (the gap, the section tint, the "New section" box, dropping on the box, dragging a heading) and dropping a folder from the list on a section: the shot tool cannot capture or hold a drag -> Julian
- unverified: keyboard use of the headings (Tab to one, Enter to close) -> Julian
- unverified: the legend with more than 3 columns' worth of kinds (from U3) -> Julian
- unverified: Alt-drag resizing every column (from U3; the shot tool cannot hold a modifier) -> Julian
