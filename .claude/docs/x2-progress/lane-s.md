# Lane S progress (X2: system and reach)

Branch `lane-s-system`, worktree `.worktrees/lane-s`. Spec: `design/x2-look-reach-preview.md` §3.

## Asks for lane S (from other lanes)

None yet.

## S1: the leak, the crash, the missing disk (§3.1). In progress (session 1 of 2)

### Done

- **Second Lexar (item 10): found and fixed.** Nothing dropped it. `device::list` returns all three disks (disk 0 NM790 `C:`, disk 1 NM790 `X:`, disk 2 ADATA). The sidebar hid any disk whose volumes the host mounts in full (r1's "move out" rule, `Sources::is_host_mounted`). Elevated, disk 1 (`X:` only) matched the rule and left Disks. Disk 0 stayed only because its Windows Recovery partition counted as a data volume. Not elevated, neither disk can be read, so both stayed (W3's screenshot). So the list changed with admin rights. **Julian chose (2026-11-18): Disks always lists every physical disk.** The rule, `is_host_mounted`, `host_covers_disk` and its test are removed; the locked-disk notice counts every disk that needs elevation.
- `tools/memwatch/memwatch.ps1`: samples one process once a second (private bytes, working set, handles, threads, GPU dedicated and shared, system commit %) into a CSV, and prints first, peak and last for each column. `powershell.exe -File tools/memwatch/memwatch.ps1 -ProcId <pid> -Out shots/mem.csv`.

### Findings so far (not yet measured)

- **Quit timeout: cause found.** GPUI 0.2.2 gives all `on_app_quit` futures together `SHUTDOWN_TIMEOUT` = 100 ms (`gpui/src/app.rs:56`, `:713`), then logs `timed out waiting on app_will_quit` and goes on. `Sizes::save_unsaved` (`state/sizes.rs:1278`) serialises every unsaved host size table at quit. After a whole-drive walk (475k items) one table cannot be written in 100 ms, so the save is cut off and the log line appears. Fix for session 2: save each host table in the background when it settles (debounced, after the walk finishes and after later updates), so quit only flushes settings. Also check that `saved_sizes::save` writes to a temp file and renames, so a cut-off write never leaves a torn file. 500 ms per task is not possible without patching GPUI; the 100 ms is GPUI's.
- **Image caches are bounded and free their textures**: thumbnails (512 entries / 48 MB, `cx.drop_image` on evict), Quick Look and the model view drop theirs; the shell and cloud icons are a fixed few. `ChunkCache` is 256 MB. `MetaCache` is capped at 2M records (up to about 0.5–1 GB at the 255-byte text cap: worth a smaller cap in the budget).
- A lead that turned out wrong: raw volumes on the Lexars are not eagerly indexed, because there is no NTFS reader (they show as unsupported). The 475k items came from a host-root index.

### Left for session 2

1. Bounded quit: background size saves as above; settings flush stays.
2. Measure with `memwatch.ps1`, in a release build: idle; indexing `C:` (search on the host root); a big picture folder in icon view; Quick Look open. Record the peaks. Things to watch: does private bytes come back down after the index finishes (the walker's buffers, `Search::indexes` keeping every index for the session, `LastSearch` holding hits)? Does GPU memory grow while scrolling icons?
3. Write the measured budget into `performance.md` (Y12) and a cap for every cache this spec names.
4. Hypothesis 4 (elevated: helper, keyboard hook agent) only if 1 to 3 do not explain the crash of CPM and Seelen UI.

### Hand-check for Julian

- Sidebar › Disks lists both Lexar NM790s and the ADATA, elevated and not, each Lexar with its letter in the detail column.
