# Lane O (Y6 lane B in Y5's run), branch `y6-b-bugs`, worktree `.worktrees/y5-o`

## BG1 (row B1 of `.claude/docs/y6/lane-b.md`): IN PROGRESS, stopped for an account switch 2026-12-24

The worktree and branch exist; do not add them again. The code is committed as WIP and **has never
been compiled** (the first `cargo check -p disk-atlas --all-targets` was cold and was stopped).

### Done (unverified)
- `state/rename.rs`: `RenameEdit::key` is the one key handler (select all, copy, cut, paste, caret,
  delete, typing), with `Rules { limit, accept, secret }`, `ANY_LENGTH`, `FieldKey`, `at_end`,
  `clear`, `take`, `insert_within`, `Default`; three unit tests. A secret field never copies.
- `components/rename_text.rs`: `field_key` (with the clipboard) and `field_line` (a `TextLine` with
  selection and mouse; dots for secrets).
- Every field calls it: rename, compress name and password, path, picker, sidebar rename,
  permissions account, properties comment, settings search / label / hex / hop / efs, log find,
  palette, byte view Find and Go to, PDF Find and password, archive password, unlock sheet
  (recovery key: select all then replace, no caret).
- `keymap.rs`: `leave_to_field` binds `gpui::NoAction` in the field contexts; the old `Ignore`,
  `unlock::{Space,Backspace,Paste}` and `bytes::FindPaste` actions are gone.
- (b) cause found and fixed: in `components/selectable_text.rs` the hit-test canvases had no
  `top_0().left_0()`, so each row's recorded bounds sat one line below it.

### Next
1. `cargo check -p disk-atlas --all-targets` in the worktree (run it in the background: the cold
   build takes more than 10 minutes). Expect **missing `use` lines** in nearly every touched file
   (`field_key`, `field_line`, `TextLine`, `RenameEdit`, `Rules`, `Limit`, `FieldKey`,
   `ANY_LENGTH`): none were added. Also unused imports (`ClipboardItem`, `px`, `SharedString`,
   `actions`, `unlock`, `ink`) and constants. `render_find` / `render_go_to` in `views/bytes.rs`
   pass `focused = true` to `field_line`, so their caret shows without focus.
2. Fix tests that used the removed actions or `String` fields.
3. Add a keymap test: in contexts `QuickLook > BytesFind` / `PdfInput`, `k`, `0`, `space`,
   `ctrl-c` match no binding.
4. (c) side preview text not selectable: `components/details.rs` already has `TextSelect` with a
   `surface` (about line 640). Test it in the running app after the canvas fix before looking
   further.
5. `settings/efs.rs` still draws its own dots and a bar cursor (`dots()`, about line 82): a select
   all is not visible there. Use `field_line` with `secret = true`, or highlight.
6. Run the app on a scratch profile (`X:\disk-atlas-testing\profiles\y5-o`,
   `DISK_ATLAS_INSTANCE=y5-o`): copy, cut, paste, select all in every field; Quick Look selection at
   100, 125 and 150 % scaling with scrolling and wrapped lines; screenshots dark and light. List the
   fields here.
7. Confirm in the app the bug found on the way (read from the code): in Quick Look's Find, password
   and Go to fields the panel takes `space k m i p s 0 - = + . ,`. Fixed by step "keymap.rs" above.
8. Gates: `cargo fmt --all --check`, clippy `-D warnings` for `disk-atlas`, `graphify update .`.

Not covered on purpose: the list's name bar (type-ahead), where Ctrl+C keeps copying the files.

## Open
missing: BG1 is not compiled, tested or looked at; steps 1 to 8 above -> BG1
