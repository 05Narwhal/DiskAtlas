# Lane T progress (Y1)

Worktree `.worktrees/y1-t`, branch `y1-t-transfers` (made from `dev` on 2026-11-28).

## T1 (item 2), session 1: reading only, no code yet

Advisor call 1 (moment 1, after the reading): the plan below. T1 will take more than one session; hand off as "T1 (cont.)".

### What the reading found

- **Paste inside Disk Atlas into a host folder is already direct**: `file_clipboard::plan` gives `Plan::Rows` for `Held::Volume` into `Target::Host`, which queues `Work::Copy` (`copy_out` from the `Selection` straight to the destination). Confirm `views/explorer.rs` reaches `Transfers::enqueue`, not `enqueue_stage`. Don't rebuild it.
- **The in-app gap is drag and drop.** `platform/shell.rs:463-474` starts `Staging::start` (a `copy_out` into `%LOCALAPPDATA%\DiskAtlas\drag\<stamp>`) as soon as a drag of rows with no host path leaves the window. A drop into another Disk Atlas window then takes the staged CF_HDROP (`platform/drop_data.rs` ~360-470, the "drop onto one of our own" handover). Fix: when the drop lands in one of our windows while an in-process row drag is live, enqueue `Work::Copy` from that drag's `Selection` and `Staging::discard()`.
- **Paste into a writable HFS volume**: `file_clipboard::Target` has no writable-volume variant (Host, Phone, ReadOnly, Nowhere). Check how a writable HFS folder maps today. If it needs new writer plumbing, record it under "Left" and don't grow T1.
- **The label**: `state/transfers.rs:817` builds `"another app"` for `Work::Stage`; it becomes `"Preparing copy"`. Grep "copying" in case the phrase is built elsewhere.
- **Stage today**: `state/drag_stage.rs` (`Staging`, `new_folder`, `sweep`), the clipboard's `LateFiles` data object (`platform/clipboard.rs` ~766-936, non-agile STA on the clipboard thread, renders CF_HDROP late through `Render` -> `StageAsk` -> `Transfers::enqueue_stage`), and the drag's `Handover` (`drop_data.rs`, `shell.rs::drag_out_staged` ~1664).
- **Engine API for the stream**: `fs.metadata(node)`, `fs.read_dir(node)` (`next_batch` into a `DirBatch`), `fs.open(node, Stream::Data) -> Box<dyn BlockSource>` with `len()` and `read_bulk(offset, buf)`; skip rules and `sanitize` in `crates/lib/src/extract/` (`left_out`, `Skip`, `MAX_DEPTH`, `HostRules`).

### Checks before building the IStream (the design can fail here: stop-and-ask if so)

1. **Which format Explorer picks.** Minimal object with FILEGROUPDESCRIPTORW + FILECONTENTS plus the existing late CF_HDROP, log line when CF_HDROP is rendered, paste into Explorer. If Explorer takes CF_HDROP whenever it is offered, the fallback can't share the object and the spec is wrong as written: write it under "Changes during build" and ask Julian. List FILEDESCRIPTORW first in `EnumFormatEtc` either way.
2. **Which thread serves `Read`.** Clipboard object: clipboard STA, serialised, acceptable. Drag object: UI thread inside `DoDragDrop`; Explorer pulling contents in `Drop` would freeze the UI for the whole copy (rule 4). Mitigations: `IDataObjectAsyncCapability` on the drag object; or streams made on an MTA thread (`com_thread::Mta`) with a marshalled proxy for the STA. Log `GetCurrentThreadId` in `Read`: neither the UI thread nor, ideally, the clipboard thread.

### Build list

- Engine (`crates/lib/src/extract/`, next to `copy_out`): a tree-flattening function with the same skip rules (symlinks, hidden, system, `MAX_DEPTH`, `sanitize` with `HostRules::Windows`), a bound on the count, folders before children. Relative paths over 259 UTF-16 units: skip and count, or fall back to the stage (decide and record). Engine code: advisor at moment 3.
- Descriptor: `FD_ATTRIBUTES | FD_FILESIZE | FD_WRITESTIME | FD_PROGRESSUI`; folders carry `FILE_ATTRIBUTE_DIRECTORY`. Built lazily, cached; for drags, built in the background when the drag starts.
- FILECONTENTS: `TYMED_ISTREAM` only (HGLOBAL would hold a whole file). Bounds-check `lindex`. `IStream`: `Read` (`read_bulk` at the position, capped to the buffer), `Seek` (SET, CUR, END), `Stat` (`cbSize`, honour `STATFLAG_NONAME`); the rest `E_NOTIMPL`. `// SAFETY:` on each unsafe block; locations recorded here.
- Fallback: CF_HDROP stays on the existing `Render`/`Staging` path, label "Preparing copy".
- Log lines (info): a stage folder made (`new_folder`); virtual files served (items, bytes). "Log shows no temp folder" is checked against these.

### Tests (lean)

- Flatten on extract's in-memory test filesystem: folders before children, symlink skipped, long-name rule, depth bound.
- One data-object test without the system clipboard: `QueryGetData(FILEDESCRIPTORW)` ok; FILECONTENTS `lindex` 0 reads the exact bytes; the render closure is never called.

### Slice order (each one committable)

1. In-app drop goes direct (no stage), the label, the log lines.
2. Flatten function, then virtual files on the clipboard. Real check: 2,000 files off the HFS+ image pasted into Explorer, log shows no stage, timed (rule 5).
3. Virtual files on the drag, after rebasing on S1 (`state/dnd.rs`, `drag_stage.rs`, `com_thread.rs` are S1's first: `git log --oneline dev..y1-s-stability -- <files>`).

### Done

**Session 2, slice 1 (in-app drop goes direct), written, check pending below:**

- `state/drag_stage.rs`: a process-wide live slot (`begin_live`, `end_live` with 5 s grace, `is_live`, `claim(paths)`): the rows of the running staged drag; `claim` returns the `Selection` when every dropped path is a direct child of the stage folder.
- `platform/shell.rs`: `StagedDragOut` registers the drag in `prepare` (log line "drag out: stage folder made") and ends it in `Drop`.
- `platform/drop_data.rs`: at release over one of our own windows with a live drag the stage is discarded (not waited for), log line "dropped in the app, copying direct, stage discarded".
- `views/explorer.rs` (row-folder drop, open-folder drop) and `state/dnd.rs::accept_drops` (sidebar, breadcrumb) claim the drop and enqueue `Work::Copy` from the `Selection` (`copy_out_to` / `push_entries`).
- `state/transfers.rs`: label "another app" -> "Preparing copy".
- Build note: the worktree's `Cargo.toml`/`Cargo.lock` were overwritten with Julian's uncommitted main-checkout copies (atlas-apfs version `26.0.3-a`); never stage them.

After the advisor's review: the live slot holds the stage's `Arc<Staging>`; `claim` (not the release) stops the stage and removes its folder, so only a handler that goes direct kills it. The release over our own window with a live drag only stops waiting. Three targets that take host paths only (phone/camera row, open phone folder, archive row) call `claim` too and show `dnd::NO_DIRECT_DROP` ("Drop these into a folder of this computer first, then copy them from there.").

**Left / owed**
- A drop of disk rows onto a phone/camera folder or an archive row in our own window is refused with that notice (GPUI takes CF_HDROP only from our own windows, so slice 3's virtual files don't cover it).
- Paste into a writable HFS volume: not checked yet.
- The in-app drop check is owed: run two windows, drag disk rows from one into a host folder of the other; log must show "copying direct, stage discarded" and `%LOCALAPPDATA%\DiskAtlas\drag\` must hold no folder after. Do it in the next session under the UI lock.
- The Transfers row now reads "<source> -> Preparing copy"; confirm by screenshot in a real Explorer paste (slice 2) that the visible text matches the spec.
- The wait loop in `StagedSource::released` (own window, copy running) still spins without pumping messages: pre-existing; slice 3 removes the stage from drags.
- `y1-s` hailed about the changes to `drop_data.rs`/`drag_stage.rs`.

### Advisor calls

2. Moment 3, slice 1 diff (shared files): fix the trailer, stop the stage in `claim` not at release, refuse the three host-path-only targets with a notice, rebase/ff, hail y1-s, owe the real in-app drop check.
1. Moment 1, after the reading: the plan above (budget: write findings first; clipboard path before drag path; two checks before the IStream).
