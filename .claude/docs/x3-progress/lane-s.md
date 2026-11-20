# Lane S progress (Opus lead)

## Asks from other lanes (unsafe reviews)

None yet (2026-11-20: no `x3-progress` file in lanes L, P or F).

## S1: the freeze, the quit timeout, `X:\da_shot` (spec §3.1, items 8 and 19)

### Session 1 (2026-11-20): investigation, part done, stopped at the Opus context budget

**Done**

- `tools/window-probe/probe.ps1`: lists every window a process owns (top-level, child, message-only) per thread, sends each `WM_NULL` with `SendMessageTimeout` and reports `NO ANSWER` / `IsHungAppWindow`. `-Watch <s> -Every <s>` repeats and prints failures and new windows. Run with `powershell.exe -File <abs path>`; it works on any process (used on Seelen too).
- **Quit timeout: already fixed, now verified.** The real log line is `timed out waiting on app_will_quit` (gpui `app.rs:716`; the spec's "app_windows" is a misquote). All four in Julian's log are from 2026-11-17/18, before `825b85b` (X2 S1 moved folder-size saves off `on_app_quit`; the only quit handler left is `Settings::flush`, which is synchronous and Ready on first poll, so GPUI's 100 ms cannot trip). Two quits of this build (debug, `X:\` open, and after Quick Look of HTML and PDF): exit in about 100 ms, nothing logged.
- **`X:\da_shot`**: the hand-made R14 folder-size test tree (no code or tool references it: `big/`, `medium/`, `small/`, `locked/` with only `f*.bin`, plus `notes.txt` = "hello"; 90,053 files, 111 MB; the deny rule is gone). The harness refuses to delete it ("system path protected"), as in R14. **Julian deletes it by hand.** No tool writes there, so there is nothing to redirect; the rule for future sessions: test trees go under the session scratchpad or `target/`.

**Findings on the freeze (not yet a cause)**

1. `trash` 5.3.0 on Windows defaults to `coinit_apartmentthreaded` and keeps a thread-local `CoInitializeEx(STA)` that is never undone. A standalone repro (thread calls `trash::delete` or `trash::os_limited::list`, then idles like a pool thread) leaves an `OleMainThreadWndClass` window that **never answers** (probe: `NO ANSWER`). Any cross-apartment COM call into that apartment would block its caller until our process exits, which is the shape of Julian's symptom. Our `platform/shell.rs` does the same (thread-local STA `ComGuard`) for thumbnails, icons, WIC decode, known folders and Quick access on background threads.
2. In the real app the same delete did not leave a stuck window: GPUI's Windows executor runs on the WinRT thread pool (`ThreadPool::RunWithPriorityAsync`), and after Recycle and Shift+Delete the probe saw only windows that answer. So (1) is real but not reproduced in-app.
3. Ruled out: GPUI clipboard (immediate `SetClipboardData`, no owner window, no delayed rendering; our file copy uses an internal clipboard); the global-shortcut low-level hook (posts only; its thread pumps); the preview-handler and HTML-webview threads (both pump `GetMessage`; their windows go away when Quick Look closes); no `SetWinEventHook`, `AttachThreadInput`, broadcasts or `SetParent`.
4. Seelen UI 2.8.10 runs here (CPM does not). Its thread with a `WorkerW` window is flagged `IsHungAppWindow` with Disk Atlas running **and after it exits**: that is Seelen's own, not ours. No other Seelen window failed during a minute on `X:\` (folder-size walks, peak ~7 of 24 cores, 220 MB).
5. Minor: the UI thread does not pump for about 3 s at launch (the platform message window misses a 200 ms `WM_NULL` before the main window exists). Not reachable by broadcasts; note for S3/S2 startup work.

**Left for session 2**

1. Plain fix for (1), whether or not it is the freeze: `platform::com_thread::run(f)` runs `f` on a scoped short-lived thread on Windows (direct call elsewhere); thread exit undoes the apartment and destroys its windows. Wrap every `trash` call (`ops/mod.rs` `trash`, `settle_target` Replace; `state/recycle.rs` `load`, `restore`, `purge`, `empty`; `ops/undo.rs` `restore`) and the background entry points of `shell.rs` (`thumbnail`, `icon`, `decode_image`, `known_folder`, `quick_access`, `set_wallpaper`; not `share`, `open_with`, `drag_out`, which run on the UI thread). Two tests: the closure's value and a panic come back through `run`. Probe again after Recycle, Recycle Bin view, restore, empty.
2. The probe runs not done yet: copy and move (`transfers.rs`), device plug (WPD and iPhone), the Recycle Bin view, an hour idle with Seelen watched (`-Watch 3600 -Every 5 -TimeoutMs 1000` on both processes). Use a release build.
3. **Ask Julian** (one message): what CPM is (name or link), and what he was doing right before each freeze, if he remembers. Without CPM here, a clipboard or drag-and-drop interaction cannot be tested against it.
4. Record cause and rule in `architecture.md` threading once found; the rule so far: no background thread keeps an STA apartment or a window after its job; work that needs one runs on a short-lived thread or a thread that pumps.

**Julian's items addressed**: 8 (freeze: investigation, quit timeout verified fixed), 19 (`X:\da_shot`: identified; he deletes it by hand).

### Session 2 (2026-11-20): the plain fix, stopped at the Opus context budget

No asks from lanes L, P or F (no `unsafe` waiting).

**Done**

- `6477ce3`: `platform::com_thread::run(f)` (scoped `com-worker` thread on Windows, direct call elsewhere; a panic comes back through `run`; falls back to a direct call if the spawn fails). It wraps every `trash` call (`ops::trash`, `settle_target` Replace, `state/recycle.rs` load, restore, purge, empty, `ops/undo.rs` restore) and the background shell entry points (`thumbnail`, `icon`, `decode_image`, `known_folder`, `quick_access`, `set_wallpaper`). Built by sonnet-builder, reviewed by the lead. Two tests. Clippy is clean.
- The rule is in `architecture.md` › Threading (item 4 of session 1's list: done; the cause line stays open until the freeze is reproduced).
- A manual check, `com_thread::tests::idle_thread_after_trash_list` (`#[ignore]`): `cargo test -p disk-atlas idle_thread -- --ignored --nocapture`, with `DA_PROBE_DIRECT=1` for the unfixed path, then `probe.ps1 -ProcId <pid>`. It lists the bin, recycles one temp file of its own and idles 60 s.

**Surprising**: the check does **not** reproduce session 1's stuck window, with or without `run`. After `list` alone there is no window at all. After `list` + `delete` there is one `OleMainThreadWndClass`, on a thread that is not the idle one, and it answers in 0 ms in both modes (the shell runs its own pumping thread). Session 1's `NO ANSWER` repro must have differed (its program is gone with the old scratchpad). So the fix is good practice but is **not proven** to be the freeze. The freeze cause stays open.

**Left for session 3**

1. In-app probe runs on the release build (built: `target/release/disk-atlas.exe`): Recycle, the Recycle Bin view, restore, empty, copy and move (`transfers.rs`), device plug (WPD and iPhone), then an hour idle with Seelen (`-Watch 3600 -Every 5 -TimeoutMs 1000` on both processes). Look for `NO ANSWER` on any window of ours.
2. Julian's answer about CPM (asked in the session 2 hand-off). If CPM is a clipboard manager, test copy (Ctrl+C on files, which uses an internal clipboard) and drag-out (`drag_out`, OLE `DoDragDrop` on the UI thread) against it.
3. If nothing in 1 hangs: record in `architecture.md` that the cause was not reproduced and what was ruled out. Close S1 for Julian's end check: he watches for the freeze in normal use.
