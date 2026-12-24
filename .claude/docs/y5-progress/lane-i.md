# Lane I: overnight bug hunt in the app

Added while the plan ran; the plan has no section for it. Branch `y5-i-ui`.

## I1 (2026-12-24)

**Done**
- **Windows, data loss: a name ending in a dot or a space was read as its neighbour.** With `twin.txt.` beside
  `twin.txt`, Move to Trash on the first removed the second, and Duplicate copied the second (reproduced on
  scratch files through the test pipe). Win32 drops the dot from an ordinary path. `fs::native::exact_path`
  gives such a path its `\\?\` form and is used wherever a path is built from a name read off disk (listing,
  sources, `NativeFs`, the scan, copy, move and merge walkers, compress, device upload, drops from other
  programs). The Recycle Bin refuses such a path before anything moves (the `trash` crate strips `\\?\`);
  its sentence is the existing "A name cannot end with a dot or a space." Manager: "Fix it in lane I"
  (e1224024500ee8). Named in the CHANGELOG; nothing published.
- **A tab lost its search** when left and come back to: `restore_tab` started the search before the folder
  change was heard, and the change ended it.
- **A CSV cell holding a line break** drew over the rows around it.
- **The command bar ran past its width** with many buttons (an image selected beside the Preview pane): the
  "more" button was only reserved for when something was hidden, and the gaps were not counted.

**Looked at, no fault found** (debug build, cloaked, scratch settings, dark and light): list, icons and columns
on about 60 files (hostile and junk ones included), Quick Look and the details pane on each, filter and
pattern bars, space map, search with odd words, ten tabs, Properties, Settings, log, command palette, New
window (the earlier hang did not come back).

**Open.**
- missing: an SVG's type line says the size it was drawn at (2,048 x 1,365 for a 300 x 200 file) -> Z
- unverified: "Open in app", "Show in folder" and drag out of a `\\?\` path (the shell may refuse it; it no
  longer reaches the neighbour) -> Z
- unverified: trailing-dot names on a network share, and on a volume written by Disk Atlas itself -> Z
- unverified: the storage page (no command opens it through the pipe), hover, drag and drop, IME -> Z
- unverified: the HTML preview's rendered page is a separate popup that a window shot cannot see -> Z

NEXT: none (LANE-DONE)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
