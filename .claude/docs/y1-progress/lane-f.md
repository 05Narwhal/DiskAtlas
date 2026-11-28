# Lane F progress (fields)

Worktree `.worktrees/y1-f`, branch `y1-f-fields`. To build in it, copy Julian's uncommitted `Cargo.toml` and `Cargo.lock` from the main checkout (they carry the atlas crate versions); never stage them. They are already copied in this worktree and show as modified: leave them out of every commit. To rebase, `git checkout -- Cargo.toml Cargo.lock`, rebase, copy them back (no stash: the stash stack is shared).

F1 is on `dev` (fast-forwarded 2026-11-28).

## F1: items 20, 4, 18 (DONE 2026-11-28)

**Item 18 cause (R item).** In `rename_text.rs` the caret was a `w(HAIRLINE)` flex child between three separately shaped text divs. Each char that crossed the caret moved by the caret's width (certain). The shaping runs losing kerning at their joins is a guess, not traced. Fixed by construction: one shaped line, caret and selection painted as quads (`components/text_line.rs`). The spec's "Changes during build" has the line.

**Built (session 1, committed `cd1f710`)**
- `components/text_line.rs`: `TextLine`, the shared one-line element. Shapes once, quads for selection and caret, clipped by a content mask, scrolls to keep the caret 12 px inside (`scroll_for_caret`, 3 tests), reports `FieldPointer`s (click, drag, click count, shift). Takes the press in the bubble phase only when its hitbox is hovered, then stops propagation.
- `state/rename.rs`: `press` (caret, Shift-extend, word on double-click, all on triple), `drag_to`; `rename_text` builds on `TextLine` with the spec's look (accent tint 10%, 1 px underline, 4 px radius, 2 px caret, selection 30%). Wired into rows, tiles, the path editor, the picker's name field, the compress name and the Properties comment. A press outside a rename commits it.

**Session 2 (this one)**
- In-app checks, isolated profile `X:\disk-atlas-testing\profiles`, `many
ames`, all passed: double-click inside the field selects a word and does not open the file; a drag inside selects text, no file drag or marquee; right-click on the field opens the context menu and the rename survives it; a click outside commits. Long name in a row is clipped to its column and scrolled to the caret; in a tile it stays inside the tile (the `max_size = relative(1.)` worry did not happen); the path field shows the 2 px caret at the end of the path.
- `SearchField` keeps its own element (IME marked text, placeholder, input handler: a move onto `TextLine` would lose those). It now shares the logic instead: `scroll_for_caret` with the 12 px margin, and double-click = word, triple = all via `rename::word_before/word_after`. Its caret was already `CARET_WIDTH`.
- Checks: `cargo clippy -p disk-atlas --all-targets -- -D warnings` clean; focused tests `search_field` 23, `text_line` 3, `rename` 18 pass.

**Not done / notes**
- A long path typed into the path field was not tested: `shot.ps1 type` did not insert text into the field (the `End` key worked). The scroll code is the same `TextLine` path the rename used.
- Screenshots taken by `PrintWindow` (own script, scratchpad), because `shot.ps1 capture` is a screen grab and another lane's Disk Atlas window was on top of mine. With six lanes running, `shot.ps1 click/key/type -ProcId` can land in whichever window is foreground: check each step.
- The search field double/triple click was not driven in-app.
- For lane U: `views/settings.rs` draws its hex-field caret as an in-flow div, now 2 px wide because `CARET_WIDTH` changed. U owns that file; switch it to `rename_text` after F1 lands.

**Advisor calls (2):** 1) approach: lift the search field's element, bubble-phase hitbox, content mask, element state for scroll, tests for margin and click counts; 2) before the first commit: drop the co-author trailer, record F1 as unfinished with the in-app checks.

## F2: item 19, slow-click rename (DONE 2026-11-28)

- `state/slow_click.rs`: pure `SlowClick` (sole-selection clock, token generation) plus `double_click_time()` (Windows `GetDoubleClickTime` clamped 200–2000 ms, 500 ms elsewhere; one `unsafe` block with `// SAFETY:`, no preconditions). 3 tests.
- `views/explorer.rs` `press_row` now takes `window`; a plain single press on the name of the already-sole-selected row, selected for at least the double-click time, spawns a timer; at expiry rename starts only if no press came since and the cursor row is still the only selection. A double-click's second press bumps the generation and opens instead.
- Cancelled by: another press, right press, drag start (both drag paths), a changed name at the position, an active drag at expiry. 5 tests pass, clippy clean.
- Unsafe reviewed by advisor: `crates/app/src/state/slow_click.rs` (`double_click_time`, one block). F2 added it although only T1 expected any.
- Known: in icon view the whole tile counts as "the name" (hand check). Not driven in-app (no UI lock taken): check by eye.
- Advisor calls (1): before commit: drag cancels the timer, right-click cancel, key the clock by name too, unsafe OK.

## F3: items 1, 22, 13, 24 (DONE 2026-11-28, not hand-checked)

- Item 1: `listing.rs` `arrival_focus` (remembered cursor only for the same folder); 1 test. Item 13: handle `occlude()`. Item 24: inset inner line. Item 22: marquee edge 80% accent plus inner light ring. Causes are in the spec's "Changes during build".
- Checks: `cargo clippy -p disk-atlas --all-targets -- -D warnings` clean; `arriving_from` test passes.
- **Not driven in-app (pending Julian's check):** Back selects nothing; hold on the handle >1 s does not open the customizer; handle line clear of the corners; marquee over selected rows. No screenshots taken (no input tool for a held button).
- Advisor calls (1): before commit: write the R lines, add the item 1 test, confirm `occlude` in gpui source (done: `HitboxBehavior::BlockMouse`), named consts for sizes.
