# Lane S progress (X2: system and reach)

Branch `lane-s-system`, worktree `.worktrees/lane-s`. Spec: `design/x2-look-reach-preview.md` §3.

## Asks for lane S (from other lanes)

None yet.

## S1: the leak, the crash, the missing disk (§3.1). In progress (session 2 of 3)

### Done

- **Second Lexar (item 10): found and fixed.** Nothing dropped it. `device::list` returns all three disks (disk 0 NM790 `C:`, disk 1 NM790 `X:`, disk 2 ADATA). The sidebar hid any disk whose volumes the host mounts in full (r1's "move out" rule, `Sources::is_host_mounted`). Elevated, disk 1 (`X:` only) matched the rule and left Disks. Disk 0 stayed only because its Windows Recovery partition counted as a data volume. Not elevated, neither disk can be read, so both stayed (W3's screenshot). So the list changed with admin rights. **Julian chose (2026-11-18): Disks always lists every physical disk.** The rule, `is_host_mounted`, `host_covers_disk` and its test are removed; the locked-disk notice counts every disk that needs elevation.
- `tools/memwatch/memwatch.ps1`: samples one process once a second (private bytes, working set, handles, threads, GPU dedicated and shared, system commit %) into a CSV, and prints first, peak and last for each column. `powershell.exe -File tools/memwatch/memwatch.ps1 -ProcId <pid> -Out shots/mem.csv`.

### Findings so far (not yet measured)

- **Quit timeout: cause found.** GPUI 0.2.2 gives all `on_app_quit` futures together `SHUTDOWN_TIMEOUT` = 100 ms (`gpui/src/app.rs:56`, `:713`), then logs `timed out waiting on app_will_quit` and goes on. `Sizes::save_unsaved` (`state/sizes.rs:1278`) serialises every unsaved host size table at quit. After a whole-drive walk (475k items) one table cannot be written in 100 ms, so the save is cut off and the log line appears. Fix for session 2: save each host table in the background when it settles (debounced, after the walk finishes and after later updates), so quit only flushes settings. Also check that `saved_sizes::save` writes to a temp file and renames, so a cut-off write never leaves a torn file. 500 ms per task is not possible without patching GPUI; the 100 ms is GPUI's.
- **Image caches are bounded and free their textures**: thumbnails (512 entries / 48 MB, `cx.drop_image` on evict), Quick Look and the model view drop theirs; the shell and cloud icons are a fixed few. `ChunkCache` is 256 MB. `MetaCache` is capped at 2M records (up to about 0.5–1 GB at the 255-byte text cap: worth a smaller cap in the budget).
- A lead that turned out wrong: raw volumes on the Lexars are not eagerly indexed, because there is no NTFS reader (they show as unsupported). The 475k items came from a host-root index.

### Session 2 (2026-11-18)

- **Quit fixed** (`420dd64`): host size tables save when they settle (`saved_sizes::save_at`: 5 s quiet, at least 60 s apart, at most 5 min after the first unsaved change), and quit no longer saves them, so GPUI's 100 ms quit budget only holds the settings flush. Writes already went through `.tmp` + rename. Measured: Alt+F4 to exit in 1.1 s, no timeout. Test: `saves_wait_for_quiet_within_the_gap_and_the_cap`.
- **Measured** (table in `performance.md` › "Memory (X2 S1, Y12)"). Idle 99 MB (157 MB with folder sizes, from `C:`'s 96.7 MB saved size tree). Searching Home builds an index of **4.77M entries = 361 MB** (79.4 B/entry, on budget), build peak 1.38x, all returned on drop (`index_mem` example). GPU memory flat at 26.5 MB.
- **The "leak" is not a leak**: the 475k in the spec was likely 4.75M. Each searched place's index stays in `Search::indexes` for the whole session at ~80 B/entry, so Home + `C:\` + `X:\` can hold well over 1 GB, plus the size trees. That is what Windows flagged (RADAR_PRE_LEAK watches commit growth). The fix (an index budget with eviction) belongs in `state/search.rs`, which P7 rewrites: written as an ask for P below.
- Driving the app: `WScript.Shell.SendKeys` lost keys (Ctrl+L typed into the list). `tools/screenshot/shot.ps1 key|type -ProcId` works. Driver script: `scratchpad/drive2.ps1` (not kept; it is short: launch, memwatch, `shot.ps1 key ctrl+f`, `type`, waits, Alt+F4).

### Left for session 3

1. Measure a big picture folder in icon view (`C:\Users\Julian\Pictures\Lumen Library\derivatives\faces`, 8,792 images) and Quick Look stepping through 40 of them: private bytes and GPU memory, and whether they come back down. Navigate with `shot.ps1 key ctrl+l` then `type`.
2. Measure two places indexed in one session (Home, then `X:\`) to confirm the indexes add up.
3. Caps for every cache the spec names, written next to each (rule 5) and into `performance.md`: thumbnails (512 / 48 MB, already), Quick Look (`PREVIEW_CACHE` 8), `ChunkCache` 256 MB, `MetaCache` 2M records (lower it: suggest 500k), host size trees (one per drive). The search index budget is P's ask.
4. Hypothesis 4 (elevated: helper, keyboard hook agent) only if the measurements do not explain the crashes of CPM and Seelen UI.

### Asks for lane P (from S1)

- **P7: an index memory budget.** `Search::indexes` keeps every built index for the session at ~80 B/entry (Home alone: 4.77M entries, 361 MB). Add a budget (suggest 768 MB of `Index::heap_bytes` across ready indexes), evicting the least recently searched index that is not the current source's; an evicted host index goes back to `Absent` and rebuilds on the next search (or loads, once P7 persists host indexes). Drop `LastSearch` with the evicted index. Record the cap in `performance.md` › "Memory".

### Hand-check for Julian

- Quit after a long session (a whole drive measured): the window closes at once and the log has no `timed out waiting on app_will_quit`.

- Sidebar › Disks lists both Lexar NM790s and the ADATA, elevated and not, each Lexar with its letter in the detail column.
