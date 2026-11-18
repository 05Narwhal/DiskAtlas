# Lane P progress (X2 preview and search)

Branch `lane-p-preview`, worktree `.worktrees/lane-p`.

## P1 done (2026-11-18)
- `preview/highlight.rs`: syntect (parsing + pure-Rust regex) with two-face syntaxes; scopes map to 8 `Token`s; caps 5 MB file / 10,000-byte line; cancel checked per line; 5 tests incl. hostile input.
- `TextPreview::with_highlights` keeps row-relative spans (counted in the cache cost, dropped with the preview). `TextProvider::load` highlights on the background executor.
- `Colors::syntax` (8 tokens, day and night, contrast >= 4.5 on sheet and well, tested). L1 carries them into the theme `[syntax]` table.
- Quick Look text rows and the pane's peek well draw coloured runs (`components::details::code_line`).
- Quick Look: one cluster (pin, full screen, close) from `AuxFrame` (`AuxOptions::full_screen`); the panel header's own maximize and close are gone (keyboard: F11, Esc, Ctrl+W unchanged). Removed the `the_close_button_closes` test with the button.
- Checks: fmt, clippy -D warnings, `cargo test --workspace` pass; dark screenshot of Quick Look checked. Light not screenshotted (P1 is not a checkpoint).

## Left / notes
- Deviation: whole text (<= 256 KB, `MAX_TEXT_BYTES`) is highlighted in one go on load, not first-screen-then-chunks; the 5 MB cap never binds today. Revisit if a time budget is missed.
- Asks for lane L: move `Colors::syntax` into theme files (L1); Quick Look cluster uses `window_control` as is.
- No `unsafe`, no asks for lane S.
- dev fast-forward: not done (P1 is not a checkpoint).

## Hand-check for Julian
- Open a .rs, .toml, .ts, Dockerfile and a shell script without extension in Quick Look and the pane: colours sensible in light and dark.
- Quick Look title bar shows only pin, full screen, close; no native maximize/close pair anywhere.
