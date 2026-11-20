# Lane S progress (Opus lead)

## Asks from other lanes (unsafe reviews)

Session 3 (2026-11-20), all three **accepted**, no fixes:

- L1 `platform/window_drag.rs` (`ReleaseCapture`, `PostMessageW`): accepted (already on `dev`).
- L2 `platform/shell.rs::win::extension_icon` (`SHGetFileInfoW`, `SHGetImageList`, `IImageList::GetIcon`, `GetIconInfo`): accepted; the extension is validated, `Icon`/`Bitmap` own every handle. Lane L may fast-forward. **Note for whichever of L2 or S lands second:** wrap the public `shell::extension_icon` in `com_thread::run` like `icon` (S1's rule; it runs on a background thread through `ensure_com`).
- F1 `lib/io/device/volumes.rs` (volume enumeration, `GetVolumeInformationW`, `ShellExecuteW`): accepted; loops bounded, the find handle closed once, `needed` clamped to the buffer. Notes, not blockers: the app should call `unlock_bitlocker` off the UI thread and inside `com_thread::run` (ShellExecute may load shell extensions); the ACCESS_DENIED-means-Locked weakness is already recorded by F. Lane F may fast-forward.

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

### Session 3 (2026-11-20): first capture of the freeze, stopped at the Opus context budget

**Julian on CPM**: his own Tauri app (Coding Project Manager, `X:\...\Desktop-Apps\Tauri\coding-project-manager-rs`, installed in `%LOCALAPPDATA%\Coding Project Manager`). Not a clipboard tool. Its source only reads other windows' cached captions (`coding_tracker.rs`: `EnumWindows` + `GetWindowTextW`, no cross-process messages), so it cannot block on a window of ours that way.

**Run**: release build (session 2's, with `com_thread`) open on `X:\`, `probe.ps1 -Watch 1200 -Every 5 -TimeoutMs 1000` on Disk Atlas, CPM and Seelen from 12:54:27. Logs: `target/probe/{da,cpm,seelen}.log` (keep them).

**Captured**: Julian used Quick Look in Disk Atlas between 13:02:58 and 13:03:58 (about eight Quick Look windows; two new threads 105772 and 60668 with `temp_d3d_window_4039785` windows; a new `OLEChannelWnd` thread 67540 at 13:03:23). Then:
- **CPM's UI thread (118400) hung** from 13:03:59 to about 13:05:00: every window on it `NO ANSWER`, `IsHungAppWindow` true (WRY_WEBVIEW, Chrome_WidgetWin_0, Tao, CicMarshalWnd, OleMainThreadWndClass). It recovered on its own about 1 minute later, with Disk Atlas still running.
- **Seelen's UI thread (30712) hung in the same minute** (13:04:26 to 13:04:44 failures: its `Tauri Window` flyouts and tooltip, WRY_WEBVIEW, Chrome_WidgetWin_0), plus one of its `OLEChannelWnd` threads.
- **Every window of ours answered throughout** (the one `NO ANSWER` at 13:03:28 is a Quick Look window being destroyed, thread id 0).

So the spec's hypothesis (one of our windows stops pumping) is **not** what this capture shows. Two WebView2 apps hung together right after Quick Look work in our process. Leading guesses, untested: GPU or DirectComposition contention from our Quick Look renderers (the D3D temp windows: video, 3D or PDF) that stalls WebView2 composition in other apps; or our own HTML Quick Look's WebView2 instance. A coincidence is not ruled out.

**Left for session 4 (still S1)**

1. Ask Julian what he opened in Quick Look around 13:03 (file types), and whether he saw CPM or Seelen freeze then.
2. Read the Disk Atlas log for 13:02:50 to 13:05:00 to see what Quick Look rendered.
3. Reproduce: probe CPM and Seelen (`-Watch 300 -Every 2`) while opening each Quick Look kind in turn (image, video, PDF, 3D, HTML, Office through the preview handler); find which kind hangs them. Then trace it (GPU busy, a `D3D11` device created per preview, WebView2 environment) and fix at the cause.
4. Then record cause and rule in `architecture.md` threading.

**Julian's items addressed**: 8 (freeze: first capture; cause narrowed to Quick Look work, not a hung window of ours).
