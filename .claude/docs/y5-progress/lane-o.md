# Lane O (Y6 lane B in Y5's run), branch `y6-b-bugs`, worktree `.worktrees/y5-o`

## BG1 (row B1 of `.claude/docs/y6/lane-b.md`): DONE 2026-12-24

Branch `y6-b-bugs`, worktree `.worktrees/y5-o`. Gates: fmt, clippy (app, all targets and features) clean;
`cargo test -p disk-atlas --features test-driver` 1643 passed, 28 ignored (before the last test-only
commit; the 78 keymap tests pass with it).

**Causes.** (a) no shared key handler for text fields, and Quick Look's panel keys took typed letters.
(b) the hit-test canvas sat below its row (fixed with `top_0().left_0()`), and a text line (19 to 21 px)
was taller than its row (18 px Quick Look, 15 px side pane), so the top pixels of a line picked the one
above. (c) the side pane listened for copy and select all, but no key was bound there (new context
`DetailsText`).

**Checked in a cloaked instance.** Side pane: double click, drag, Ctrl+C, Ctrl+A. Quick Look: the line
under the pointer at 100, 125 and 150 %, also scrolled by part of a row; long lines are cut, not wrapped,
in both views. Dark and light screenshots.

**Text fields, copy / cut / paste / select all.**
- Driven live: rename, main search, path, command palette, settings search, log find, byte view Find and
  Go to, Properties comment, compress name and password (paste works; copy and cut leave the clipboard
  alone), side pane (copy, select all), Quick Look (copy). Byte view Find also takes `space k m i p s 0 - = + . ,`.
- Keymap test only (`every_field_keeps_the_clipboard_keys`, contexts not driven): permissions account,
  sidebar rename, settings label / hex / hop / EFS, PDF Find and password, archive password, unlock sheet.
  The picker's field has no context of its own and was neither driven nor listed in the test.
- The bar above the list (Julian, `e12241105376cd`): the Select-by-pattern bar is now a text field
  (`NameSelect` context; copy, cut, paste, select all driven live). The Filter bar stays as it was:
  Ctrl+A/C/X/V act on the files (also checked live).

**Test pipe notes.** A drag cannot be sent: the hidden window gets a buttonless move right after the press
(drag mapping was checked with a temporary build that ignored it). Changing `dpi` back mid-run skews later
clicks: use a fresh instance. The pipe's `properties` command showed the volume with a file selected;
Alt+Enter shows the file, so this is the pipe, not the app. A test script that owns the clipboard stalls the app's copy for 5 s.
Drive script: `X:\disk-atlas-testing\profiles\y5-o-drive.ps1`. `Cargo.lock` has one uncommitted `md-5`
line from the sibling repo, not from BG1.

**Flaky test seen (not from BG1, file untouched here).** `state::sources::tests::a_volume_of_an_unfinished_format_read_through_windows_takes_the_hosts_format_name` failed in one full run of three: tests calling `swapped_to_windows("Data", one mount)` share one temp folder, and each removes it when done (`sources.rs:5625`). The other two full runs: 1642 passed, 28 ignored.

**Merged into `dev` 2026-12-24** (rebased, fast-forward). Conflicts with lane K in the test pipe were kept both ways;
its `password` request now types into the archive and unlock fields, which are `RenameEdit` since this unit.
Gates on the merged code: clippy (app) clean, 1652 app tests passed, 29 ignored.

**Open.**
- missing: a real mouse drag in Quick Look and in the side preview (the pipe cannot send one) -> Julian's check list
- missing: live clipboard check of the permissions account, sidebar rename, settings label / hex / hop / EFS, PDF Find and password, archive password and unlock sheet (keymap test only) -> tester lane T
- missing: clipboard check of the file picker field (neither driven nor in the keymap test) -> tester lane T
- missing: the flaky `state::sources` test above (shared temp folder, not from BG1) -> manager
