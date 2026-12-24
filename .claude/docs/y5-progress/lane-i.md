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
- **The type line in Quick Look gave the drawn size, not the file's** (an SVG of 300 x 200 read 2,048 x 1,365; a
  picture past 4,096 px read the scaled size). Where the size is not known (a HEIF that fills the view edge) the
  line leaves it out. SVG shot again, dark and light; 169 `preview::` tests and clippy `-D warnings` for the app.

**Checks** (on the rebased tip, after `Y5 E1` changed the same move code): fmt clean; clippy `-D warnings` clean
for the app and the engine (all targets and features); 71 app tests (`ops::`, `two_windows`, `table_view`,
`command_bar`, `state::tabs`); before the rebase 102 including `state::listing`, and the engine's `fs::native`
(30). The tab test was seen to fail without its fix. The twins, the command bar and the CSV cell were driven and
shot again through the pipe (dark and light). The whole workspace test run was not made (low memory).

- note: a window test that starts a search must set `Sources::no_scans`, or it indexes the whole drive (13 min).
- note: the first twin run moved a scratch `twin.txt` into the Recycle Bin of `X:`; nothing was emptied.

- note: **my mistake in the clean-up:** a filter meant for this lane's `%TEMP%\disk-atlas-test-I*` screenshot
  folders also matched, and deleted, `%TEMP%\disk-atlas-test-imgdebug-11232d12`, another instance's. It held
  test screenshots (the pipe writes nothing else there); its owner has to take them again if still wanted.

**Looked at, no fault found** (debug build, cloaked, scratch settings, dark and light): list, icons and columns
on about 60 files (hostile and junk ones included), Quick Look and the details pane on each, filter and
pattern bars, space map, search with odd words, ten tabs, Properties, Settings, log, command palette, New
window (the earlier hang did not come back).

**Open.**
- unverified: in a narrow window Preview goes into "..." with the other rightmost buttons (before, it was drawn cut off); whether it should stay on the bar is a design choice -> hand-check
- unverified: "Open in app", "Show in folder" and drag out of a `\\?\` path (the shell may refuse it; it no longer reaches the neighbour) -> hand-check
- unverified: trailing-dot names on a network share, and on a volume written by Disk Atlas itself -> Z
- unverified: the storage page (no command opens it through the pipe), hover, drag and drop, IME -> hand-check
- unverified: the HTML preview's rendered page is a separate popup that a window shot cannot see -> hand-check
- unverified: a HEIF over 4,096 px now shows no pixel size (not driven: no large HEIF sample) -> Z

NEXT: none (LANE-DONE)
MODEL: sonnet   ADVISOR: opus   EFFORT: medium
