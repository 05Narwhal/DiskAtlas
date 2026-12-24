# Performance

Speed is the product. This file sets the budgets and the designs chosen to meet them. The budgets are targets until a benchmark exists; once it does, the benchmark is the truth and this file is updated to match.

## Budgets

Reference machine: a mid-range 8-core desktop, volume on a USB 3 SSD.

| Interaction | Target |
|---|---|
| Launch to an interactive window | under 300 ms |
| Open a folder: first screen of rows painted | under 50 ms |
| Open a folder with 100,000 entries: fully listed | under 500 ms, scrolling usable from the first frame |
| Scroll and keyboard navigation | every frame within the display's refresh interval |
| Search: keystroke to first results, 1 million names | under 16 ms |
| Search: same, 5 million names | under 50 ms |
| Build the search index, 1 million entries, HFS+ | under 5 s |
| Reopen a volume with a saved index | index usable in under 200 ms |
| Quick Look on a text or image file | under 100 ms to first content |

Memory: the search index stays under about 80 bytes per entry including names. The block cache has a fixed byte budget (default 256 MB, configurable).

### Budgets added on 2026-11-13 (not measured yet)

Release builds, measured the M3 way (an `#[ignore]` test that prints, or a traced timing), and recorded under "Measured" by the task that builds each. A miss by more than 2x after the obvious fixes is a stop-and-ask.

| What | Target | Design | Built in |
|---|---|---|---|
| Size table from the index, 1,000,000 entries | 150 ms or less; 250 ms with 100,000 directory links | `r10-everyday.md` §3.1 | R13 |
| Size table memory | about 36 bytes per folder, nothing per file | §3.1 | R13 |
| Bytes per kind inside a 100,000-entry folder | 2 ms or less, off the UI thread | §3.1 | R13 |
| Host folder walk, warm cache, NVMe, 500,000 files | 3 s or less to exact | §3.2 | R14 |
| Host size tree memory, 1,000,000 folders | 96 MiB or less | §3.2 | R14 |
| Size cells in a frame of 60 visible rows | 0.2 ms or less; no frame over 16.7 ms while sizes arrive | §3.4 | R13, R14 |
| One watcher flush of 1,000 changed folders | 200 ms or less on one background thread (200 µs per folder), nothing on the UI thread. Restated from 50 ms on 2026-11-14 | §3.3 | R14 |
| Idle cost of a watcher on a busy system drive | under 1 % of one core, averaged over a minute | §3.3 | R14 |
| Any animation, on a 100,000-entry folder | no frame over 16.7 ms (`--profile profiling` trace) | `r1-redesign.md` §2.4 | R4 (measured: "Motion frame traces" below) |
| Space map layout | 8 ms or less; zoom at 60 fps | `r1` §3.5 | R7 |
| First visible thumbnails after scrolling stops | 150 ms or less; no frame over 16.7 ms while they arrive | `r1` §1.7, §8 | R6 |
| 1,000,000-triangle binary STL | parsed and welded in 400 ms or less; first frame 500 ms or less after Space | `r1` §7.2 | Q1, G1 |
| Turning a 20,000,000-triangle model, 2560 × 1440, mid-range discrete GPU | 60 fps or more (5,000,000 on integrated graphics) | `r1` §7.2 | G1 |
| UI thread per frame for the 3D viewer | 2 ms or less | `r1` §7.2 | G1 |

## Block layer

- Positional reads only (`read_at` on Unix, `seek_read` on Windows). No shared cursor, so any number of threads read at once.
- A chunk cache (64 KB aligned chunks keyed by source and chunk number, sharded, CLOCK or LRU eviction, byte-budgeted) sits under every filesystem. Raw devices need sector-aligned reads; the cache's alignment provides that for free.
- Read-ahead: when access to a source is sequential, fetch the next chunks before they are asked for.
- A separate sequential path for whole-file scans (index builds, copying out) reads 1 to 4 MB at a time and bypasses the cache so it does not evict what the UI is using.
- Do not memory-map devices or user-supplied images: a removed disk or truncated file turns a read into a crash. Memory-map only files the app wrote itself, such as a saved index.

## Parsing

- Parse in place. A B-tree node is a byte slice; fields are read through typed views at known offsets. No owned copy of a node or record on a hot path.
- Cache decoded facts that are expensive and reused (the extent list of the catalog file, B-tree header fields), not whole structures.
- Names are converted from UTF-16 once, into a reused buffer, and stored as UTF-8.

## Directory listing

- HFS+: one tree descent to the folder's first key, then a walk along the leaf chain. Entries come out in name order, so the default sort is free. Deliver in pages of a few hundred entries.
- Other sorts (date, size, kind) sort an index array on a background thread while the name-ordered rows are already on screen.
- A page that has been listed is kept per folder for instant back and forward.

## Search

The model is the one used by the fastest desktop search tools: keep every name in memory and scan them all on every keystroke. With the right layout, a full scan is faster than any index lookup is to maintain.

**Layout (struct of arrays, one index per volume):**

- `names`: every name in one contiguous UTF-8 byte buffer, separated by a zero byte.
- `folded`: the same buffer, case-folded, searched instead of `names`.
- `offsets`: start offset of each name (`u32`), ascending, so a hit position maps to an entry by binary search.
- `parent`: index of the parent entry (`u32`), so a path is rebuilt only for rows that are shown.
- `size`, `modified`, `flags` (folder, link, has resource fork, compressed), `node`: one array each.

**Build.** Use `FileSystem::scan`. For HFS+ that is a sequential read of the catalog file, parsing every leaf node in physical order without following tree links: no seeks, one pass. Parent links are resolved after the pass through a temporary map from node ID to entry index.

**Query.**

1. Fold the query. Split on spaces into terms; all must match.
2. Split `folded` into chunks at entry boundaries and scan them in parallel with a SIMD substring searcher for the rarest-looking term (the longest). On a hit, map to the entry, test the remaining terms and the filters against that entry only, then skip to the next entry.
3. Filters (kind, size, date, scope) are array comparisons on the same entry index.
4. Rank cheaply: exact name, then prefix, then word start, then substring; shorter names first. When there are many hits, select only the top few thousand for ordering and keep the rest as an unordered tail that is ordered when scrolled to.
5. Each query has a generation number. Workers check it per chunk and stop when a newer keystroke has arrived.
6. If the new query only extends the previous one, search the previous result set instead of the whole volume.

Substring matching is the default because it is predictable. Fuzzy matching can be added later as an option; it must not slow the default path.

**Persistence.** Save the arrays as a flat, versioned file per volume, keyed by the volume's identity and a change marker (HFS+: write count and modification date from the volume header; APFS: transaction ID). On open, a matching marker means the saved index is mapped and used immediately; otherwise rebuild in the background while browsing works.

**Saving a host drive's index (Y6 IX3, IX4).** The file is a base and a change log (`search/persist.rs`, `search/journal.rs`). A save appends what changed. A new base is written for a new index, or once the log passes a quarter of the base (and 4 MiB), at most once an hour per index (`state/index_save.rs`). The folder-size table is still written whole, at most 16 MiB an hour per drive (`state/saved_sizes.rs`). Budget: under 100 MB written in an hour with builds running.

## App

- Virtualized lists only. A row is built from shared, immutable data for the visible range.
- One notify per frame at most. Batches from background tasks are merged before the view is told.
- No engine call, file read or sort on the UI thread. No lock held across a paint that a background thread also takes for long.
- Thumbnails and previews decode on a background pool, cancel when the selection moves, and live in a size-bounded cache.
- The disk strip is computed once per volume from the allocation bitmap, downsampled to a few hundred buckets, and cached.

## Measured

2026-11-12, Windows 11, 24 logical cores, release builds (roadmap review items 8 and 9).

- **One-letter query at 5 million names, 8 threads** (`search_bench_5m` with `RAYON_NUM_THREADS=8`, query `a`, 3,847,598 hits, median of 20): 51.89 ms before, 42.3 ms after (42.34 and 42.06 ms in two runs) with per-piece heads merged instead of one serial select over all hits. On all 24 threads: 31.3 ms. Rare and common queries at 5M are unchanged (3 to 8 ms).
- **Results on the UI thread at 5 million hits** (`perf_entries_in_order_5m`, `--profile profiling`, best of 5): before, `show_results` ran `Hits::entries_in_order` there, 4.23 ms. After, it orders only the sorted head (4,096 rows), 0.01 ms; the whole order and its inverse are made by the background sort task, 9.7 ms (of which `entries_in_order` 4.6 ms). The cursor lookup after a sort: under 0.1 µs through the inverse, against 1.13 ms for the scan it replaces (cursor on the last row).
- **Type-to-select over 100,000 folder rows** (`perf_prefix_100k`, `--profile profiling`, prefix that matches nothing): by name ascending (binary search) 0.02 to 0.08 ms; by size (scan of the names, then of the order) 0.58 to 0.79 ms over three runs, 0.43 to 0.48 ms when the inverse of the order replaces the second scan. Cursor lookup after a sort: under 0.1 µs with the inverse, 0.021 ms by scan.

### Motion frame traces (R4, 2026-11-14)

Windows 11, 24 logical cores, 60 Hz display, `--profile profiling`, window 1182 × 762 physical pixels, list showing a host folder of 100,000 empty files (the sidebar folds were traced with that folder listed and a 3-partition GPT image open in the sidebar). How: `DISK_ATLAS_FRAME_TRACE=1` makes the app log one `disk_atlas::frame` line per frame: `cpu_ms` is the root view's render start to the end of the last paint (render, layout, prepaint, paint on the UI thread; the GPU's work and the present are not in it), `interval_ms` the time since the previous frame started, `labels` the animations that asked for the frame. Input was driven with SendInput (keys every 300 ms, a held key every 33 ms, a pointer sweep over 24 rows at 25 ms a step). "Interval max" counts only frames that follow a frame of the same animation; a dropped frame would show as about 33 ms.

| Animation | Frames | `cpu_ms` max (median) | `interval_ms` max (median) |
|---|---|---|---|
| Hover fade (one row at a time) | 124 | 3.75 (2.04) | 20.35 (16.63) |
| Selection plate glide, 10 one-step moves | 64 | 2.81 (2.12) | 17.05 (16.51) |
| Held Down key, 20 repeats at 33 ms | 3 glide frames (the first press only), 56 frames in all | 4.39 over all frames | — |
| Folder navigation slide and fade, 3 in and 2 out of the 100,000-entry folder | 50 | 4.86 (2.38) | 18.07 (16.57) |
| Details pane width, 4 toggles | 38 | 3.93 (2.17) | 18.38 (16.51) |
| Sidebar disk fold and "other partitions" fold, 5 toggles | 39 | 5.15 (2.59) | 17.99 (16.70) |
| Storage bar grow-in and ease (R15; image volume, not the 100,000 folder) | 15 | 4.23 (3.25) | 17.01 (16.73) |

Reduced motion (`DISK_ATLAS_REDUCED_MOTION=1`), same folder: navigation is a 90 ms fade (6 frames each, `cpu_ms` max 4.76), the details pane fades over 90 ms in and 63 ms out (`cpu_ms` max 2.99), the selection moves with no plate (no glide frames), hover `cpu_ms` max 8.66.

No traced frame came near 16.7 ms of UI-thread work: the largest `cpu_ms` of the whole full-motion run was 11.33 ms, the first frame after the window opened. One interval over 25 ms was seen, on a hover frame in the 114-entry Home folder (26.90 ms after `cpu_ms` 1.18 ms, followed by a 7.17 ms interval): a late present, not render cost. The selection-plate spike passed, so the glide stays.

### Host sizes and the watcher (R14.1, R14.2, 2026-11-14)

Windows 11, NTFS on NVMe, 24 logical cores, release build, `cargo test --release -p disk-atlas-lib --lib -- --ignored --nocapture --test-threads=1`.

| What | Measured | Budget | |
|---|---|---|---|
| `host_sizes_heap_1m_folders`: `heap_bytes`, 1,000,000 folders | 82.7 MiB (86.7 bytes per folder) | 96 MiB | met |
| `host_sizes_walk_500k_files`: `request(root, Visible)` to `Exact`, 500,000 files in 5,050 folders, warm cache, 4 workers | 213 ms (median of 3) | 3 s | met |
| `one_flush_of_1000_folders_into_invalidate`: 1,000 `HostSizes::invalidate` calls in a row, 11 files per folder, median of 3 | 95.1 ms (95.1 µs per folder); the 2026-11-14 single sample was 140 ms | 200 ms (restated from 50 ms) | met |
| Baseline for the row above: bare `read_dir` + `DirEntry::metadata` over the same 1,000 folders, printed by the test itself, median of 3 | 69.0 ms (earlier scratch program: 70 to 104 ms) | — | — |

The miss against 50 ms was the platform, not the watcher: reading 1,000 folders one after another costs more than 50 ms on NTFS before Disk Atlas does anything. Fable restated the budget on 2026-11-14 (`r10-everyday.md` §3.3 and §14): 200 µs or less per changed folder, 200 ms for 1,000, on every platform. It keeps the cost of applying a flush well inside `WATCH_FLUSH` (500 ms); the engine is unchanged, and batches are merged and capped on the app side in R14.3. The test now prints the 200 ms budget, takes the median of 3 and prints the bare-loop baseline beside it (done with R14.3, 2026-11-14). Still to do: the same test on Linux and macOS.

### Memory (X2 S1, Y12, 2026-11-18)

Release build, Windows 11, not elevated. Sampled with `tools/memwatch/memwatch.ps1`; the index on its own with `cargo run --release -p disk-atlas-lib --example index_mem -- <folder>`.

| What | Measured | Note |
|---|---|---|
| App idle, folder sizes off | 99 MB private | |
| App idle, folder sizes on | 157 MB private | `C:`'s saved size tree (96.7 MB file) loaded at start |
| Search index of `C:\Users\Julian` | 4,767,917 entries, 361 MB, 79.4 bytes per entry, built in 84 s | Inside the 80-byte budget. Build peak 499 MB (1.38x), all of it returned on drop |
| App after searching Home, sizes off | 468 MB private, peak 588 MB | +369 MB = the index. Stays while the app runs: `Search::indexes` keeps every built index for the session |
| GPU memory | 26.5 MB dedicated, 2–3 MB shared | Flat in every run so far |
| Quit (Alt+F4 to exit) | 1.1 s | After the S1 fix (sizes save when they settle, not at quit) |
| Icon view over 8,792 pictures (`Lumen Library\derivatives\faces`), 100 pages scrolled, End and Home | 159 → peak 287 MB private; GPU 26.5 → 70.5 MB dedicated | Plateaus: the thumbnail cap holds it |
| Quick Look stepping through 40 of them | GPU peak 106.5 MB, back to 70.5 MB on close | Private stays under the icon-view peak |
| After leaving the folder | 244 MB private (+85 MB over idle), GPU 70.5 MB | The thumbnail cache and its textures stay, within their caps |
| Searching Home in the same session | 244 → 612 MB, peak 735 MB | +369 MB, the same as the first run: the index adds on top, nothing else grew |

No leak found: memory comes back when an index is dropped, and the picture caches plateau at their caps. What grows is the number of search indexes held: one per searched place for the whole session, about 80 bytes per entry each, so searching three large drives can hold more than 1 GB. That is the likely RADAR_PRE_LEAK report (Windows watches commit growth), and P7 adds the index budget below. Two places in one session were not measured side by side (another lane's instance held the single-instance lock); they add up by construction (`Search::indexes` keeps one `Index` per place).

**Caps** (each is also written next to its constant):

| Cache | Cap | Where |
|---|---|---|
| Search indexes | 1.5 GiB of `Index::heap_bytes` across ready indexes (P7, `INDEX_BUDGET`; raised from 768 MiB by Julian on 2026-11-21 so C: at 7.8M entries and X: at 4.2M, about 940 MB, stay held together after launch indexing), least recently searched out first, never the current place's; an evicted index is `Absent` and is loaded or rebuilt on its next search. Home is a view of C:'s index and costs nothing (X3 S3). A single index over the budget stays (it is the current one) | `state/search.rs` |
| Saved host indexes (P7) | A host folder's index is saved under a key made from its canonical path and refreshed at the next start by folder times: unchanged folders are `stat`ed (in parallel, one level at a time), not listed. Measured, release, `C:\Windows` (467,388 entries, ~100k folders, warm cache): full build 20.4 s (45 s cold), refresh 3.8 s with 4 folders listed again, save 18 ms (41 MB), load 29 ms, dictionaries built from the index 214 ms (12.3 MB). 1M entries not measured (no tree that size here); the cost is linear in folders. A file edited in place inside an unchanged folder keeps its saved size until the folder changes | `search/refresh.rs`, `state/search.rs` |
| Search dictionaries | At most 64k values per field (`MAX_VALUES`), values clipped to 96 bytes, 7 fields: well under 10 MB per place. Saved as `<id>.dict` beside `<id>.idx`, deleted with it | `lib/search/dict.rs` |
| Picture metadata (`MetaCache`) | 500,000 records, about 100 MB (was 2M, up to about 400 MB) | `lib/search/meta.rs` `MAX_RECORDS` |
| Thumbnails in memory | 512 entries and 48 MB, textures dropped on evict | `state/thumbnails.rs` |
| Thumbnail files on disk | 256 MB | `state/thumb_cache.rs` |
| Quick Look previews | 8 previews and 64 MB | `state/quick_look.rs` |
| Disk and image blocks (`ChunkCache`) | 256 MB, one shared cache | `lib/io/cache.rs` `DEFAULT_BUDGET` |
| Folder sizes | One saved size tree per measured host drive (`C:` = 96.7 MB file, about +58 MB in memory) | `state/sizes.rs` |
| Results Folder column, resolved ids, folder icons | 4,096 paths, 4,096 ids, 512 icons | `state/listing.rs`, `components/file_row.rs` |

Budget for a long session: under 1.5 GB private with folder sizes on, every cache full and the index budget reached. GPU memory under 150 MB.

### Search engine (X3 S3, 2026-11-20)

Windows 11, NTFS on NVMe, 24 logical cores, release build. Tests: `crates/lib/src/search/bench.rs` (synthetic) and `host_bench.rs` (real trees, paths from env vars).

| What | Measured | Budget | |
|---|---|---|---|
| Synthetic index memory, 1M and 5M entries (`heap_bytes` per entry) | 84.0 bytes per entry (about 84 MB at 1M, 420 MB at 5M) | about 80 bytes per entry | missed by 5 % (synthetic names average 22 bytes) |
| Real index memory, `X:\` (5,951,013 entries) | 462,770,790 bytes (77.8 per entry) | about 80 bytes per entry | met |
| Query, 1M synthetic: rare / common | 0.55 ms / 2.13 ms (one letter 9.25 ms) | under 16 ms | met |
| Query, 5M synthetic: rare / common | 5.58 ms / 10.56 ms (one letter 36.52 ms) | under 50 ms | met |
| Synthetic build, 1M / 5M | 0.18 s / 1.00 s | under 5 s per million | met |
| Scoped walk, `C:\Users\Julian\Downloads` cold-launch style (foreground scan, build, one query `e`): 371 entries | 3.7 ms first run, 1.7 ms runs 2 and 3 (walk+build 3.0 / 1.7 ms) | first screen under 50 ms | met |
| Full index of `X:\`, background-mode scan | 52.4 s, 5,951,013 entries, 6 skipped (8.8 s per million) | under 5 s per million is for HFS+ catalogs, not a host walk | not comparable |
| Save `X:\` index | 236 ms, 344,454,724 bytes (57.9 bytes per entry on disk) | none | |
| Load `X:\` index (`load_by_id`) | 390 ms (66 ms per million) | index usable in under 200 ms | missed at 6M entries; about 66 ms at 1M if linear |
| `refresh` by folder time, nothing changed, `X:\` | 17.3 s wall, 4 folders listed | none | slow: one `stat` per folder |
| One `refresh_dirty`, 1 dirty folder (`X:\Config.Msi`), `X:\` index | wall 1.65 to 1.92 s, process CPU 2.69 to 3.31 s (3 runs) | about 1 s CPU (lead's review) | missed by about 2.7x |

CPU is `Process.TotalProcessorTime` read through PowerShell before and after (no `unsafe`); wall time is `Instant`. The `refresh_dirty` cost is the whole-index rebuild (`build_scan` over 5.95M entries) that follows listing one folder, and it is parallel, so CPU exceeds wall. The load budget applies to a 1M-entry index; at 6M entries the load is 390 ms.

Because of the `refresh_dirty` miss, a live index waits longer between refreshes as it grows: 10 s per million entries, from 10 s to 120 s (`state/index_watch.rs::refresh_every`). On `X:\` (6M) that is 60 s, so a drive that changes all the time costs about 5 % of one core instead of 27 %. A refresh that rebuilds only the changed part is the real fix, left for later.

### Resident index (X4 S2, 2026-11-22)

Same machine, release. Bench: `host_bench_drive` with `DA_BENCH_REUSE=1` (keeps the saved `X:\` file, which is days old, so about 525 folders really changed). App: `--background` with a scratch profile, `DISK_ATLAS_TRACE_INDEX=1`, `DISK_ATLAS_INSTANCE=s2`, windows asked for by a second launch.

| What | Measured | Budget | |
|---|---|---|---|
| Load `X:\` index, 5,369,913 entries | 237 to 287 ms | index usable in under 200 ms (at 1M) | about 50 ms per million; met at 1M |
| Catch-up of `X:\` (`refresh_checked`), warm OS cache, 529 folders changed | 4.5 to 4.8 s (X3 `refresh`: 17.3 s) | none | 3.8x faster |
| Same, first run after the OS cache was cold | 26.7 s | none | the cost is the metadata reads; background IO priority |
| `refresh_dirty`, 1 folder, `X:\` | wall 1.51 to 1.63 s, CPU 1.95 to 2.0 s | about 1 s CPU | still missed by 2x: the whole-index rebuild after the listing (unchanged by S2) |
| A window after the last one closed (resident, indexes held) | first frame 106 ms after the request, no index build | under 150 ms, no indexing | met |
| Second window while one is open (`--new-window`) | 100 ms | under 150 ms | met |
| First window of a `--background` process, C: cold scan running | S2a: 1,476 ms (debug 688 ms). S2b, after host trees went per process: 200, 935, 176, 123, 170 ms (request at 0.5 to 8 s after start) | under 150 ms | **missed by about 1.2x** (median 176 ms). Split: request→`open_window` 1 to 3 ms, platform window 31 to 87 ms (later windows 31 ms), `Workspace::new` 2 to 9 ms, to first frame 70 to 140 ms (later windows 55 ms). The 935 ms sample stalled 700 ms between the request and `open_window`, not reproduced in three reruns with finer trace points |
| Resident memory, C: cold scan running, one window | working set 465 to 510 MB, private 675 MB | under 1.5 GB private | met |

**C: without the service (S2c, 2026-11-22).** `DA_BENCH_DRIVE='C:\'` `host_bench_drive`, release, background-mode scan, first run:

| What | Measured | Compare |
|---|---|---|
| Cold build of `C:\`, 7,530,845 entries, 1,417 skipped | 349 s (46 s per million), user CPU about 50 s, **kernel CPU about 1,000 s** | `X:\`: 52 s for 6M (8.8 s per million) |
| Save / load | 360 ms (523 MB file) / 475 ms | about 63 ms per million |
| Refresh by folder time, nothing changed | 118 s | |
| Catch-up (`refresh_checked`), two runs | 111 s, 91 s | `X:\` warm 4.5 s |
| `refresh_dirty`, 1 folder | wall 2.9 to 3.7 s, CPU 4.0 to 4.6 s | `X:\` 1.5 s at 5.4M |
| Foreground walk, warm cache, `C:\Windows` (416k entries), 1 / 4 / 8 / 23 threads | 25 to 30 s / 6.8 to 9.3 s / 4.8 to 5.2 s / 4.0 to 5.3 s | `X:\Documents` (5.2M), 1 / 23 threads: 69 to 72 s / 24 to 26 s |

Cause: per entry, C: costs 4 to 5 times what X: costs at every thread count (`C:\Windows` 60 µs per entry on one thread, `X:\Documents` 13 µs), and the time is almost all kernel CPU. More threads help on both drives, so this is not contention in our pool; it is the system volume's filter stack (Defender real-time protection is on; the minifilter list needs elevation to read). Our code makes one `FindNextFile` pass per folder and no extra call per entry. The fix is not in the walk: it is the USN service (X3 S4), which reads the MFT instead and does not go through per-entry enumeration. **Needs Julian, elevated:** the USN rows below for C:, then the app's C: build with the service on. `DISK_ATLAS_SCAN_WORKERS=<n>` (1 to 64) fixes the walk's thread count for measurements like these.

A window opened in the resident process starts no index work: the trace shows only the builds queued at start ("listed at start"). The first-window miss is the case right after sign-in: Win+E pressed before any window was ever open in the process.

Commands (from the worktree, one at a time):

```
cargo test -p disk-atlas-lib --release --lib search_bench_1m -- --ignored --nocapture --test-threads=1
cargo test -p disk-atlas-lib --release --lib search_bench_5m -- --ignored --nocapture --test-threads=1
DA_BENCH_FOLDER='C:\Users\Julian\Downloads' cargo test -p disk-atlas-lib --release --lib host_bench_scoped -- --ignored --nocapture --test-threads=1
DA_BENCH_DRIVE='X:\' cargo test -p disk-atlas-lib --release --lib host_bench_drive -- --ignored --nocapture --test-threads=1
```

### Index service, USN (X3 S4, 2026-11-21)

The USN rows need an **elevated** shell (`\\.\C:` opens only for administrators), so the lane sessions could not run them. **Needs Julian, elevated.** The test is `crates/lib/src/usn/tests.rs::usn_enumerate_drive`; it prints the three numbers below.

| What | Measured | Budget | |
|---|---|---|---|
| `FSCTL_ENUM_USN_DATA` of C: into a `UsnTree` (entries, time) | needs Julian, elevated | under the S3 host walk of the same drive (8.8 s per million on `X:\`) | |
| `build_scan` of that tree into an `Index` | needs Julian, elevated | under 5 s per million (synthetic build: 0.18 s per million) | |
| `FSCTL_READ_USN_JOURNAL` from the current USN (changes, time) | needs Julian, elevated | well under the service's 2 s poll | |

Fixed bounds in the code, not timings: the app waits at most 300 ms for the pipe (`index_service.rs`, `PIPE_WAIT`), then 5 s per read for `Hello` and `Volumes` and 30 s per read for `Snapshot` and `Changes`, after which `CancelIoEx` ends the read and the S3 path runs. The service polls each journal every 2 s.

The enumeration time also decides the open sizes question (USN records carry no file sizes, so `kind_totals` returns `None` for a service-built index): if enumeration plus a lazy `stat` per file stays near the host walk, the service fills sizes; otherwise the app's refresh does.

Command (elevated PowerShell, in the worktree, release for comparable numbers):

```
$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib --release --lib usn_enumerate_drive -- --ignored --nocapture --test-threads=1
```

## Build settings to adopt in M0

- Release: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`. Keep unwinding so a parser bug in one volume cannot take the app down.
- Development: optimize dependencies (`[profile.dev.package."*"] opt-level = 3`) so GPUI is usable in debug builds.

## Proving it

- `criterion` benchmarks in `crates/lib/benches` for: B-tree leaf iteration, directory listing, index build, query over a synthetic million-name index, UDIF chunk reads.
- `tracing` spans around every user-visible operation, with a debug overlay or log line showing the last operation's time.
- A change that claims a speedup reports before and after numbers from the same machine.

### APFS writing (Y3 A7, 2026-11-30)

Release build, WSL ext4, sparse copies of the A3 images, `atlas-apfs` `write::timing` (`cargo test --release --lib write::timing -- --ignored --nocapture`, images in `ATLAS_APFS_TIME_IMGS`). Open for writing: 0.1 ms (64 MiB, 1 GiB), 0.2 ms (20 GiB), 0.7 ms (2 TiB), 3.5 ms (8 TiB). 300 small files in one batch: 22 to 55 ms. The same 300 with the folder listed after each file: 7.1 to 10.7 ms a file (every listing first commits one checkpoint; fsync-bound, the medium here is ext4 on a WSL disk). A settled listing: 0.2 to 0.4 ms. The space manager's block loops (re-run 2026-12-01, 1 GiB to 8 TiB): a 256 MiB file written in 166 to 415 ms and removed (one commit included) in 51 to 68 ms, no growth with container size on removal; the checker 4 ms (1 GiB) to 2.6 s (8 TiB). Not measured: a real USB disk. Details: `design/y3-apfs-write.md` "Changes during build", A7.
