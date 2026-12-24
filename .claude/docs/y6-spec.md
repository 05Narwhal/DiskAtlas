# Y6 spec: Disk Atlas you can trust

Status: **approved by Julian** (2026-12-23). Nothing here is built. After approval it becomes `y6-lanes.md` (one short file per lane) and `tools/y6/plan.psd1`. "Julian" marks a decision Julian made; "lead" marks a proposal that Julian can change.

## 1. Why

Disk Atlas slows down or freezes Julian's whole PC, writes far too much to disk, and has rough edges in daily use. Y6 makes it stable, light and safe before the UI is redone.

**Phases (Julian, 2026-12-23: reliability first):** Y6 reliable, T1 full Windows and Linux testing, Y7 new look, T1 again, Y8 public (marketplace, website, docs), T2 real disks, then ZFS reading.

**Success**
- No PC-wide stall caused by Disk Atlas during a week of normal use with lanes building.
- Background writes in proportion to what changed, not to the size of the index.
- An interrupted transfer continues inside a file, and no format loses old data to a power cut that the app could have prevented.
- Every bug in section 5 is gone, shown in the running app.

**Failure, even if it works:** search or folder sizes become noticeably slower or wrong; the app needs admin rights for normal use; safety prompts get in the way of everyday copying.

**Not in Y6:** the UI rework, themes, plugins, installer look, updater, website redesign, new filesystems, macOS testing, real disks.

## 2. What is known

Measured on Julian's PC on 2026-12-23:
- `disk-atlas.exe` wrote 81.7 GB in about 14 hours and read under 1 GB. It used about 1.5 GB of memory.
- The two saved indexes are 572 MB and 309 MB. `save_now` rewrites a whole file at most every 5 minutes per drive when anything changed (`state/index_watch.rs` `SAVE_EVERY`, `state/search.rs` `save_to_cache`). This accounts for the total, but the individual writes were not traced.
- Each refresh rebuilds the whole in-memory index (`run_refresh`, 5.6 to 8.6 million entries), every 60 to 90 seconds per drive, even for 3 changed folders.
- 19 December, about 21:53 local: the larger drive's refreshes went from every 90 seconds to a gap of more than 4 minutes. The log ends at 22:06.

**Not proven:** that the index caused the freeze. Lane builds may also have been running. Unit I1 has to show the cause before it is called fixed.

Already there: `crates/index-service`, a read-only Windows service that follows the NTFS change journal (not running on this PC).

## 3. Approaches considered

**Phase order.** (a) Reliability, then UI: chosen by Julian. (b) UI first: avoids redoing a few small UI fixes, but keeps the freeze for longer.

**Index writes.** (a) Keep the big file and update it in place, with a small change log that is merged rarely: chosen by Julian ("instead of rewriting the index, update it"). (b) Save less often: simple, but still rewrites everything. (c) A daily write limit: rejected by Julian.

**Background rights.** (a) One Windows service approved once at install, app without admin rights: chosen by Julian. (b) Start the whole app as admin at sign-in: rejected, because previews and plugins would then run with full rights.

## 4. Lanes

Stage 1 is lane I alone (units I1 to I4), ending in a small early release (Julian). Stage 2 starts with 3 lanes. The manager goes up to 5 only when the work is independent and usage allows it (Julian).

### Lane I: index, freeze, memory

| Unit | Result |
|---|---|
| I1 | **Freeze recorder** (Julian): a small rolling record of the app's own CPU, memory, disk use and running jobs, saved when the PC stalls. Reproduce the freeze with two large drives and builds running; compare with the Argus history of 19 December if its format can be read. Name the cause with evidence. |
| I2 | The saved index is updated in place. A crash at any point leaves a loadable index. Loading still treats the file as hostile (rule 2). |
| I3 | A refresh costs in proportion to the changed folders and no longer copies the whole index. |
| I4 | Measure before and after, then the early release (asks Julian before publishing). |
| I5 | **Automatic memory** (Julian): the index leaves memory after idle time, when a game runs, or when memory is low. |
| I6 | Folder sizes and the index update as soon as a copy, move or delete finishes, without opening the folder. |

Targets (lead; I1 measures first and may correct them): under 100 MB written per hour in the background while lanes build, close to zero on a quiet PC; a refresh of 3 folders under 50 ms of CPU; under 200 MB of memory after 10 idle minutes; search no slower than today while a window is open.

### Lane X: transfers

| Unit | Result |
|---|---|
| X1 | A transfer record that knows the exact position inside each file. Pause and resume work mid-file. |
| X2 | After a crash, power cut or unplugged disk: **show the unfinished transfer with Resume and Discard** (Julian). Before resuming, check that the source is unchanged and the copied part is intact. |
| X3 | "Eject when done" in the transfer window (Julian). The window is wide enough that its status line never wraps. |
| X4 | Copy, move, delete and create speed against the benchmarks of K4. |

### Lane E: eject, background, tray

| Unit | Result |
|---|---|
| E1 | (Julian) The index service is installed with one admin prompt and starts with Windows. The app itself never needs admin rights at sign-in. The service stays read-only and must not show a user names of files they may not see. |
| E2 | Tray icon with status and controls. Quitting the background worker asks "Are you sure?" and says what stops working. |
| E3 | Eject buttons also under "On my computer". Ejecting first closes Disk Atlas's own windows, previews and watchers on that disk. |
| E4 | (Julian) If another program blocks it: name the program, offer Try again, then **Force eject** with a clear data-loss warning. Never offered for the system disk. |
| E5 | "Safe to unplug" once everything is written. The disk is never ejected without the user's choice (Julian). |

### Lane K: proof, power-cut safety, speed

| Unit | Result |
|---|---|
| K1 | One shared test tool for all writers: random operations from a saved seed run on the real writer and on a simple in-memory model, then remount and compare names, contents and metadata. A failure is shrunk to the shortest case and kept as a regression test. |
| K2 | Every writer uses it, together with the existing outside checkers, power-cut tests and fuzzing. One command, one machine-readable report, on scratch images only (`Assert-TestDisk`). |
| K3 | Per format: what can a power cut destroy, and what can the app prevent? Formats without a journal get safe write order, and a record on the PC so an interrupted change can be finished or undone after replugging. The remaining risk is written down honestly. |
| K4 | Benchmarks per task (Julian): copying against robocopy, search against Everything, opening folders against Yazi, all against Windows Explorer, plus idle memory and background writes. No unit may make a result worse. |

### Lane B: bugs and small additions

| Unit | Result |
|---|---|
| B1 | All bugs of section 5. |
| B2 | **Safe start** (Julian): after two crashes in a row, start with indexing and previews off and offer to turn them on. |
| B3 | Post-quantum key exchange for Hop connections (a hybrid with today's method). Disk encryption formats stay as their standards define them. |
| B4 | The two live website bugs: the cut-off section and slow scrolling on phones. The redesign stays in Y8. |

### Unit Z: gate

Every lane on `dev`; no open BLOCKING item; workspace checks, K2's full run and K4's benchmarks pass; final differences reviewed by the Opus advisor; docs updated; worktrees and test data removed only after that, with Julian's yes for the list. It asks before pushing or publishing.

## 5. Bugs

1. The Recycle Bin view is empty.
2. `.jar` files have no proper icon (a tiny image appears; check scaling).
3. Ctrl+C does nothing in the rename field, and in every other text field with the same fault.
4. "Copy as path" always puts the path in quotes, so paths with spaces work when pasted (Julian).
5. Quick Look selects the text above the cursor instead of at it.
6. The side preview's text must not be selectable. Only Quick Look's is.

## 6. How the lanes work

Kept: the wmux layout, manager, supervisor, account switching, Qwen, admin runner, `ask.ps1`, one unit per fresh session.

Changed before Y6 starts:
- **Opus advisor lane** (Julian): one advisor for all lanes, shown as a tab beside the manager. Each question starts a fresh Opus session with the question, the change and the relevant notes. The answer goes to a file and back to the lane. It replaces the built-in advisor. Used for: the approach of a hard unit, the same failure twice, and changes to writers, `unsafe` code or the service.
- **Qwen:** move to `Qwen4-35B-A3B UD-Q5_K_M` and measure memory use and speed again before relying on it. It runs K2, reads the reports, reproduces failures and suggests tests, only while the lanes are idle. Its opinion never counts as proof.
- **Handoffs** label each open item BLOCKING, DEFERRED, ACCEPTED or INVALID.
- **Instruction files:** `CLAUDE.md` keeps only rules that always apply; finished history moves out; contradictions go (Astera and wmux, old model names, "read-only" wording). Each lane reads one short file instead of the whole plan.
- **No Claude in commits** (Julian): a commit check refuses Claude co-author and session lines here and in every `atlas-*` repo. Old history stays as it is.
- **Test data:** only the two agreed folders; every unit deletes what it made.

Added by Julian after the review of 2026-12-23:
- **Usage:** a weekly budget instead of stopping at 95 %, lane sessions without unused plugins, and units that fit in one session.
- **Reliability of the run:** one finish command, the old ordo and Astera code removed, the tooling committed and tested before every plan.
- **App:** the giant source files are split at the end of Y6 (lane S), and signing options for the Windows installer are looked for now (B6).
- **Not chosen:** working public builds on GitHub, a report-a-problem button, a safety copy before writing, an activity center, unit priorities, a daily report. Do not add them without asking.

`y6-lanes.md` and `y6/lane-*.md` split the units of section 4 into smaller ones. Their numbers are the ones that count.

## 7. Later phases, as decided so far

**T1.** Many copies of the app tested in parallel on Windows and Linux (WSL), at night and in idle time, paused by games (Julian). Test lanes write exact bug reports; a separate fix lane repairs them. No macOS, no real disks.

**Y7, new look.** Starts with two or three animated layout concepts; the layout may change (Julian). Then approved animated mockups per screen, built completely, following Argus for smoothness. Includes the theme base (full style, fixed layout), settings as simple plus Advanced, dual pane, accessibility, text ready for translation, a compact toolbar without the hide arrow, one list of disks (each drive once, with its volumes and letters below), a side preview that shrinks when there is little to show, columns that fit, storage device icons, installer, first-start walkthrough, star reminder, an updater that downloads and then asks to restart, and a "What's new" screen that can be turned off (all Julian).

**Y8, public.** Theme marketplace from a GitHub repository. Plugins hidden, in alpha: sandboxed like Lumen's, with a Disk Atlas UI library and a free canvas for their own windows (Julian). Website led by "any disk, any computer", with real screenshots; complete library docs with global search and animated examples; tested at several screen sizes; new README.

**T2.** Julian's spare disks, chosen by serial number. Firmware, disk-password and vendor commands are banned.

**With the Y5 release:** APFS writing and library docs checked for missing methods and published as experimental, after Julian's final yes (Julian). The old test data is cleaned up in Y5's unit Z.

## 8. Left to the builder

File formats of the change log and the transfer record, exact idle times, tray library, names of internal types, and the split of a unit into sessions.
