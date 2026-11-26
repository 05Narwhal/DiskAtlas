# X8 lane B progress

## B1 double-click to open: done (2026-11-26)
- Cause and fix: spec "Changes during build". Code: `views/explorer.rs` `open_row`, called from `press_row`.
- Checked: clippy `-D warnings` on `disk-atlas` clean. Not run by hand yet (no screenshot: nothing visible changed). Julian checks double-click on a file in list, icons, results at the end.
- Env note: the committed `Cargo.toml` asks the atlas crates for `0.1`, but they are `26.0.2-a` on disk, so the worktree needs a local, never-staged edit: `sed -i -E 's/(atlas-[a-z0-9-]+ = \{ version = )"0\.1"/\1"26.0.2-a"/' Cargo.toml` (lane A's worktree needs the same).
- No `unsafe` added. Nothing for lane A to review.
- Behaviour choice: in search results a double-click on a file now opens Quick Look (what Enter does); before, it did nothing too (activate_result opened the folder only for folder hits).
