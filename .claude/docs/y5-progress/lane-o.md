# Lane O (Y6 lane B in Y5's run), branch `y6-b-bugs`, worktree `.worktrees/y5-o`

## BG1 (row B1 of `.claude/docs/y6/lane-b.md`): IN PROGRESS, stopped for an account switch 2026-12-24 (second time)

The worktree and branch exist; do not add them again.

### Done
- Code from the first session now **compiles**, with no warnings; `cargo test -p disk-atlas
  --features test-driver`: **1641 passed, 0 failed** (run before the last `test_pipe.rs` edit).
  - One key handler for every field: `RenameEdit::key` (`state/rename.rs`), `field_key` /
    `field_line` (`components/rename_text.rs`); secret fields never copy.
  - `keymap.rs`: field contexts bind `NoAction`, so Quick Look's panel keys no longer eat typing;
    new test `keymap::tests::fields_in_quick_look_keep_their_keys` passes.
  - (b) hit-test canvases in `selectable_text.rs` got `top_0().left_0()`.
  - Byte view Find / Go to show a caret only when focused.
  - `settings/efs.rs`: the password uses `field_line` with `secret = true` (selection shows).
- New debug-only test-pipe requests `key`, `mouse`, `dpi` (`platform/test_pipe.rs`,
  `docs/test-pipe.md`), for checking fields and 100/125/150 % scaling in a cloaked instance.
- Main search box (`components/search_field.rs`) has its own IME handler with select all, copy,
  cut and paste already.

### Next
1. `cargo build -j 4 -p disk-atlas --features test-driver --bin disk-atlas`. The last code commit
   (`9e1a3624`, `mouse` / `dpi` sends moved into `cx.spawn`) **builds**, but a sent click has not yet
   been seen to arrive (`cx.defer` ran them while GPUI held the app borrowed, so they did nothing;
   keys work by another path). Check first: click another row, read `state`.
2. Drive script: `X:\disk-atlas-testing\profiles\y5-o-drive.ps1` (dot-source; `Start-Bg1`,
   `Stop-Bg1`, `k`, `cmd`, `m`, `shot`). Scratch files are in `...\profiles\y5-o\files`
   (`note.txt`, `long.txt` with wrapped lines, `sub`). The window shot is offset from client
   points by 8 px in x, 0 in y; side preview text lines are at y 203 / 218 / 233, x from 906.
   **Save Julian's clipboard before any Ctrl+C / Ctrl+V test and put it back after.**
3. (c) side preview selection: drag there, `k 'secondary-c'`, read the clipboard. Note that Ctrl+C
   goes to the file list while it has the focus, and the details pane may not take focus on a
   press; if the highlight shows but Ctrl+C does not copy the text, that is (c).
4. Check copy / cut / paste / select all in every field and list the fields here: rename, search,
   path, compress name and password, picker, sidebar rename, permissions account, properties
   comment, settings search / label / hex / hop / efs, log find, palette, byte view Find and Go to,
   PDF Find and password, archive password, unlock sheet.
5. Quick Look selection at 100, 125, 150 % (`dpi` request), scrolled and wrapped; screenshots dark
   and light. Confirm typing `space k m i p s 0 - = + . ,` in Quick Look's fields.
6. Gates: `cargo fmt --all --check`, `cargo clippy -p disk-atlas --all-targets --all-features -- -D
   warnings`, tests again, `graphify update .`.

Memory was short on 2026-12-24 (two background builds were reaped): use `-j 4`, one build at a time.
`Cargo.lock` shows one added line (`md-5` under an atlas crate) from the sibling repo, not from BG1:
not committed.

Not covered on purpose: the list's name bar (type-ahead), where Ctrl+C keeps copying the files.

## Open
missing: (b) and (c) not checked in the running app; per-field clipboard checks and list; screenshots; clippy -> BG1
