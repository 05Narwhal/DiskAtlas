# X4 lane L progress

Worktree `.worktrees/x4-l`, branch `x4-l-chrome` (created from `dev` in L1). Debug builds share the main checkout's target dir: `CARGO_TARGET_DIR=<main>/target`. Screenshots under test used a scratch `APPDATA`/`LOCALAPPDATA` (not Julian's settings) and a copy of the exe, so `cargo build` is never blocked by a running instance.

## L1 (2026-11-21): done; checks run at the end of the session (see hand-off)

Done (spec 2.1):
- **Item 25 *R* (ellipsis).** Cause in the spec's "Changes during build". Reproduced first at a 760 px window (cells of 16 px showing "5", "1", "Fo"). Now: `state/columns.rs` has a `Room` (what the row leaves the three or four resizable columns, published by the explorer from a probe on the header row) and `widths()` returns widths squeezed into it, so a cell is never narrower than the width its text is cut to. The Name cell cuts itself (`file_row.rs::cut_point`, highlights clipped to the cut) to the measured name room. Dates and sizes drop to a short form first: "25 Apr 2026, 14:03" → "25 Apr 2026" → "25 Apr 26" → cut; "881 bytes" → "881 B" (`format::shorter_dates`, `shorter_size`). Checked on screen at 1000, 886 and ~900 px with the pane at 300 and 346 px: Name, Modified, Size and Kind all end in "…" or switch to the short form.
- **Item 23 (column drag limit).** `columns::follow` clamps the dragged width to what the other columns leave of the room (`widest`), min 48 px as before; the Name column absorbs the rest and nothing is pushed off the edge. Not dragged on screen (the divider drag was not exercised; the clamp is covered by a unit test of `fitted` only).
- **Item 6 (settings rows).** `views/settings.rs::render_row`: the row wraps (`flex_wrap`), the label block has `LABEL_MIN_WIDTH` 180 px as basis and minimum, so a segmented control drops under its label instead of squeezing it letter by letter. Checked at the window's minimum width on General, Appearance, Disks and Keyboard (Keyboard rows are another component and were fine).
- **Item 13 (resizable preview pane).** New `components/pane_resize.rs`: handle on the pane's left edge, min 240 px, max half the window, double click resets to 300, saved as `details.width` (hidden Advanced key), live width in a global until the button goes up. Checked on screen: dragged both ways (clamped at half the window), the saved width applied after a restart.

Left / notes:
- **Settings descriptions still clip sideways** in rows beside a control (Appearance › Theme, Motion: "…chosen belov", "…a quick fac"). The same text clipped before this unit (checked with the pre-change build), so it is not a regression of L1. It is the `line_clamp(2)` description wrapping a few px wider than its box, probably GPUI's measure-once text layout again. Not fixed; needs its own cut (own cut-to-width like `cut_point`, two lines).
- Header labels ("Modified") are plain `div`s and clip without "…" in a very narrow column.
- When the list pane is narrower than Name min + the three columns' minimum (about 330 px of list), the columns share what is left equally and fall below 48 px; each shows "…" only. No column hiding was built.
- Light theme not screenshotted (the scratch profile is dark; theme switching needs Julian's settings or a seeded file). Do it at the end-of-lane pass.
- 150 % scaling not checked.
- No `unsafe` in this unit; nothing to ask lane S.

Julian's items addressed (spec numbering): 25, 23, 6, 13.

Next: L2.
