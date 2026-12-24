# Lane S: split the giant files

Runs last and alone, so nothing collides and the Y7 rework starts on readable code. Moving only: no change in behaviour, no new features, no renamed settings or commands.

| Unit | Work | Mark |
|---|---|---|
| S1 | `crates/app/src/views/explorer.rs` (about 7,000 lines): one module per concern, such as actions, list, preview, drag and drop, dialogs. | A |
| S2 | `state/sources.rs` (5,600) and `state/sources/writing.rs` (4,900): by kind of source and by kind of write. | A |
| S3 | `state/listing.rs`, `views/settings.rs`, `components/sidebar.rs`: the same, only where a clear seam exists. | |

**Done when**, for every unit:
- No file made by the split is over about 1,200 lines, tests included, unless the reason is written down.
- `git diff --color-moved` shows moved code plus imports and visibility, nothing else of substance.
- Workspace tests and clippy pass, K7's benchmarks are unchanged, and the test-pipe smoke run passes.
- `architecture.md` shows the new module map.
