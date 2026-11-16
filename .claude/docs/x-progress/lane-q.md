# Lane Q progress

## Q1 (2026-11-16): Markdown rendered natively. Built, not yet seen in the running window.

Done:
- `pulldown-cmark` 0.13 (MIT, 0.13.6) added to the workspace and the app crate.
- `crates/app/src/preview/markdown.rs`: pure parser to `Doc` (headings, emphasis, strike, inline code, lists, task lists, tables, quotes, code blocks, rules, links). Nesting capped at 16 (deeper is flattened to text), 20 000 blocks, raw HTML kept as inert text. 7 tests, including 200 000-deep quotes.
- `crates/app/src/components/markdown.rs`: `render(id, &Doc, &Colors)` draws it; tokens only.
- `views/preview.rs`: for `.md` / `.markdown` the Preview tab gets a Rendered / Source control (two focus stops in the Tab ring); Rendered is the default; the parse is cached per generation.
- fmt, clippy `-D warnings` and the markdown tests pass.

Left (for a later Q session or the Q2 session's first minutes):
- **No screenshot yet.** `shot.ps1 -Title "Disk Atlas"` also matches the lane terminals titled "[G-E] Disk Atlas", and the largest match wins, so it once captured (and clicked in) lane E's terminal. Use a title that only the app has, or add a `-Pid` option, before the next UI check. Run `cargo run -p disk-atlas`, open a `.md` file, Space: check dark and light.
- Link click and its confirm dialog showing the URL (links are drawn underlined, not followed).
- Images (`![alt](path)` is shown as `[image: alt]`).
- "Remembered": Rendered / Source is kept only while the Quick Look window lives; a persisted setting is E2's Settings table, so Q should ask lane E for a key.
- Spec says "the preview pane in the main window"; the main window's details pane has no text preview, so only the Quick Look panel uses it. `components::markdown::render` is ready for any other host.
- Parsing runs on the UI thread (cached, input is at most 256 KB). Move it into the provider if a measurement says so.

Asks for other lanes: lane E, a persisted setting key for "markdown view: rendered/source" (optional).
