# X9 lane B progress

## Setup notes
- Worktree `.worktrees/x9-b`, branch `x9-b-list`. The atlas crates on disk are at `26.0.2-a`, but the committed `Cargo.toml` asks for `version = "0.1"` with paths, so the worktree's `Cargo.toml` has `version = "26.0.2-a"` on those lines. **Local only, never staged.**
- Unsafe asks: none.

## B1: the rename field (items 3, 4, 5, 21)
- Item 4 cause: GPUI gives Space no `key_char` on Windows, so the field's `key_down` dropped it. `state/rename::typed(keystroke)` reads the named key as " "; used by the rename field, path field, picker name, compress name.
- Item 5: word helper `word_before` / `word_after` in `state/rename.rs` (stops: whitespace and ASCII punctuation, so `.`, `-`, `_`), `RenameEdit::word_left/right/delete_word_back/forward`, six `Edit*Word*` actions bound in `Renaming` context (Ctrl and Alt variants, so Alt+Left/Right are not Back there; Cmd+Left/Right = Home/End on macOS), `rename_text::word_actions` registers them (compress name, Properties comment); explorer has its own listeners; path field and picker handle Ctrl/Alt in `key_down`.
  - Not done: the search field (own `search_field` actions) and Settings text fields. Unicode segmentation crate not added; alphanumeric runs are used.
- Item 3: `FileRow`/`IconTile::on_rename_outside` (`on_mouse_down_out` on the name field) cancels via `Explorer::cancel_rename`.
- Item 21: `rename_text(edit, colors, reduced)` has no box: text on the row background, 2 px accent (`mark`) line that grows in from the left with `QUICK`.
- Checks: `cargo test -p disk-atlas rename` 13 pass (word helper, word edits); clippy `-D warnings` clean.
- **Not done: the dark screenshot of the new field and a by-eye check of click-outside and Space.** The window was not driven in this session (Julian's PC). Do it in B7a's session or unit F.
- B7a not started.
