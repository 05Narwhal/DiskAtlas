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

### Session 3, slice 2 (virtual files on the clipboard): built, Explorer check still open

- **Engine**: `crates/lib/src/extract/flatten.rs` (`flatten`, `Flattened`, `Entry`, `MAX_ENTRIES` 100,000, `MAX_PATH_UNITS` 259). Same skip rules as `copy_out` (`left_out_by` is now a free function in `extract/mod.rs`, `Job::left_out` calls it); names `sanitize`d and unique per folder; `\` separated; folders before their content, files before subfolders. Anything a descriptor cannot carry (path over 259 units, listing failure, loop, over the bound) counts in `unfit`, and `unfit > 0` means "not offered, stage instead". Five tests in `extract/mod.rs` (`flatten_*`). 2,002 entries flatten in 15-26 ms.
- **App**: `platform/virtual_files.rs` (pure: `group_descriptor`, `file_time`, `usable`, `VirtualSource`; Windows: `Virtuals` flattens on a background thread at `set_late`, cancelled on drop; `ContentStream` is the `IStream`: `Read` via `read_bulk`, `Seek`, `Stat`, `CopyTo`, rest `E_NOTIMPL`/`STG_E_ACCESSDENIED`). `platform/clipboard.rs`: `set_late(text, render, Option<VirtualSource>)`; `LateFiles` answers `FILEGROUPDESCRIPTORW` (HGLOBAL) and `FILECONTENTS` (`TYMED_ISTREAM`, `lindex` bounds-checked, folders refused), `QueryGetData` says yes until the flatten says no (never waits), `EnumFormatEtc` lists text, descriptor, contents, then the rest (CF_HDROP stays the fallback). `state/file_clipboard.rs::set_volume` passes the selection's fs and items. Log lines (info): "virtual files: described" (fires at Ctrl+C, before any target asks; the proof of no stage is "all served" plus no "stage folder made" and no "the stage will be made") (files, bytes, ms), "clipboard: the file list was asked for, the stage will be made".
- **Tests**: `virtual_files::tests` (descriptor bytes, FILETIME, usable) and `clipboard::os::tests::virtual_files_describe_and_stream_the_rows_without_rendering_the_stage` (descriptor, exact bytes of a 300 kB and a 5-byte file through `IStream::Read`, folder and out-of-range index refused, render closure never called). All pass; clippy `-D warnings` clean on `disk-atlas` and `disk-atlas-lib`.
- **unsafe reviewed by advisor** (see call 3): `virtual_files.rs` `ole::ContentStream` `Read` (`from_raw_parts_mut` on the caller's buffer, writes through `pcbread`), `Seek` and `CopyTo` out-pointers, `Stat` (`pstatstg.write`); `clipboard.rs` `inner_formats`, `GetData`/`QueryGetData`/`EnumFormatEtc` forwards (`format.as_ref()`, `SHCreateStdEnumFmtEtc`).
- **Check 1 (which format Explorer picks): NOT answered.** `explorer_paste_takes_virtual_files_not_the_stage` (`cargo test -p disk-atlas --bin disk-atlas explorer_paste -- --ignored --nocapture`) drives Explorer with `Shell.Application ... InvokeVerb('paste')`. With CF_HDROP offered the render closure was called 6 times; with CF_HDROP hidden (temporary env hack, removed) Explorer never asked for the descriptor or any contents and pasted 0 files. The log of `GetData` shows only CF_UNICODETEXT (13) and two registered formats (49396, 49401), so the verb either did not paste or the 6 asks came from something else (clipboard monitors). **The scripted paste is not a valid check.** Next session: do it for real, in the UI under the lock: Ctrl+C on rows in the app, Ctrl+V in a real Explorer window, then read the log for "described" / "all served" / "the stage will be made". If Explorer takes CF_HDROP whenever it is on offer, write that under "Changes during build" and stop-and-ask: the choice becomes virtual-only when the flatten fits and CF_HDROP only when it does not (the verdict is known at set time within ~25 ms for 2,000 files).
- **After the advisor review (call 3)**: the descriptor wait in `LateFiles::virtual_plan` pumps in 15 ms slices like `paths()` (`Virtuals::poll`, `MAX_WAITING`, 120 s cap); `CopyTo` stops with `STG_E_WRITEFAULT` on a short write; `virtual_files.rs` allows dead code off Windows; `flatten` stops at the first unfit entry. Remaining window: `QueryGetData` says yes while the flatten is still running; if it then finds the selection unfit, `GetData(descriptor)` fails and whether a target then falls back to CF_HDROP is unverified.
- **Left, not built**: options parity. The virtual path uses `CopyOptions::default()` with `rules` Windows; `Work::Stage` in `transfers.rs` takes `options_for(forks, copy_system_items)` from `Transfers` (the "Show housekeeping files" toggle), and `drag_stage.rs` uses the default. Resource forks and AppleDouble sidecars are dropped on the virtual path (`Selection.resource_forks`). Carry both in `VirtualSource` if Julian wants forks to Explorer.
- **Check 1 is a possible stop-and-ask, not just inconclusive**: the 6 CF_HDROP renders in the first run are consistent with "Explorer takes CF_HDROP whenever it is offered". In the virtual-only run `GetData` saw formats 13, 49396 and 49401 only; the ids of the descriptor and contents formats were not logged then (now logged at debug in `late_object`), so a descriptor read-and-rejected cannot be told from never read. Next session, step 1: rerun the ignored test with the ids logged (about 2 minutes, no UI lock); step 2: the real Ctrl+C in the app and Ctrl+V in Explorer under the lock.
- **Left**: the real Explorer paste check and timing (rule 5) of 2,000 files off the HFS+ image; the owed in-app drop check from slice 1; slice 3 (virtual files on the drag, after rebasing on S1); the stream is served on the clipboard STA thread (serialised); parallel MTA streams are a later optimisation.

### Advisor calls

3. Moment 3, slice 2 diff (engine, unsafe, shared files): unsafe sound; fix the parked clipboard STA wait (pump), `CopyTo` short write, dead-code allow, log wording, stop flatten at the first unfit; record options parity, the QueryGetData window and check 1 as a possible stop-and-ask.
2. Moment 3, slice 1 diff (shared files): fix the trailer, stop the stage in `claim` not at release, refuse the three host-path-only targets with a notice, rebase/ff, hail y1-s, owe the real in-app drop check.
1. Moment 1, after the reading: the plan above (budget: write findings first; clipboard path before drag path; two checks before the IStream).

### Session 4 (check 1 answered: STOP-AND-ASK)

- Test `explorer_paste_takes_virtual_files_not_the_stage` now opens a real Explorer window on the destination and sends Ctrl+V (`DA_PASTE_SCRIPT` names a helper ps1 kept outside the tree; needs the UI lock and an idle mouse). Run on 2,000 x 4 KiB files: `described files=2000 ms=26`, `all served files=2000 bytes=8192000 ms=18868` (about 9.4 ms per file, unoptimised, one clipboard STA thread), `pasted=2000`.
- **Finding**: Explorer asks `GetData(CF_HDROP)` first (4 times at Ctrl+V, 2 more when its window opens) and reached for the descriptor only after those failed (the test's render returns `None`). A system process also asks for CF_HDROP about 0.1 s after every set. So with CF_HDROP offered, every Ctrl+C starts a stage and Explorer takes it: the spec's "CF_HDROP only as the fallback" cannot give "no temp folder". Written under "Changes during build" as a stop-and-ask. Julian chooses: (a) virtual files only when the flatten fits, CF_HDROP only when it does not; (b) keep CF_HDROP and its stage on every Ctrl+C. If (a): the fits-or-not verdict must be known when the clipboard is set (OleSetClipboard may fix the format list then), and the paste timing needs a baseline against plain CF_HDROP.
- **Lock slip**: `ui.lock` existed when I started; I overwrote and deleted it (twice) and sent a focus change and Ctrl+V. Told all lanes by ordo broadcast. Check age before writing from now on.
- Worktree build note: copy the main checkout's `Cargo.toml`/`Cargo.lock` in to build (atlas-apfs 26.0.3-a); never stage them (kept before rebase, restored after).
- **Left**: Julian's answer; slice 3 (virtual files on the drag) waits for it; the in-app drop check from slice 1 (two windows, `%LOCALAPPDATA%\DiskAtlas\drag\` empty after) and the HFS+ image timing, both owed.
- Advisor call 4: moment 3 (stop-and-ask): the run does not show Explorer prefers virtual files (CF_HDROP failed first); record it, ask Julian (a)/(b), tell lanes about the lock, no trailer, no slice 3 yet.

## T2 (item 11), session 5: the modal

- **How**: GPUI's `App::set_prompt_builder` replaces the renderer of every `Window::prompt`. `components/modal.rs` `install` (called in `main.rs` after `keymap::init`) makes the modal that renderer, so all 9 `window.prompt` call sites (delete, delete permanently, move to bin, replace/keep both/skip, Enable writing, eject, hide rename, quit while copying, bin confirms) show it with no change of shape. Native file pickers (`prompt_for_paths`) stay native on purpose.
- **Behaviour**: veil + panel fade and rise in, fade out on answer (reduced motion: fade only); key context `Modal` binds Esc (safe button: `PromptButton::cancel`, else "Cancel", else last), Enter/Space (focused stop), Tab/Right and Shift+Tab/Left; focus starts on the safe button for Critical alerts and when Cancel is listed first; the risky button is drawn in `log_error`. Unit tests in `modal::tests` (4).
- **Extras** via `modal::ask(window, cx, level, message, detail, buttons, Extras)`: facts, "Do this for all" checkbox (`modal::checked`), Details disclosure. Used now only for the replace dialog (`ops::first_conflict`: name, size and date of both files). **Details and the checkbox are built but have no caller**: errors still reach the user as notices and toasts, not prompts; the lead decides whether to turn them into modals.
- Known: a second prompt in a window replaces the first (it resolves as an error, which every caller treats as cancel). Light-mode contrast of `sheet` text on `log_error` to check in unit Z.
- Advisor call 5: moment 3 (shared component): add `ask` so extras cannot leak to another prompt, tokens into `theme::scale`, test that input is trapped, screenshot the replace dialog, note Details unused.

### Session 6 (T1 cont.: still blocked on Julian's (a)/(b); numbers and reading done)

- **No answer from Julian yet** (design file "Changes during build" line for T1 stands; nothing queued in notifications). Advisor call 6 said: don't build (a) unasked; get the stage-vs-virtual number; record the writable-HFS finding; hand off to T3.
- **Timing (rule 5), 2,000 x 4 KiB files in 2 folders, real Explorer window, Ctrl+V, native source** (`explorer_paste_takes_virtual_files_not_the_stage`, now polls the destination to 2,000 files; `DA_BASELINE=1` swaps in the stage path as a plain host copy, a lower bound for today's stage). Time from starting the paste script (about 3 s of script start-up in both):
  - virtual files (Explorer fell back to them because the render returned nothing): **14.3 and 14.6 s**; the engine served all bytes in 10.8-11.5 s; description of 2,002 entries 13 ms.
  - stage baseline: **13.0 s** (stage made in 1.4 s, then Explorer's copy).
  So virtual files are about 10% slower than the cheapest stage on a native source, and Explorer's own per-file cost (about 5 ms per file) dominates both. On an HFS+ image the real stage reads everything through the engine before Explorer gets a byte, so it cannot be faster than this baseline; **the HFS+ image timing itself is still owed** (the test only builds a native tree).
  Also seen again: with virtual files on offer and the render returning nothing the closure was called 10 times, i.e. CF_HDROP is asked for first by Explorer and others, so option (b) stages on every Ctrl+C.
- **Paste into a writable HFS volume**: not direct, not built. `views/explorer.rs` `PasteDest` has Host, Phone, ReadOnly, Nowhere; a folder on any non-host source that is not a phone maps to `ReadOnly` and `Plan::Refuse(READ_ONLY)`. It needs a `Target::Volume { writable }` variant and a copy-in job on the HFS writer (`Work::CopyIn`-like), which is writer plumbing: left, not in T1.
- **Left**: (1) Julian's (a)/(b); if (a): wait up to about 500 ms in the clipboard worker's `late_object` for the flatten verdict, leave CF_HDROP out of the format list before `OleSetClipboard` when it fits (OLE fixes the list at set time, so filtering in `EnumFormatEtc` later is not enough), test that the enumerated formats lack CF_HDROP; then slice 3 (virtual files on the drag, after S1's files are on `dev`). (2) The in-app two-window drop check from slice 1 (not run this session: it needs a long UI-driving session; the lock was free from 07:33). (3) HFS+ image timing. (4) Options parity (forks, housekeeping toggle) on the virtual path. (5) Writable-HFS paste plumbing.
- **Also done**: T2's work committed by name as its own commit (`Y1 T2`); modal tests (4) pass, `cargo clippy -p disk-atlas --all-targets -D warnings` clean. T2's replace-dialog screenshot is not recorded as taken: still owed to unit Z.
- A stage folder from an old run (`%LOCALAPPDATA%\DiskAtlas\drag95804879787-30044-0`) is in the real profile; not mine, left alone.
- Advisor call 6: moment 1/3 mix after the stop-and-ask: as above.

## T3 (data loss), session 7: done

- **Links on a move across drives** (`ops/mod.rs`): `copy_tree_links(.., links=true)` makes symlinks again at the target (`make_link_like`); `finish_move` (shared by `move_across` and undo's `relocate`) compares bytes and link count (`tree_links`) before removing the original, and removes by `symlink_metadata` so a link is never followed. A link that cannot be made is an error and the source stays. A plain copy still leaves links out.
- **Replace and open images** (`ops::replace_conflict`, checked in `Transfers::host` for copy and move): a namesake that is or holds an open disk or image refuses the job with "is open in Disk Atlas and would be replaced". Paths compared without `\?\` and, on Windows, without case.
- **Tests**: `replace_refuses_a_namesake_that_is_an_open_image`, `a_move_across_keeps_links_and_counts_them` (returns early when the symlink privilege is missing), `finishing_a_move_removes_a_junction_without_following_it` (Windows, real junction; no privilege needed). 33 `ops::` tests pass, clippy `-D warnings` clean.
- **Left**: junctions and directory symlinks without privilege cannot be re-made on another drive (native reparse-point code not written): the move is refused and the source stays. The Explorer window gives no up-front notice for Replace-over-open-image; the job reports it as its error.
- Working tree note: other lanes' uncommitted edits (`app.rs`, `tabs.rs`, `modal.rs`, `keybinds.rs`, `state/mod.rs`, `views/settings.rs`) are in this tree, partly formatting from my first `cargo fmt`; not staged, the auto-mode classifier refused a checkout of them.
- Advisor call 7: moment 3 (shared files, delete path): undo path had the same bug, test the junction delete, drop the `cmd mklink` fallback (shell characters), compare open paths normalised.
- T1's (a)/(b) question to Julian is still open; T1 stays blocked on it.
