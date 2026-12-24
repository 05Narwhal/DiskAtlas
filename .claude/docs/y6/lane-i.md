# Lane I: index, freeze, memory

**Known** (2026-12-23): `disk-atlas.exe` wrote 81.7 GB in about 14 hours. `save_now` (`crates/app/src/state/index_store.rs`) rewrites the whole index of a drive (572 MB and 309 MB) at most every 300 s (`SAVE_EVERY` in `index_watch.rs`). `run_refresh` rebuilds the whole in-memory index of 5.6 to 8.6 million entries every 60 to 90 s, even for 3 changed folders. On 19 December the larger drive's refreshes slowed from about 21:53 local time. Log times are UTC, one hour earlier.

**Not proven:** that this caused the PC-wide freeze.

| Unit | Work | Done when | Mark |
|---|---|---|---|
| I1 | **Freeze recorder.** A small ring of samples: the app's own CPU, private memory, disk reads and writes, running background jobs, free system memory and commit. It saves the last minutes when its own timer fires far too late. It must cost almost nothing itself. | A forced stall leaves a readable record. The recorder's own cost is measured. | |
| I2 | **Find the cause.** Reproduce with two indexes of real size, a cargo build and changing files. Trace the writes per file to confirm the 81.7 GB. Read the Argus history of 19 December (`%LOCALAPPDATA%\dev.argus.taskmanager\history\2026-12-19.*`) if its format is documented in the Argus source. | The progress file names the cause with evidence, or says plainly what was ruled out. If it is not the index, ask before I3. | A |
| I3 | **Saved index, engine side.** The file is updated in place: a base plus a small checked change log, merged rarely. Keep the rules of `search/persist.rs`: hostile input, checked lengths, `parent[i] < i`. Old files are rebuilt, not converted. | Cutting a write at any point leaves a loadable index. Tests for truncated and crafted logs; the fuzz target covers the new format. | A |
| I4 | **Saved index, app side.** `save_now`, quit and start use I3. Background writes go through the low-priority path. | One hour with builds running writes under 100 MB. A quiet PC writes close to nothing. | |
| I5 | **Refresh in memory.** The cost follows the changed folders, without copying the whole index. Searches keep a consistent view while it changes. | 3 changed folders cost under 50 ms of CPU. Results equal a full rebuild on random changes. Search is no slower. | A |
| I6 | **Measure and prepare the early release.** Repeat I2's reproduction. Before and after for writes, CPU, memory and search. Build the Windows installer with `tools\package-windows.ps1`. | Numbers are in the progress file. Julian is asked (`irreversible`) before anything is published. | |
| I7 | **Automatic memory.** After idle time with no window open, during a listed game, or at low system memory, the index leaves memory. It comes back from the saved file when a window opens. | Under 200 MB after 10 idle minutes. The time of the first search afterwards is measured. | |
| I8 | **Instant updates.** When a copy, move, delete or new folder finishes, its result goes straight into the index and the folder sizes, without waiting for the watcher. | 1 GB copied into a folder shows its real size when the copy ends, without opening the folder. | |

The targets are the lead's. If I2's measurements show one is wrong, change it here and say why.

**After I2's measurements** (2026-12-24, `y5-progress/lane-p.md`):
- **I4 also covers the saved folder sizes** (`state/saved_sizes.rs`): a 33 MB table rewritten every 5 minutes is 400 MB an hour, so the 100 MB target cannot hold with the index alone. The target stays.
- **I5's real load is larger than its "Done when":** a refresh lists about 100 to 200 folders, not 3. Keep the 3-folder target and measure 200 changed folders as well.

**Decided in I4** (2026-12-24):
- **A new base** of a saved index is written for a new index, or once its change log passes a quarter of the base (and 4 MiB), at most once an hour per index. A log that could not be used waits for that hour too.
- **The folder-size table is still written whole,** but at most 16 MiB an hour per drive (33 MB: every two hours), judged by the file's age. The saved numbers only fill the columns until the walk after the start has corrected them. A change log for the table was not built.
- **One instance writes an index folder** (`index/writer.lock`); a second one reads the saved indexes and writes none.
