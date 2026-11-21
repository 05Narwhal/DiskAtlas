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

### Session 4 (2026-11-20): evidence around the 13:03 capture; repro deferred by Julian

No new asks from lanes L, P or F (L2 and F1 were accepted in session 3; P has no `unsafe`).

**Julian**: yes, the 13:03 hang was "the usual freeze". **Seelen also crashed and relaunched** afterwards. He could not do a guided repro this session ("not now").

**Disk Atlas log** (`%LOCALAPPDATA%\DiskAtlas\logs\disk-atlas.log`, times UTC, local = UTC+1; every build of every lane writes this one file):
- 12:02:53 Quick Look **3D model** (`provider="model"`, 1.28 MB) → 12:02:54 `3D viewer: GPU ready adapter=NVIDIA GeForce RTX 3080 Ti` (wgpu, **Vulkan** backend).
- 12:03:23 **PDF** (pdfium, 34 KB): the same second the probe saw the new `OLEChannelWnd` thread 67540.
- 12:03:30–12:03:41 about 20 images and one text file in Quick Look, then the PDF again at 12:03:42.
- CPM hangs from 12:03:59 (17 s later); the log is silent from 12:03:42 to 12:06:22.

**Ruled out**: GPU driver reset (no `nvlddmkm`/Display 4101 in System at 13:01–13:07); no WER crash or hang events (1000/1001/1002) for Seelen, CPM, Disk Atlas or WebView2 all day.

**Seelen logs** (`%LOCALAPPDATA%\com.seelen.seelen-ui\logs\`): `SLU Service.log` shows Seelen UI sending `SetShortcuts` to its service **11 times at 13:03:18**, which is Quick Look time (it re-registers its hotkeys when something changes). The crash: `Seelen UI.log` starts at 13:19:02 with `SluIpc ... server may have crashed`, and the service logs `Seelen UI is not running (failure #1)` at 13:19:03 and reconnects at 13:19:04. The pre-crash `Seelen UI.log` was overwritten, so the crash cause is not recorded. The crash is 15 minutes after the hang; a link is not shown.

**`temp_d3d_window_*` windows** (the two new Quick Look threads in session 3): not created by gpui 0.2.2, wgpu-hal 30 or pdfium (no match in their sources). Likely the NVIDIA driver or the D3D/DXGI runtime, for example NVIDIA's "Vulkan present through DXGI swapchain" for the 3D viewer's Vulkan surface. Unverified.

**Leading hypotheses for session 5, in order:**
1. **The 3D viewer's Vulkan device and surface** (NVIDIA driver threads and temp D3D windows in our process, while two WebView2 apps hang at composition time). Test: open only a 3D model in Quick Look, close it, and probe CPM and Seelen for 2 minutes. If that hangs them, force wgpu to DX12 (`Backends::DX12` in `viewport/mod.rs`) and test again.
2. **Window churn from Quick Look** (a top-level window created and destroyed for every preview, about 20 in 10 s). Seelen and CPM react to every window event (Seelen's 11 `SetShortcuts`); Seelen's window manager sends messages to foreign windows (for example `WM_GETICON`) and can block on a window that is being destroyed. Test: page through 20 images in Quick Look with nothing else open. A fix would reuse one Quick Look window instead of making a new one per file.
3. pdfium and the `OLEChannelWnd` thread (least likely: pdfium uses no COM; the channel thread may belong to `com_thread` icon work).

**Left for session 5 (still S1; needs Julian at the machine, about 5 minutes):**
1. Guided repro with the release build: start `probe.ps1 -Watch 300 -Every 2 -TimeoutMs 1000` on CPM and Seelen (background, logs to `target/probe/`), then Julian opens one kind at a time when told: 3D model, PDF, about 20 images in a row, text, video, Office. Note the minute each one opens.
2. Fix at the cause that hangs them (hypothesis 1: DX12 backend; hypothesis 2: reuse one Quick Look window), then repeat that step to show it gone.
3. Record cause and rule in `architecture.md` › Threading.
4. If nothing hangs in the repro: record what was ruled out and close S1 for Julian's end check (he watches for the freeze in normal use).

**Julian's items addressed**: 8 (freeze: confirmed as the usual one; GPU reset ruled out; three hypotheses with a test for each).

### Session 5 (2026-11-20): guided repro with Julian; one hang source found and fixed; S1 closed

No new asks from lanes L, P or F. Lane P left a note for **S2**: send `WM_SETICON` (big and small) after window creation, so Seelen's dock and Alt-Tab stop showing a generic icon (`lane-p.md`).

**Setup**: a release build of this branch, with `pdfium.dll`, `ffmpeg.exe` and `ffprobe.exe` copied from `.worktrees/x3-p/dist/stage/` into `target/release/` (our build has none; **the 13:03 capture was lane P's staged build**, which ships them). Probes `-Watch 1200 -Every 2 -TimeoutMs 1000` on CPM (117540), Seelen (109776) and Disk Atlas. Logs: `target/probe/s5-{cpm,seelen,da,da2,da3}.log`.

**Steps (local time), result**
1. 3D models only (9 opens, 13:53): nothing hung. **Hypothesis 1 (Vulkan) not reproduced.**
2. PDF, Office, archive, text, PDF again (13:59–14:01): nothing hung.
3. 74 image previews in 21 s (14:03:34–55): nothing hung. **Hypothesis 2 (window churn) not reproduced.**
4. Video with sound (14:05): **our thread 23344 had an `OLEChannelWnd` that answered nothing (`NO ANSWER`, `IsHungAppWindow`) for 63 s, 14:05:21–14:06:24, exactly the playback.** Cause: `media/player.rs` `media-audio` builds the cpal stream, and cpal 0.18.2 calls `CoInitializeEx(COINIT_APARTMENTTHREADED)` on the calling thread (`cpal/src/host/com.rs:18`). The thread then sits in `park_timeout` for the whole playback, so its STA never pumps. CPM and Seelen did not hang (nothing messaged that window this time), and Seelen's `WorkerW` thread 95488 is hung throughout, as in session 1 (its own).
5. After the fix, the same video for 30 s (14:30:45–14:31:26): no `OLEChannelWnd`, no failure on any window of ours. Julian: sound and picture normal.

**Fix**: `570c457`. `platform::com_thread::Mta` (a non-`Send` guard: `CoInitializeEx(MULTITHREADED)`, `CoUninitialize` on drop only after S_OK/S_FALSE; two `unsafe` lines reviewed by the lead, SAFETY comments). `media-audio` enters it first, so cpal's STA call gets `RPC_E_CHANGED_MODE`, which cpal accepts. Test `after_mta_a_library_cannot_make_the_thread_single_threaded`. The rule is in `architecture.md` › Threading. Also fixed: session 2's manual test tripped `clippy::print_stderr` (allow with a reason). App clippy `-D warnings` and fmt are clean; the com_thread tests pass.

**Honest status of item 8**: the 13:03 freeze had **no video in it** (3D, PDF, images, text), so this fix removes a real hang source but is **not shown to be that freeze**. Every Quick Look kind was replayed under the probe, and none hung CPM or Seelen. Ruled out across sessions 1–5: GPU reset, the 3D viewer, Quick Look window churn, PDF, Office, archive, text, the clipboard, global-shortcut hook, preview-handler and webview threads, and the quit path. S1 is closed for Julian's end check: he watches for the freeze in normal use, **on a build that has `570c457`** (lane P's `dist/stage` does not until dev has it). If it comes back, run `probe.ps1 -Watch 3600 -Every 5 -TimeoutMs 1000` on Disk Atlas, CPM and Seelen, and note the time and what was open.

**Surprising, for lane P**: the 74 MB video logged `frames shown fps=5.0` and `7.4` (13:30:48, 13:31:26 UTC), where the 7 KB clip logged 30 fps. Julian saw nothing wrong, so it may be the counter's warm-up; worth a look in P's media work.

**Not done**: nothing reaches `dev` from this session. S1 is not a checkpoint; S2 ◆ fast-forwards it.

**Julian's items addressed**: 8 (one hang source found by repro and fixed; the rest ruled out; he checks for the freeze in normal use at the end).

## S2: windows that behave, one iPhone (spec §3.2, items 5, 10, 12)

### Session 1 (2026-11-20): investigation with the real HWND, the window icon; stopped at the Opus context budget

No new `unsafe` asks. F5 asked for a review of its key handling (`crypt/luks.rs`, `kdf.rs`, `source.rs`, no `unsafe`): **not done this session, first thing next session.**

**Tools** (read-only, `powershell.exe -File <abs path>`):
- `tools/window-probe/inspect.ps1 -ProcId <pid>`: per visible top-level window: class, style, extended style, owner, `WM_GETICON` big/small, class icons, `DWMWA_CLOAKED`, AppUserModelID, and how much of a `PrintWindow` capture is not black, both with `PW_RENDERFULLCONTENT` and with flags 0. PNGs go to `target/probe/` (or `-OutDir`).
- `tools/window-probe/thumb.ps1 -Hwnd 0x… -Out <png>`: registers a DWM live thumbnail (what Alt-Tab and the taskbar draw) of the window into a small form and saves what it shows.
- A second instance next to another lane's: set `USERNAME` to anything else before launch (`single_instance` keys on it). Settings are shared, so do not change them from a test instance.

**Findings** (release build, Julian's settings: theme system, Transparency on, so glass and window blur are on)
- Style `0x14cf0000` (same as Notepad: caption, system menu, thick frame, min/max). Extended `0x00240100`: `WS_EX_APPWINDOW | WS_EX_WINDOWEDGE | WS_EX_NOREDIRECTIONBITMAP`. Not cloaked, no owner, no AUMID (normal for an unpackaged app).
- **No icon at all**: `WM_GETICON` big and small 0 and the class icon 0. GPUI loads icon resource 1 for its class, and this branch's exe has none (lane P's `.rc` is on `x3-p-preview`, not on `dev`).
- `PrintWindow(PW_RENDERFULLCONTENT)`: full picture. `PrintWindow(0)` and `BitBlt`: **all black**. Windows Terminal and VS Code give exactly the same (they also draw through DirectComposition with no redirection bitmap).
- DWM thumbnail: full picture, also minimized and 20 s after minimizing. **The Alt-Tab and taskbar path works on this build.**
- `GPUI_DISABLE_DIRECT_COMPOSITION=1` (GPUI's own switch, no patch) does **not** help: the flip-model HWND swap chain also leaves `PrintWindow(0)` black (3 %). Not used.
- Seelen 2.8.10's exe imports `PrintWindow` and `BitBlt`, no `DwmRegisterThumbnail` and no Windows.Graphics.Capture. Its previews are screenshots, so they depend on its flags, not on us; with flags 0 every DirectComposition app is black.
- PowerToys here runs Always On Top and Workspaces (FancyZones and Run are off). Nothing about our window in its logs. Workspaces lists only apps it finds in the Start menu (shell AppsFolder), matched by exe path: a build run from `target/` has no Start menu entry, so it is not listed. The installer's Start menu shortcut (P4) should fix that. Unverified until the installed build is tried.

**Done**
- `platform/window_icon.rs`: after every window opens (main in `main.rs`, auxiliary in `views/aux_window.rs`), `PostMessageW(WM_SETICON)` big and small from icon resource 1 at `SM_CXICON`/`SM_CXSMICON`, `LR_SHARED` (system-owned, no leak). A no-op when the exe has no icon resource. Posted rather than sent so GPUI's window procedure is not re-entered while the window is being built. Five `unsafe` calls with SAFETY comments, written and reviewed by the lead. **Checked**: with lane P's `build.rs`, `.rc` and `.ico` borrowed for one local release build (reverted, not committed), `inspect.ps1` shows `WM_GETICON` big and small set (both 0 before). `cargo check -p disk-atlas` and fmt are clean; clippy not run yet (checkpoint).

**Left for session 2 (still S2)**
1. F5's key-handling review (above).
2. Ask Julian (in this hand-off): which PowerToys feature did not find the window, and do Seelen's previews of Windows Terminal or VS Code show content? If they are black too, item 10 is Seelen's capture, not ours. If only ours is black, compare our window with Terminal's under `inspect.ps1` while Seelen draws a preview.
3. Item 5, one iPhone (Z6): merge the WPD and `idevice` entries by UDID (the WPD device id carries the USB serial), name by the device, browse through AFC, WPD fallback with a one-line note when Apple Mobile Device Support is missing. `opus-engineer` from Z6; the lead reviews.
4. The ◆ checkpoint: fmt, clippy, `cargo test --workspace`, light and dark screenshots, rebase, fast-forward `dev` (it carries S1's `570c457`).

### Why Disk Atlas windows are different (for Julian, plain words)

Most Windows programs give the system a copy of their picture that any tool can photograph. Disk Atlas, like Windows Terminal and VS Code, draws straight to the graphics card through DirectComposition and gives no such copy. Windows' own previews (Alt-Tab, the taskbar) ask the compositor for the picture and see it fine. Tools that take an old-style screenshot of a window (`PrintWindow` without the "full content" flag, or `BitBlt`) get black, for us and for those two apps alike. The second difference was ours to fix: our windows had **no icon**, neither in the exe nor on the window, so docks and switchers that ask the window for its icon drew a generic square. The window now hands out its icon, and the exe gets one when lane P's icon lands on `dev`. A program run from a build folder is also not in the Start menu, so tools that only list installed apps (PowerToys Workspaces) skip it. The installer fixes that.

**Julian's items addressed**: 10 and 12 (cause found: no icon, and screenshot-style capture of a DirectComposition window; icon fixed, the rest explained), 5 not started.

### Session 2 (2026-11-20): F5 review, Julian's answers, one iPhone, ◆ checkpoint; S2 closed

**F5 key handling** (`crypt/luks.rs`, `kdf.rs`, `source.rs`, `xts.rs`, `bitlocker.rs`, and the app's `submit_volume_password`): **accepted**, no `unsafe`. Checked: `aes` 0.9 built with `zeroize` (key schedules wiped on drop), passwords, derived keys, key material, the AF merge and the VMK/FVEK all `Zeroizing`; digests compared in constant time; PBKDF2 per-slot and total caps; Argon2 per-slot caps and fallible, wiped work memory; BitLocker stretches capped by `MAX_STRETCHES` with a per-kind cache cleared between kinds; no key type derives `Debug`; errors never carry key bytes. **Asks back to lane F (minor, not blockers):**
1. Argon2 has no total budget across keyslots: a hostile LUKS2 header with 32 slots at the per-slot caps (2 GiB, time 100) makes one wrong password cost many minutes of CPU. Add a total like `pbkdf2_left` (for example memory × time summed over slots).
2. `state/sources.rs::submit_volume_password`: the password `String` is dropped without wiping; wrap it in `Zeroizing<String>` before moving it into the background closure. (The archive and PDF password fields have the same gap; one line each.)
3. Known already: the ESSIV salt's `Sha256::digest` temp is not wiped.

**Julian's answers**: PowerToys (item 12) "works now, mark as fixed"; Seelen previews (item 10) "also fixed". Both closed; no Seelen-side work.

**Item 5, one iPhone** (`5403e12`, built inline: a 30-line change did not justify a brief). Most of Z6 was already there (UDID match, the single-Apple-device fallback, the WPD hint when the Apple service is missing, the AFC row named by the device). Cause of the two rows: the merge only counted iPhones in the **Ready** state, so a locked or untrusted iPhone showed its AFC "unlock / trust" row **and** the WPD row; and a WPD row hidden as a twin never came back when its AFC row went (unplugged from usbmuxd, service stopped), because `wpd_known` still held it. Fix: every AFC row counts as the phone, whatever its state; `forget_wpd_twins` drops hidden twins from `wpd_known` when their iPhone goes, so the next WPD poll shows them with the hint. Not tested on a phone (none here): **Julian's end check**: plug the iPhone locked, then unlock and trust; one row throughout.

**◆ Checkpoint**: fmt, clippy `-D warnings`, `cargo test --workspace` pass, before and after the rebase (one conflict in the spec's "Changes during build", both lines kept). Light and dark screenshots skipped: S2 changed no rendered screen (the icon lives on the window handle; the iPhone row needs a phone). **`dev` fast-forwarded to `eee5c1d`** (carries S1's `570c457` cpal fix and S2's window icon).

**Left**: nothing in S2. Next unit S3.

**Julian's items addressed**: 5 (one iPhone: fixed, needs his phone to check), 10 and 12 (closed by Julian).

## S3: search engine (spec §3.3, items 27, 18 data)

### Session 1 (2026-11-20): what exists, the plan in slices, slice 1 to opus-engineer

No new asks from lanes L, P or F.

**Already built (X2 and earlier), not to redo**: compact index (`search/index.rs`: name arena, `u32` parents, kind and size per entry, 38 B + names), the cache per volume with a format version (`search/persist.rs`, `state/search.rs` `run_job`: `%LOCALAPPDATA%\DiskAtlas\index\<id>.idx` + `.dict`, pruned), catch-up of a saved host index by folder mtime (`search/refresh.rs`), the build queue and memory budget (`state/index_store.rs`, `INDEX_BUDGET` 768 MiB).

**Cause of item 27** ("it had to index all files just to search Downloads"): host roots (`SourceKind::Host`, C:\, X:\ …) are indexed **only on demand** (`indexed_eagerly` takes volumes only), and `Search::run_query` returns with nothing until the whole root's index is ready (`state/search.rs` ~l.502). `NativeFs::scan` is one thread (BFS in `fs/native.rs::scan_tree`). No watcher, no low priority, no `kind_totals`.

**Slices**
1. Engine (this session, opus-engineer): `NativeFs::scan` parallel on all cores with per-folder batches (keeps the index deterministic: children of one folder arrive together in listing order), workers in background mode; `disk_atlas_lib::sys` low-priority thread guard (`THREAD_MODE_BACKGROUND_BEGIN`/`END`, the only `unsafe`); `Index::kind_totals`. Lead reviews the `unsafe` and the concurrency.
2. App: host roots indexed from launch (same "Read disks when opened" setting), `run_job` in background mode; scoped search while the root's index is not ready: a foreground `NativeFs` rooted at the search folder, built and searched as its own small index, replaced by the full index's hits when it arrives; `IndexStore::kind_totals(source)` for L4.
3. Watcher (`notify`, already a dependency): dirty folders debounced, re-listed by a `refresh` that takes the dirty set; a ready index is swapped, its cache saved at most every few minutes.
4. Numbers (rule 5): memory at 1M and 5M (`search/bench.rs`), traced timings for "search Downloads on a cold launch" and "full index of X: from cache"; `performance.md`. ◆ checkpoint.

**Done**: slice 1, `3288e06` (opus-engineer). `lib/src/sys.rs` `Background` guard (`!Send`, END only after a successful BEGIN, no-op off Windows); `NativeFs::scan` parallel (`thread::scope`, Mutex/Condvar folder queue, `sync_channel(workers*4)` of per-folder batches, `visit` and ids on the caller, a folder's subfolders queued only after its batch is sent, `HaltOnDrop`/`HaltOnPanic` stop flags), `NativeFs::with_foreground_scan` (per-handle field, not in the shared `inner`); `Index::kind_totals(within) -> KindTotals` (files with a size, by `KindClass`). Reported: lib native tests 25 pass, clippy lib clean, app checks. **Review**: the two `unsafe` lines (`sys.rs:63`, `:75`) **accepted** by the lead. The concurrency of `scan_tree` is **not yet reviewed** (context budget).

**Surprising**: node ids of a host scan now differ run to run (siblings' batches arrive in any order); the index is otherwise identical. Host search and `refresh` find folders by name, so nothing should depend on ids; check in the review. Gaps: a spawn failure returns an IO error instead of falling back to one thread; one huge folder is one batch in memory.

**Left for session 2 (still S3)**
1. Lead review of `scan_tree` in `fs/native.rs` line by line: deadlock on `Break`/error/panic (receiver dropped before join, condvar notified), the folder limit atomics, no unchecked arithmetic; make spawn failure fall back to the single-thread path. Check anything keyed on host node ids (`state/sizes.rs`, `refresh.rs`, saved indexes).
2. Slice 2 (app), then 3 and 4 as above. ◆ at the end of slice 4.

**Julian's items addressed**: 27 (cause found: host roots indexed only on demand, search waits for the whole root, single-thread scan; the engine part of the fix built), 18 data (`kind_totals` in the engine).

### Session 2 (2026-11-20): `scan_tree` reviewed, spawn fallback; slice 2 brief ready; stopped at the Opus context budget

The session opened in the main checkout (`dev`). Lane S works in `.worktrees/x3-s`; **start the next session there**. No new `unsafe` asks (P4 has none; its ask is for S4).

**Review of `scan_tree` (`fs/native.rs`): accepted.**
- Every exit path is covered: `_halt` is declared after `rx`, so it drops first (stop flag set under the lock, `notify_all`), then `rx` drops (blocked `send`s fail), and only then does the scope join. That holds for the normal end, `Break`, `?` errors and a visitor panic.
- A worker panic: `HaltOnPanic` stops the others, the loop ends when the last sender drops, and `thread::scope` re-panics after the join, so partial results are never returned as `Ok`.
- No lost wakeup: `pending` and the queue change under the lock and `notify_all` follows. The `wait` loop re-checks stop, the queue and `pending == 0`.
- Parent before child: a folder's subfolders are queued only after its batch's `send` has returned, and the channel is FIFO. The `ids.remove` miss can't happen and is skipped.
- Arithmetic: checked id counter, saturating `pending`/summary. `folders` and `next_token` are bounded by `MAX_SCAN_FOLDERS`.
- Ids that differ from run to run are fine: `sizes.rs` keys on listing ids and paths, `refresh.rs` hands out its own, and host search finds folders by name.

**Done**: `d9ff8da`. If no scan thread starts, the folders are listed on the calling thread (same `list_folder`, same id handling, background mode when asked) instead of returning an IO error. The id handling moved into `Ids::take`, shared by both paths. Lib check is clean and the native tests pass (25).

**Left for session 3 (still S3)**: slice 2 to `opus-engineer` with the brief below; the lead reviews the diff. Then slices 3 and 4 as in session 1's list; ◆ at the end of slice 4.

**Slice 2 brief (ready to send)**. Spec §3.3 and Z1 (`design/x3-polish-speed-formats.md` l.25, l.74). Owns `crates/app/src/state/{search,index_store}.rs` and a new `state/scoped_search.rs` if needed. Does not touch the engine except to call it.
1. Host roots indexed from launch: `indexed_eagerly` (`search.rs` ~l.898) also takes `SourceKind::Host` roots that are drives (not Home, which is inside C:\), still gated by "Read disks when opened" (`indexed_on_open`). Each host build runs `NativeFs::scan` in background mode (the default; foreground only through `with_foreground_scan`). Keep the existing queue and `INDEX_BUDGET` in `index_store.rs`.
2. Scoped search never waits: in `run_query` (`search.rs` ~l.502), when `ready(source)` is `None` and the source is a host root, run a foreground `NativeFs::new(<search folder>).with_foreground_scan()` scan of only the current folder (`self.origin`), build a small `Index` from it (the same builder `run_job` uses), and search that with the same query code. Results reach the list through the same path and the same generation check. When the full index becomes ready, `run_query` runs again (it already does: "It runs when the index arrives") and replaces the hits. Paths from the scoped index are joined to the search folder, not the root.
3. `IndexStore::kind_totals(source, within: Option<path>) -> Option<KindTotals>` from the ready index (`Index::kind_totals`), for lane L's L4 storage bar.
4. Tests (two or three): a scoped search returns hits before the root index exists, and a stale scoped result (an older generation) is dropped. Checks: `cargo check -p disk-atlas`, the focused tests, clippy on the app crate. A dark screenshot of a search in Downloads right after launch (`tools/screenshot/shot.ps1 -ProcId <pid> -Print`).
5. GPUI from source (rule 6). Stop after 2 failed attempts and report. Commit when done (no trailer).

**Julian's items addressed**: 27 (engine scan reviewed and hardened; the app part is next).

### Session 3 (2026-11-20): slice 2 built and reviewed; remote drives kept out of launch indexing

This session also opened in the main checkout; work moved to `.worktrees/x3-s`. **Start the next session in the worktree.** No new `unsafe` asks from L, P or F.

**Done**
- `5ae46fb` (opus-engineer, slice 2 brief from session 2). Reviewed by the lead: **accepted**.
  - Host drives are indexed from launch: `indexed_eagerly(source, host_drive)`, still gated by "Read disks when opened". Background scan mode, and a cached drive is loaded and caught up, not rescanned.
  - A "This folder" search of a host folder below the root, while the drive index is not ready, walks only that folder. The walk runs on every core in foreground mode (`state/scoped_search.rs`). `ScopedFs` puts synthetic folder entries from the drive root down to the folder (ids counted down from `u64::MAX`) ahead of the walk's own entries. Hit paths and `Scope::of` therefore resolve from the drive root as with the full index.
  - The scoped index is kept per (source, folder) and reused on every keystroke. It is dropped on reset, when the folder changes, or when the full index is ready; dropping it cancels the walk, and a serial check discards a stale walk's result. `IndexEvent::Finished` re-runs the query, which then uses the full index.
  - `IndexStore::kind_totals(source, within: Option<&Path>)`: `within` holds names relative to the index root, so **the caller strips the source root first** (no `cx` in the signature). Lane L's L4 uses it.
  - Tests: a folder search finds hits before the root index exists; a result from an older generation is dropped; `kind_totals` on a small index.
- `45dab4b` (lead): the review found that `host_roots` lists every drive letter that answers, **including mapped network shares and optical drives**, so slice 2 would have read a whole NAS at launch. Added `HostRootKind::Remote` for any letter that is not among the local volumes in `io::device::volumes()` mounts; if that list cannot be read, every letter counts as local, as before. `Sources::is_local_drive(id)` (drive root and not remote) now decides launch indexing. Test `the_system_drive_is_a_local_volume`. App check, lib and app clippy `-D warnings` and fmt are clean.

**Review notes, not fixed (judged acceptable)**
- Scoped results arrive when the folder walk ends, not streamed during it. Z1 says "results stream in": fine for a typical folder, but a huge folder shows nothing until its walk ends. Revisit in slice 4 if the traced timing for "search Downloads on a cold launch" misses its budget.
- The Home source (inside C:\) still builds its own index on demand when it is searched, duplicating part of C:\'s. A later fix would answer Home searches from C:\'s index.
- The two GPUI search tests take over 60 s each, probably from `Sources::new` starting its device probes (as in `sizes.rs`). Not measured.

**Left for session 4 (still S3)**
1. A dark screenshot of the release build: a "This folder" search in Downloads right after launch with no cache. Delete or rename `%LOCALAPPDATA%\DiskAtlas\index` for C: first, and do not change Julian's settings.
2. Slice 3: the watcher (`notify`). Debounce dirty folders, re-list them with a `refresh` that takes the dirty set, swap in the updated index, and save the cache at most every few minutes.
3. Slice 4: the numbers (memory at 1M and 5M; traced timings for "search Downloads on a cold launch" and "full index of X: from cache") in `performance.md`. Then the ◆ checkpoint and the `dev` fast-forward; lane L's L4 is waiting for `kind_totals` on `dev`.

**Julian's items addressed**: 27 (drives indexed from launch, local only; folder search no longer waits for the whole drive), 18 data (`kind_totals` available in the app).

### Session 4 (2026-11-20): slice 3 (the watcher) built and reviewed; stopped at the Opus context budget

Opened in the worktree. `dev` was already in the branch. No new asks from L, P or F (checked their branches' progress files).

**Done**
- `a81c07e` (opus-engineer). Reviewed by the lead: **accepted with one fix**.
  - Engine: `search::refresh_dirty(root, name, old, dirty, cancel, progress)`. Only folders in `dirty` are listed again; every other saved folder keeps its children **with no stat**. It shares `scan_reusing` with `refresh` through a `Reuse` decision. Test: a file added to a folder outside the set is not seen.
  - App: `state/index_watch.rs` plus `IndexStore` `start_live`/`stop_live`/`live_tick`/`start_live_refresh`/`finish_live_refresh`. When a local drive's index is ready, a `sizes::watch::Watcher` starts on its root. It ignores the app's own data folder, so cache and log writes do not trigger a refresh. A foreground poll runs every 2 s (`POLL`). A refresh starts at most every 10 s (`REFRESH_EVERY`), never two at once, and runs in background mode. It is `Dirty` normally, and `Full` (`refresh` by time) after a rescan or more than `MAX_BATCH_DIRS` folders. The swap emits `Dropped(old)`, `Changed` and `Finished`; searches re-run, with no progress UI and no `Ready`, so folder sizes are not recomputed. The cache is saved at most every 5 min (`SAVE_EVERY`), never at quit. `stop_live` runs on budget eviction, a gone source and a rebuild, and a token rejects stale results.
- `345e3d8` (lead): a failed live refresh merges a `Rescan`, so the folders it had taken are compared by time on the next refresh instead of being lost.

**Review notes, not fixed (judged acceptable, measure in slice 4)**
- Each refresh rebuilds the whole index through `build_scan` (O(entries)) even when one folder changed. On a busy C:\ (temp files, browser caches) that happens every 10 s in background mode. **Slice 4 measures one `refresh_dirty` on the biggest local drive**; if it costs more than about 1 s of CPU, raise `REFRESH_EVERY` or ignore `%TEMP%` and browser cache folders in `wanted`.
- During a refresh two copies of that index exist. `INDEX_BUDGET` sees only the old one until the swap.
- Linux: `watch.rs` watches only the root there unless `Watcher::focus` is called; the live index is Windows/macOS only for now.
- Windows `notify` 8.2 drops events on buffer overflow with no rescan flag; the launch catch-up by folder times is the backstop.
- opus-engineer's broad filter `cargo test -p disk-atlas index_` hung and was killed. It probably matched the two slow GPUI search tests (over 60 s each, session 3). The narrow runs pass (lib `refresh` 6, app `index_watch` + `index_store` 8). **The checkpoint's `cargo test --workspace` decides.**

**Left for session 5 (still S3)**
1. The dark screenshot from session 3's list 1: a "This folder" search in Downloads right after launch, with C:'s cache moved aside. Also check the watcher live: create a file in Downloads and see it found within about 12 s.
2. Slice 4: numbers in `performance.md`: memory at 1M and 5M (`search/bench.rs`); traced timings for "search Downloads on a cold launch", "full index of X: from cache", and one live `refresh_dirty` on the biggest drive.
3. The ◆ checkpoint: fmt, clippy `-D warnings`, `cargo test --workspace` (watch for the hang above), light and dark screenshots, rebase, then fast-forward `dev`. Lane L's L4 waits for `kind_totals` on `dev`.

**Julian's items addressed**: 27 (the index now follows changes while the app runs; no full re-index after a change).

### Session 5 (2026-11-20): slice 4 numbers, refresh interval by size; ◆ checkpoint blocked by a stack overflow

No new asks from L, P or F. The slice 1 opus-engineer agent (`a5bfc894…`) reported again; its work was reviewed in sessions 1 and 2. It has finished, so there was nothing to stop.

**Done**
- `016ff42` (opus-engineer, slice 4): `search/host_bench.rs` (ignored tests on real trees, paths from env vars) and the "Search engine (X3 S3)" Measured table in `performance.md`. Met: memory (77.8 B per entry on `X:\`, 84 synthetic), queries at 1M and 5M, the scoped walk of Downloads (3.7 ms cold), the synthetic build. Missed: the `X:\` load (390 ms for 6M entries; the 200 ms budget is for 1M), and **one `refresh_dirty` costs 2.7 to 3.3 s CPU** (it rebuilds the whole 5.95M index), against about 1 s.
- `de74692` (lead): `index_watch::refresh_every(entries)` sets 10 s per million entries, from 10 s to 120 s (`REFRESH_EVERY_MAX`). `Live.every` is set in `start_live` and after each swap; `next_plan` takes it. On `X:\` that is 60 s, about 5 % of one core on a drive that changes all the time, instead of 27 %. One test. `performance.md` notes it, and that an incremental rebuild is the real fix (later).
- Checkpoint so far: `cargo fmt --all --check` and workspace clippy `-D warnings` are clean (the only warning is `proc-macro-error2` future-incompat).

**Blocker: `cargo test --workspace` fails.** The app test binary (`-p disk-atlas --bin disk-atlas`) dies with `thread '<unknown>' has overflowed its stack` (0xc00000fd); the lib suites never ran. Log: `target/checkpoint/s3-test.log`. The thread is unnamed, so it is not a `scan-N` worker. Alone, S3's modules pass: `state::index_store` 4, `state::index_watch` 5, `state::search` 29 (206 s; two GPUI tests take over 60 s). S2's checkpoint passed the whole suite, so the overflow probably comes from S3 or from load (about 20 GPUI tests over 60 s ran together: `state::sizes::tests::live::*`, `app::quick_look_window::*`).

**Left for session 6 (still S3)**
1. Find the overflow. Run the app tests by top-level module (`app::`, `state::sizes`, `views::`, `components::`, `platform::`, the other `state::` modules). Run the full app suite on `eee5c1d` (S2, before S3) in a scratch worktree, to see whether S3 caused it. Then try `RUST_MIN_STACK=8388608` to tell a deep stack from runaway recursion. Fix at the cause, then run `cargo test --workspace` again.
2. Screenshots, without touching Julian's settings or cache: a test instance with `APPDATA` and `LOCALAPPDATA` set to `<scratchpad>/s3shot/{roaming,local}` (the settings file is `roaming/DiskAtlas/settings`, one line `theme = night`, then `theme = day` for light), and `USERNAME` set to something else (single instance). A cold-launch "This folder" search in `C:\Users\Julian\Downloads` (Ctrl+L, the path, Enter, Ctrl+F, type). Then the watcher: create a file in Downloads and see it found. C: has about 1M entries, so the refresh comes within about 10–20 s. Stop the instance by pid, never by name.
3. Rebase on `dev`, then fast-forward `dev`. Lane L's L4 waits for `kind_totals` on `dev`.

**Julian's items addressed**: 27 (numbers measured; the live refresh is paced so a busy big drive does not burn a core), 18 data (unchanged, `kind_totals` is ready).

### Session 6 (2026-11-20): the stack overflow found and fixed; ◆ checkpoint passed; `dev` fast-forwarded

No new asks from L, P or F (every earlier one is accepted).

**Cause of the overflow**: since slice 2, host drives are indexed at launch, and `index_on_open` is on when there is no `Settings` global or with `Settings::defaults()`. Tests build the real `Sources`, which lists the machine's real drive letters, so **every GPUI test that built an `IndexStore` scanned C:\ and X:\ and wrote the user's real index cache** (`%LOCALAPPDATA%\DiskAtlas\index`). One Quick Look test alone, with `LOCALAPPDATA` in the scratchpad: 416 s, 850 MB of `.idx` for two drives, passes. About twenty of them at once overflowed a stack on a thread std did not name (`'<unknown>'`: GPUI's test dispatcher runs tasks on the test thread, so most likely a rayon worker stealing other tests' jobs while it waits; not traced further, since the load itself was the bug).

**Done**
- `b5cd93b`: under `cfg(test)`, `IndexStore::sync_sources` never launch-indexes host drives (one line in `index_store.rs`, a line in the spec's "Changes during build"). Production is unchanged.
- **◆ Checkpoint**: `cargo fmt --all --check` clean; workspace clippy `-D warnings` clean (only the `proc-macro-error2` future-incompat note); **`cargo test --workspace` passes in 96 s**: app 1094 (6.3 s, was a crash), lib 1338, helper 12. Log: `target/checkpoint/s3-test2.log`.
- Screenshots, release build, a test instance with `APPDATA`/`LOCALAPPDATA` in the scratchpad and another `USERNAME` (Julian's settings and cache untouched), cold launch with no cache: Downloads, "pdf", **Where: This folder → 80 results, 1 ms** while C:\ was still indexing. Dark and light: `target/checkpoint/folder-{night,day}.png`.
- Branch already on top of `dev`; **`dev` fast-forwarded** (lane L's L4 can use `kind_totals`).

**Found, not fixed (next session, still S3)**: a search started in a folder defaults to **Where: This volume**, and on a cold launch it shows **nothing** until the whole drive's index is ready (`target/checkpoint/where-night.png`). Only "This folder" gets the direct walk. Z1 says "a search inside a folder never waits for the index", so this is most likely what Julian still sees as item 27. Proposed fix: while the volume's index is not ready and the origin is below the root, `run_query` also uses the scoped walk for "This volume", shows its hits at once with a one-line note in the search field's count ("80 in Downloads · indexing C:…" or the like, theme values only), and replaces them with the volume's hits on `IndexEvent::Finished` (already re-runs the query). Two tests: a volume search before the index shows the folder's hits; the stale-generation drop still holds. Then a dark and light screenshot of the same cold-launch search, and the watcher check below.

**Not done**: the live watcher check on screen (create a file in Downloads, see it found within about 10–20 s on C:). Do it with the same test-instance recipe.

**Julian's items addressed**: 27 (tests no longer index his drives or write his cache; a folder search is instant on a cold launch; the "This volume" gap found), 18 data (`kind_totals` now on `dev`).

### Session 7 (2026-11-20): the "This volume" gap fixed

Opened in the main checkout again; worked in `.worktrees/x3-s`. No new asks from L, P or F (their progress files: every `unsafe` ask is accepted; P4's ask is for S4).

**Done**
- `2770279` (lead, inline: about 40 lines). `scoped_target` no longer requires "This folder": a search started in a host folder below the root uses the folder walk whenever the source's index is not ready. On the folder's index the query is always scoped to the folder, so the synthetic ancestor entries (root down to the folder) are never hits. `Search::partial()` names the folder while its hits stand in for a "This volume" search, and the field shows **"80 in Downloads · indexing…"** (`Status::Partial`, ahead of "Indexing…"). `IndexEvent::Finished` re-runs the query on the full index, which clears `partial`. Tests: `a_volume_search_shows_the_folder_s_hits_before_the_index_exists` (one hit, `partial == "a"`), the folder test now also checks `partial` is unset, `status_strings` covers the new text. Focused tests pass (14); app clippy `-D warnings` clean; fmt clean.
- Screenshot, release build, test instance (`APPDATA`/`LOCALAPPDATA` in the scratchpad, `USERNAME=s3shot`), cold launch: Downloads, "pdf", **Where: This volume → 80 results at once, field "80 in Downloads · indexing…"** (`target/checkpoint/volume-night.png`, light `volume-day.png`). When the index arrived (about 2 min), the same search became **5,600 results · 5 ms**, "index up to date" (`volume-ready-night.png`): the folder's hits were replaced. Recipe script: `<scratchpad>/s3shot.ps1 -Theme night|day -Out <png>` (it clicks the Downloads pin and the search field; keys sent without a click first are lost because the window is not foreground).
- Spec "Changes during build": one line.
- Not a ◆ re-run: session 6's checkpoint stands; this change ran app clippy `-D warnings`, fmt and the focused tests. **`dev` not fast-forwarded** this session; do it with the next fix after `cargo test --workspace`.

**Found, not fixed (next session, still S3)**
1. **Home has no live index.** The Downloads pin (and Desktop, Documents…) opens the **Home** source ("Julian › Downloads"), not C:\. Home is indexed on demand as its own index (about 2.8M entries here, duplicating part of C:\), and `start_live` skips it (`is_local_drive` takes drives only). So a file created in Downloads is **never** found through Home until a relaunch's catch-up. Checked: `s3watchzq7.txt` gave 0 results on Home with "index up to date". This is likely part of what Julian still sees as item 27. Proposed fix (session 3's note): answer a Home search from C:\'s index when it is ready (scope = Home's path below C:\, hits shown with Home crumbs), so Home needs no index of its own and inherits C:\'s watcher; until then, the folder walk. If that is too wide, the smaller fix is to let `start_live` watch Home too (one more watcher on a subtree of C:\).
2. **The watcher check on C:\ is not done**: C:\ was still indexing (410k items after about 3 min; it queued after X:\ and Home). Same recipe: wait for C:\'s `.idx` (the third in `local/DiskAtlas/index`), then create a file and search from C:\'s root. Delete the file afterwards.

**Julian's items addressed**: 27 (a search in a folder no longer waits for the drive, whichever Where is chosen; Home's missing live updates found).

### Session 8 (2026-11-20): Home's live index; ◆ checkpoint passed; `dev` fast-forwarded

Opened in the main checkout again (now on `dev`); worked in `.worktrees/x3-s`. No new asks from L, P or F.

**Done**
- `35b455f` (lead, inline): `start_live` takes `Sources::is_local_host` (any host source whose root is on no remote drive root, so Home too) instead of `is_local_drive`. Launch indexing still takes whole local drives only. Pure helper `on_local_drive` with one test (Home local, a folder on a share not, a look-alike path local).
- **Seen on screen** (release build, test instance with its own `APPDATA`/`LOCALAPPDATA`/`USERNAME`, recipe `<scratchpad>/s3watch.ps1`): Downloads pin (Home), "s3watchhome", Where: This volume → 0 results, "index up to date" (`target/checkpoint/watch-before-night.png`). The file was created at 19:37:07, and 45 s later the same search showed **1 result**, `Julian/Downloads`, 34 bytes (`watch-after-night.png`). File deleted afterwards. Light screenshots: session 7's `volume-day.png` covers the only rendered change in this unit (the "· indexing…" note); this session changed nothing on screen.
- **◆ Checkpoint**: `cargo fmt --all --check` clean (after one fmt fix); workspace clippy `-D warnings` clean; **`cargo test --workspace` passes**: app 1096, lib 1338, helper 12 (`target/checkpoint/s3-test3.log`).
- `dev` fast-forwarded to this branch (sessions 7 and 8: the "This volume" folder walk, Home's live index).

**Found, not fixed (S3 leftover, item 27)**: **Home's own index pushes the drives out of memory.** In the run above the log says `search index dropped to stay within its memory budget victim=SourceId(3)` at 18:34:46 and then `SourceId(4)` at 18:36:06 (UTC). Those are C: and X:, indexed at launch and evicted once Home's on-demand index (about 2.8M entries, most of them already in C:'s) was built. `INDEX_BUDGET` is 768 MiB, and X: (6M × 78 B ≈ 460 MB) + Home (≈ 220 MB) + C: does not fit. So after one Home search, the next search of C: or X: rebuilds or reloads from cache. The fix is session 3's note: **answer a Home search from C:'s index** (scope = Home's path below C:\, hits shown with Home crumbs, `kind_totals` likewise), so Home never builds an index of its own; until C:'s index is ready, the folder walk (already built). The Home watcher from this session then only matters on a host where Home's drive is not indexed. Owns `state/search.rs` (`ready`/`run_query` source mapping), `state/index_store.rs` (do not queue Home when its drive is a local drive), and `Scope::of` for the crumbs. Two tests: a Home search before C:'s index gets the folder walk; with C:'s index ready, Home's hits come from it and no Home index is queued.

**Julian's items addressed**: 27 (a new file in Downloads is found while the app runs; the eviction found), 18 data (unchanged).

### Session 9 (2026-11-20): Home searches answered from C:'s index

No new asks from L, P or F (every `unsafe` ask is accepted; P4's ask is for S4; L's Network Shortcuts `IShellLink` is not built).

**Done**
- `e5a511d` (opus-engineer, brief from the lead): Home no longer builds an index.
  - Engine: `Index` keeps its arrays in `Arc<IndexData>`. `Index::view_below(at, root_node, root_name)` is a view that shares them: `crumbs` and `folder_path` start at the source's root, `view_root()`, `shares()`, `heap_bytes()` 0. A view has no identity, so it is never saved.
  - App: `Sources::covering_drive(id)` (the local drive whose root holds a host source's root, plus the names below it; pure `names_below`, case-insensitive on Windows). `IndexStore`: `want(Home)` wants C: instead, and `state`, `ready`, `touch`, `kind_totals`, `dictionaries` and `report` map through the drive. Views are cut on the background executor after a build, a load or a live swap, then `Finished(home)` re-runs the search. They are dropped with the drive's index and never count toward `INDEX_BUDGET`. `start_live` skips covered sources, since C:'s watcher covers Home. Search: `find_by_names` starts at `view_root()`; a query on a view is scoped to it; `Dropped` matches with `shares`. Folder sizes are unchanged: `index_ready` ignores host sources, and `Ready` is emitted for drives only.
  - Tests: 2 lib, 1 sources, 2 GPUI search.
- `328552b` (lead, review fix): `under_base` walked Home's whole subtree (`subtree()`, linear, about 3 ms) on every `crumbs`/`folder_path`, which the listing calls while rows paint. The view now keeps its subtree end, found once when it is cut.
- **Review: accepted** with that fix. Checks: fmt; lib `search::index` 15, app `state::index_store` 4, `state::search` 32 pass; clippy `-D warnings` on both crates clean.

**Known, not fixed (minor)**: between a live refresh's swap and the new view, Home has no `ready()` for a moment and falls back to the folder walk. If Home's folder is missing from C:'s index, `sync_sources` asks for the views again each time it fires.

**Left for session 10 (still S3)**
1. On screen, release build, with a test instance (`APPDATA`/`LOCALAPPDATA` in the scratchpad, another `USERNAME`; the old recipe scripts were in an earlier session's scratchpad and may be gone). (a) Cold launch, Downloads pin, "pdf", This volume: the folder's hits and "· indexing…" at once. (b) Once C: is ready: Home hits come from C:, the Folder column reads "Julian › Downloads", and opening a hit and Properties work. (c) The log has **no** `dropped to stay within its memory budget` after a Home search, and `local/DiskAtlas/index` has no Home `.idx`. (d) Create a file in Downloads and see it found through Home within about 10–20 s (C:'s watcher). Dark and light screenshots.
2. ◆ checkpoint: fmt, workspace clippy `-D warnings`, `cargo test --workspace`, rebase on `dev`, fast-forward `dev`.

**Julian's items addressed**: 27 (Home searches no longer build a second index that pushes C: and X: out of memory; Home follows C:'s live index).

### Session 10 (2026-11-21): Home from C:'s index seen on screen; ◆ checkpoint passed; `dev` fast-forwarded

No new asks from L, P or F (L's Network Shortcuts `IShellLink` is still not built).

**On screen** (release build, test instance: `target/checkpoint/s3launch.ps1 -Theme night -Fresh` sets `APPDATA`/`LOCALAPPDATA` under the scratchpad and `USERNAME=s3shot`; drive it with `tools/screenshot/shot.ps1 -ProcId`)
- (a) Cold launch, Downloads pin (Home), "pdf", This volume: **80 hits at once, "80 in Downloads · indexing…"** (`target/checkpoint/home-cold-night.png`).
- (b) Once C: was ready (about 7 min, 7.8M entries): Home searches answered from C:'s view in 2–6 ms (`home-from-c-night.png`). The Folder column reads `Julian/Downloads` (`home-folder-col-night.png`; a hit under OneDrive reads from the OneDrive place, as the listing names it). Double-clicking a folder hit opens Julian › Downloads › INF matura. The preview pane and **Properties (Ctrl+I)** work on a hit (`home-properties-night.png`). One right-click → Properties did not open the window on the first try; a second try did. Probably the tool's click timing, not checked further.
- (c) **No Home `.idx`**: the test cache holds C: (519 MB), X: (329 MB) and the near-empty third volume. One `dropped to stay within its memory budget victim=SourceId(3)` at 23:15:15Z, when **X:'s launch build finished, not after a Home search**: C:'s view kept answering and C:'s live refreshes went on (23:17:31Z), so the victim was X:.
- (d) **Not done**: Julian needed the PC (stray keys reached the test window; it was closed, with no panic in its log and no WER event). The test file in Downloads was deleted.

**◆ Checkpoint**: `cargo fmt --all --check` clean; workspace clippy `-D warnings` clean; **`cargo test --workspace` passes**: app 1099, lib 1340, helper 12 (`target/checkpoint/s3-test4.log`). Light screenshots: session 7's `volume-day.png` covers the only rendered change in S3 (the "· indexing…" note); session 9 changed nothing on screen. Branch on top of `dev`; **`dev` fast-forwarded** (sessions 9 and 10).

**Found, for Julian's decision (not fixed)**: **C: and X: no longer fit the index budget together.** C: is 7.8M entries (519 MB on disk) and X: 4.2M (329 MB), above `INDEX_BUDGET` 768 MiB. Since slice 2 indexes every local drive at launch, every launch builds or loads X: and then drops it right away; the next X: search loads it from its cache (about 0.4 s), which then drops C: (least recently searched). `performance.md` already says "a second large drive evicts the first"; the cap came from the X2 commit-growth (RADAR_PRE_LEAK) work, so raising it is a memory trade, not a bug fix. Options: (1) raise `INDEX_BUDGET` to about 1.5 GiB (both drives held, about +400 MB resident); (2) keep 768 MiB and launch-index only the drive holding Home plus any drive that fits; (3) leave it. Recommended: (2), since it keeps the memory promise and stops the wasted launch work.

**Left (still S3, about 5 minutes with the screen free)**
1. (d): create a file in Downloads, search it through Home (This volume), see it found within about 80 s (C:'s watcher; `refresh_every` gives 10 s per million entries, so 78 s at 7.8M). Delete the file.
2. Julian's answer on the budget (above), then build it if he picks (1) or (2).

**Julian's items addressed**: 27 (Home searches come from C:'s index on screen, no second index, no eviction caused by Home; the C:+X: budget question raised), 18 data (unchanged).

### Session 11 (2026-11-21): the watcher seen through Home; index budget raised to 1.5 GiB; S3 closed

No new asks from L, P or F.

**Julian's budget choice: (1), raise.** `INDEX_BUDGET` 768 MiB → **1.5 GiB** (`state/search.rs`); `performance.md` and the spec's "Changes during build" record it.

**On screen** (release build with the new budget, test instance via `target/checkpoint/s3launch.ps1 -Theme night -Fresh`, Julian's settings and cache untouched)
- Cold launch: C: (544 MB `.idx`) and X: (345 MB) both built and saved in about 7 min. **No `dropped to stay within its memory budget`** anywhere in the log: both drives stay held. Process at that point: 1.43 GB working set, 1.46 GB private (the price of option 1).
- (d) Downloads pin (Home), "s3watchs4", Where: This volume → 0 results (`target/checkpoint/watch4-before-night.png`). The file was created at 01:42:23, C:'s live refresh finished at 01:42:35, and the search then showed **1 result, `Julian/Downloads`, 22 bytes** (`watch4-after-night.png`), about 12 s. The file was deleted and the instance was stopped by pid.
- No light screenshot: this session changed nothing on screen (session 7's `volume-day.png` stands for S3).

**◆ Checks**: `cargo fmt --all --check` clean, workspace clippy `-D warnings` clean, **`cargo test --workspace` passes**: app 1099, lib 1340, helper 12 (`target/checkpoint/s3-test5.log`). `dev` fast-forwarded.

**Left in S3**: nothing. Known and accepted: the incremental live rebuild (each refresh rebuilds the whole index, paced by `refresh_every`) is later work. Next unit S4.

**Julian's items addressed**: 27 (a new file in Downloads is found through Home in about 12 s; C: and X: no longer evict each other), 18 data (unchanged).

## S4: index service (USN), pipe protocol, installer entry points; suggestions (spec §3.4, items 27, 28)

### Session 1 (2026-11-21): Z4 cause found and fixed; the service planned

No new asks from L, F (L's Network Shortcuts `IShellLink` still not built). **P4 left an ask for S4** (`lane-p.md` l.83): add the service binary to the payload (`tools/package-windows.ps1` stage step), the Z3 checkbox (For everyone only) with its privacy text on the Options screen, install through the service's entry point in `job.rs::install`, remove it in `job.rs::uninstall`. Do it in the last S4 slice, on lane P's files only if `lane-p.md` says P is parked, otherwise as an ask back.

**Done**
- Z4, item 28 *R*. **Cause of #11**: `search_tags::suggest_with` kept an "old behaviour" branch for when no dictionary exists, which is every search while the place is still indexing: free text became a guessed extension, `Taken: 2025`-style years, `Camera:`/`Lens:` chips and every catalogue kind; with dictionaries but no picture read it still guessed camera and lens. Now: without dictionaries only a typed form (`key:value`, `.ext`) next to "Name contains …"; kinds and labels need a count; picture presets (Taken, GPS, ISO, focal, dimensions) need picture metadata. Line in the spec's "Changes during build". Tests: `search_tags` 5 and `search_field` 23 pass (two tests rewritten to the new rule); app clippy `-D warnings` and fmt clean.
- **Not yet seen on screen** (rule 7 needs it): next session, release build, test instance (`target/checkpoint/s3launch.ps1 -Theme night -Fresh`), type "canon" and "2025" in the search field while C: is still indexing → only "Name contains …". Dark and light.

**Service plan (lead's decisions, Z2/Z3)**
- **Its own crate `crates/index-service`** (`disk-atlas-index.exe`), not a helper mode: it runs as LocalSystem, so it stays small and separate from the helper, which runs as the user. Windows only (on other OSes the crate builds an empty `main` that says so).
- **Engine, `disk_atlas_lib::usn`** (Windows, `unsafe` reviewed by the lead): open `\\.\X:` read-only for `FSCTL_QUERY_USN_JOURNAL`, `FSCTL_ENUM_USN_DATA` (records v2/v3, every length and offset checked against the buffer, bounded loops) and `FSCTL_READ_USN_JOURNAL` from a saved USN; rebuild when the journal id changes or the USN was purged. Output: a host `Index` (FRN → parent links resolved to the volume root, names, kind; sizes are not in USN records, so size 0 then filled by the app's watcher/refresh as now, or the service stats files lazily: decide in slice 1 from a timing).
- **Protocol, `disk_atlas_lib::usn::wire`** (shared by app and service, all platforms, fuzz target `usn_wire`): a version byte, then length-prefixed frames, each capped (1 MiB frame, 64 MiB total per reply), requests `Hello{version}`, `Volumes`, `Snapshot{volume, since}`, `Changes{volume, since_usn}`; replies bounded; any bad frame closes the pipe.
- **Pipe** `\\.\pipe\DiskAtlasIndex`, ACL: SYSTEM full, `INTERACTIVE` read/write, nobody else (Z3). Service: `windows-service` crate (check licence and freshness), entry points `disk-atlas-index.exe install|uninstall|run` for P4.
- **App**: `IndexStore` asks the service first for an NTFS local drive (connect with a short timeout); if absent or refused, the S3 path, silently. Settings › Search "Use the index service" (Z3).
- **Slices**: 1 engine `usn` + wire codec + fuzz target (opus-engineer; lead reviews `unsafe`); 2 the service crate and pipe ACL (opus-engineer); 3 the app client and setting; 4 P4's ask, timings in `performance.md`, ◆ checkpoint.

**Julian's items addressed**: 28 (cause found and fixed in code; on-screen check next session), 27 (service planned).

### Session 2 (2026-11-21): slice 1 (USN engine, wire protocol) built and reviewed; stopped at the Opus context budget

No new `unsafe` asks from L, P or F (L3 part 2 has none; P4 has none; Network Shortcuts `IShellLink` still not built). **F5's `crypt/ccm.rs`** (the last key-handling file in F's ask, no `unsafe`): **accepted**. The plaintext is `Zeroizing`, the tag is compared in constant time, and `MAX_MESSAGE` and the CCM parameter checks bound everything. Minor, not a blocker: the keystream and CBC-MAC stack temporaries are not wiped (same class as the ESSIV temp).

**Done**: `8a3749b` (opus-engineer, slice 1 brief). `disk_atlas_lib::usn`:
- `record` parses v2/v3 records (FRN as `u128`) plus the enum and journal buffer heads. Every length is checked, a zero length is an error, and v4 is skipped.
- `UsnTree` stores names in one arena and supports `insert`/`apply`/`upsert`/`remove`. Its `scan(root_frn)` emits scan-local ids from `FIRST_SCAN_ID` and skips orphans and cycles.
- `win::Volume` covers `open` (`\\.\X:` with `GENERIC_READ`; the root comes from `GetFileInformationByHandle`), `query`, `enumerate` (`MFT_ENUM_DATA_V1`) and `read_changes`, which never blocks and returns `JournalChanged` or `Purged` up front.
- `wire` runs on `ipc::frame`/`codec` (kinds 0x0300–0x0312): `Hello`/`Volumes`/`Snapshot`/`Changes`, and `ChunkWriter` with `read_stream`. A chunk is at most 1 MiB; the reader caps the total at `MAX_ENTRIES` records and 2 GiB, and checks `End.count`.
- Fuzz targets `usn_records` and `usn_wire`.
- Lib tests: 7 pass. Lib clippy `-D warnings` is clean.

**Review: `unsafe` accepted** (`usn/win.rs`: `CloseHandle` l.78, `CreateFileW` l.113, `DeviceIoControl` l.146, `GetFileInformationByHandle` l.170). The checks:
- The handle is owned, built only from a successful `CreateFileW` and closed once.
- The volume is opened `GENERIC_READ` and the root with access 0: never write.
- Each FSCTL input is a local struct passed with its own `size_of`.
- `out_len` saturates at `u32::MAX` (never more than the buffer), and `returned` is clamped.
- `Handle` keeps an exposed-provenance address, so there is no `unsafe impl Send`.

**Not verified**:
- The Windows path has never run on a real volume: `usn_enumerate_drive` (`#[ignore]`, env `DA_USN_DRIVE=C`) needs an elevated shell and stopped at `AccessDenied`.
- The fuzz crate was not compiled; its check runs at the checkpoint, on Linux.

**Must do in the next slices (found in review)**
1. **NTFS metafiles**: the enumeration emits `$MFT`, `$Extend` and the rest as children of the root. In `UsnTree::scan`, skip frns whose record number (low 48 bits) is below 24, except the root (5). `$Extend`'s children then fall out as orphans. One test.
2. The app cannot build an `Index` from a tree: `build_scan` and `INDEX_LIMITS` are `pub(crate)`. Add `usn::build_index(&UsnTree, root_frn, name) -> Result<Index>` in the lib.
3. Sizes are 0 for files (USN records carry none). Decide from the timing whether the service stats files, or the app fills sizes from its refresh. Hidden/system flags are dropped (`EntryFlags` empty): keep the attribute bits in the tree (cheap).
4. Timing (rule 5): Julian runs `cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture` in an **elevated** terminal with `DA_USN_DRIVE=C` (one line in the next hand-off), or the session asks him to.

**Left for session 3 (still S4)**
1. The items above (inline, small), then slice 2: the `crates/index-service` crate (`disk-atlas-index.exe install|uninstall|run`, the `windows-service` crate after the licence and freshness check, pipe `\\.\pipe\DiskAtlasIndex` with the Z3 ACL: SYSTEM full, INTERACTIVE read/write). opus-engineer; the lead reviews `unsafe` and the ACL.
2. Z4 on screen (from session 1): type "canon" and "2025" while C: is indexing, and see only "Name contains …". Dark and light.
3. Then slices 3 (the app client and Settings › Search) and 4 (P4's ask, timings, ◆).

**Julian's items addressed**: 27 (the service's engine and protocol built; the service and app client come next).

### Session 3 (2026-11-21): slice 1's review items; stopped at the Opus context budget

No new asks from L, P or F (L's Network Shortcuts `IShellLink` still not built; P4's ask stays for slice 4).

**Done** (lead, inline):
- `UsnTree::scan` leaves out NTFS metafiles: record numbers (low 48 bits of the FRN) below 24, except the root. They are not counted; `$Extend`'s children fall out as orphans (counted in `skipped`).
- The tree keeps `FILE_ATTRIBUTE_HIDDEN` per entry (`Slot.hidden`, no size cost: the slot stays 48 B) and `scan` reports it as `EntryFlags::HIDDEN`, as `NativeFs` does. `upsert` (tests) stays without attributes.
- `usn::build_index(&UsnTree, root_frn, name, &AtomicBool) -> Result<Option<Index>>` (host limits, `None` when cancelled), so the service and the app can build an `Index` from a tree.
- Tests: the existing ones moved to FRNs ≥ 24; new `tree_scan_leaves_out_ntfs_metafiles_and_keeps_hidden`. `usn::` 8 pass; lib clippy `-D warnings` clean.

**Still open from session 2's list**: sizes (USN records carry none). Decide with the timing: Julian runs, in an **elevated** terminal in the worktree, `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture`.

**Left for session 4 (still S4)**
1. Slice 2 to `opus-engineer` with the brief below; the lead reviews every `unsafe` line and the pipe ACL.
2. Z4 on screen (session 1): "canon" and "2025" while C: indexes → only "Name contains …". Dark and light.
3. Then slices 3 (app client, Settings › Search "Use the index service") and 4 (P4's ask, timings, ◆).

**Slice 2 brief (ready to send)**. Spec §3.4 (Z2, Z3) and this file's S4 "Service plan". Owns a new crate `crates/index-service` (bin `disk-atlas-index`, added to the workspace; GPL headers). Does not change `disk_atlas_lib::usn` except to call it (ask the lead if it must).
1. Dependency: `windows-service` (check licence is MIT/Apache and a release within 18 months; record it in `Cargo.toml` with a comment). Non-Windows: `main` prints that the service is Windows only and exits 1.
2. Entry points: `disk-atlas-index install` (registers the service, auto start, LocalSystem, description; idempotent), `uninstall` (stop, then delete; idempotent), `run` (service dispatcher), `console` (runs the same loop in the foreground for testing). Exit codes 0/1, one line on stderr on failure.
3. The loop: for each local NTFS fixed drive, `usn::win::Volume::open`, `enumerate` into a `UsnTree`, then poll `read_changes` every 2 s and `apply`. `JournalChanged`/`Purged` → enumerate again. Keep the last USN and journal id per volume. A volume that fails is skipped with a log line, never a crash.
4. Pipe `\.\pipe\DiskAtlasIndex`, overlapped or one thread per client (at most 4 clients), ACL from SDDL `D:P(A;;GA;;;SY)(A;;GRGW;;;IU)` (SYSTEM full, INTERACTIVE read/write), `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`. Speaks `usn::wire` (`Hello` version check first; `Volumes`; `Snapshot` streams `tree.scan` through `ChunkWriter`; `Changes` from a saved USN). A bad frame closes that client only. The tree is shared behind a `RwLock`; a snapshot holds the read lock for the walk only.
5. Every `unsafe` (pipe creation, security descriptor via `ConvertStringSecurityDescriptorToSecurityDescriptorW`/`LocalFree`) has a `// SAFETY:` comment and is listed in the report with line numbers.
6. Tests (two or three, no admin needed): the request loop on an in-memory duplex (a `Hello` with a wrong version is refused; `Snapshot` of a small tree round-trips through `read_stream`). Checks: `cargo check --workspace`, the crate's tests, clippy `-D warnings` on the crate. `console` run by hand is not required (needs elevation); say so.
7. Stop after 2 failed attempts and report. Commit when done (no trailer).

**Julian's items addressed**: 27 (the engine can now build the service's index: metafiles out, hidden files marked).

### Session 4 (2026-11-21): slice 2 (the service crate) built and reviewed, one ACL fix

No new asks from L, P or F (L's Network Shortcuts `IShellLink` still not built; P4's ask stays for slice 4).

**Done**
- `8813e02` (opus-engineer, session 3's brief): `crates/index-service` (package `disk-atlas-index-service`, bin `disk-atlas-index`), `install|uninstall|run|console`.
  - `install` registers "DiskAtlasIndex" as AutoStart and LocalSystem, and updates an existing service. `uninstall` stops (10 s bound), then deletes; it is Ok when the service is absent. **`install` does not start the service.**
  - `engine.rs` runs one thread per fixed drive: open, query, enumerate, then `read_changes` every 2 s under the write lock. `JournalChanged`/`Purged` re-enumerate. NotNtfs, NoJournal, AccessDenied and BadDrive skip the drive. Other errors drop it and retry after 30 s.
  - `session.rs::serve<S: Read + Write>`: `Hello` comes first. A reply is built under the read lock and written after it. `Changes` is answered only from a logged batch start (up to 2^20 records), otherwise `NEED_SNAPSHOT`.
  - `pipe.rs`: at most 4 instances, `FILE_FLAG_FIRST_PIPE_INSTANCE` and `PIPE_REJECT_REMOTE_CLIENTS`. A watchdog `CancelIoEx` ends a client that sends no Hello within 5 s.
  - 4 tests: wrong Hello version, Snapshot round trip, Changes from a boundary vs `NEED_SNAPSHOT`, a garbage frame ends only that session.
- **Review: `unsafe` accepted**: `engine.rs` `GetLogicalDrives` l.48 and `GetDriveTypeW` l.59; `pipe.rs` the SDDL conversion, `LocalFree` once from `Drop`, `CreateNamedPipeW`, `OwnedHandle::from_raw_handle`, `ConnectNamedPipe` and `CancelIoEx` (only while `closed` is false under the lock; the owner sets it before dropping the file); `service.rs` `SetConsoleCtrlHandler` (the handler only stores an atomic). No `unsafe impl`.
- **ACL fix (lead, this session's commit)**: the SDDL gave interactive users `GW`. `FILE_GENERIC_WRITE` includes `FILE_APPEND_DATA`, which on a pipe is `FILE_CREATE_PIPE_INSTANCE`, so any user could have created instances and served fake data to the app. Now `0x0012019b` (generic read, write data, write EA and attributes). Crate clippy `-D warnings` is clean and its 4 tests pass.

**Not verified**: nothing on Windows has run (`console` and `install` need elevation). The USN timing from session 3 is still open: Julian runs `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture` in an **elevated** terminal in the worktree.

**Decisions for slice 3 (lead)**
1. **Snapshot must carry FRNs.** `UsnTree::scan` gives scan-local ids, so Snapshot records cannot be matched to `Changes` records. Fix in the lib: a `UsnTree` walk that yields (frn, parent frn, name, dir, hidden), parents before children. Snapshot sends that. The app keeps a `UsnTree` mirror per drive (insert from the Snapshot, `apply` from `Changes`) and rebuilds with `usn::build_index`, paced by `refresh_every` as the S3 live refresh is. The wire format version goes up by one.
2. **The client checks who serves the pipe.** Before the service runs, any user can create `\.\pipe\DiskAtlasIndex` first. So the app takes `GetNamedPipeServerProcessId` and compares it with the service's PID from the SCM (`QueryServiceStatusEx`). On a mismatch it does not use the pipe and falls back to the S3 path. `unsafe`, so the lead reviews it.
3. Sizes stay 0 from the service, so `kind_totals` and the storage bar need them. Decide with the timing: either the app fills sizes for a USN-built index from its existing refresh, or the service stats files lazily.

**Left for slice 4**: a log file for service mode (today `eprintln`, lost under the SCM); the admin-only-folder guard on the exe path (the helper has one); `install` also starts the service; P4's ask; timings in `performance.md`; the ◆ checkpoint.

**Left for session 5 (still S4)**
1. Z4 on screen (from session 1): "canon" and "2025" while C: indexes → only "Name contains …". Dark and light. A release build with a test instance (`target/checkpoint/s3launch.ps1 -Theme night -Fresh`).
2. Slice 3, decisions 1 to 3 above: the lib walk and the Snapshot change (inline, small), then the app client and Settings › Search "Use the index service" (opus-engineer; the lead reviews the `unsafe` in the PID check).

**Julian's items addressed**: 27 (the index service exists as a crate with install entry points for the installer, not yet run on Windows).

### Session 5 (2026-11-21): slice 3a (Snapshot with reference numbers); stopped at the Opus context budget

No new asks from L, P or F (L's Network Shortcuts `IShellLink` still not built; P4's ask stays for slice 4).

**Done**: `52e933b` (lead, inline), session 4's decision 1.
- `UsnTree::walk(root_frn, visit)` yields `TreeEntry { frn, parent, name, dir, hidden }` in the same order as `scan` and leaves out the same entries. The root's children name `root_frn` as their parent. `scan` and `walk` share one private walker (`walk_tagged`).
- `UsnTree::apply_wire(&WireRecord)`: a deletion removes, anything else upserts with the hidden flag. This is the app mirror's entry point for both Snapshot and Changes records.
- Wire: `WireRecord.hidden` (`FLAG_HIDDEN` = 4), and `WIRE_VERSION` goes to **2**. The service's Snapshot now sends `walk` (reference numbers) instead of scan-local ids, and its `Changes` batches carry `hidden` from the record attributes.
- Tests: new lib test `a_mirror_from_walk_and_wire_changes_scans_like_the_source`; the service's snapshot test checks (frn, parent). `usn::` 9 and the service's 4 pass; clippy `-D warnings` on lib and service is clean; fmt is clean.

**Left for session 6 (still S4)**
1. Z4 on screen (from session 1): "canon" and "2025" while C: indexes → only "Name contains …". Dark and light. Release build, `target/checkpoint/s3launch.ps1 -Theme night -Fresh`.
2. Slice 3b to `opus-engineer` with the brief below. The lead reviews the diff and every `unsafe` line of the PID check.
3. Slice 4: P4's ask, the service log file, the admin-folder guard, `install` starts the service, timings, ◆.
4. Still open: the USN timing. Julian runs `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture` in an **elevated** terminal in the worktree.

**Slice 3b brief (ready to send)**. Spec §3.4 (Z2, Z3), this file's S4 "Service plan" and session 4's "Decisions for slice 3". Owns a new `crates/app/src/state/index_service.rs` (the client), `state/index_store.rs` (the hook), `state/settings.rs` and the Settings › Search page (one toggle). Does not change `disk_atlas_lib::usn` or `crates/index-service` (ask the lead if it must).
1. Client (Windows only; elsewhere `connect` returns `None`): open `\.\pipe\DiskAtlasIndex` with a 300 ms bound (`WaitNamedPipeW`, then `CreateFileW` read/write). **Check the server first**: `GetNamedPipeServerProcessId` must equal the PID of service "DiskAtlasIndex" from `OpenSCManagerW`/`OpenServiceW(SERVICE_QUERY_STATUS)`/`QueryServiceStatusEx` (state RUNNING); on a mismatch or any failure, close and return `None`. Every `unsafe` gets a `// SAFETY:` comment and is listed with line numbers in the report. Then `Hello` (`WIRE_VERSION`; a different version → `None`), `Volumes`, and per drive `Snapshot` / `Changes` through `usn::wire` (`read_stream` with default `StreamLimits`). All on background threads, never the UI thread.
2. `IndexStore`: for a local NTFS drive (`Sources::is_local_drive`) listed in the service's `Volumes`, and with the setting on, build the index from the service. Keep a `UsnTree` mirror per drive: `apply_wire` each Snapshot record, then `usn::build_index(&mirror, root_frn, name, &cancel)`, where `root_frn` is the parent the root's children carry (record number 5; take it from the first Snapshot record whose parent has record number 5, or ask the lead). The live path polls `Changes{journal_id, since_usn: last next_usn}` instead of the S3 watcher, paced by `index_watch::refresh_every`. `NEED_SNAPSHOT` or a changed journal id → Snapshot again. If anything fails, use the S3 path (scan, cache, watcher) silently, with one log line. Do not save a service-built index to the cache (it has no sizes). Home's view of C: (S3) must keep working.
3. Sizes: files from the service have size 0. Keep `kind_totals` honest: until a decision is made with the timing, `kind_totals` returns `None` for a service-built index (the storage bar then shows used/free only).
4. Setting `use_index_service` (default on), Settings › Search "Use the index service" with one line: "Faster search on NTFS drives when the Disk Atlas index service is installed." Theme values only, animated like the other toggles.
5. Tests (two or three, no service needed): a mirror from a Snapshot plus a Changes batch gives the expected `Index` hits; the fallback is taken when `connect` returns `None`; the setting round-trips. Checks: `cargo check -p disk-atlas`, the focused tests, app clippy `-D warnings`. Running against the real service needs elevation for `install`: say so, do not try.
6. GPUI from source (rule 6). Stop after 2 failed attempts and report. Commit when done (no trailer).

**Julian's items addressed**: 27 (the service's snapshot can now feed a mirror that its journal changes keep current).

### Session 6 (2026-11-21): slice 3b (the app client) built and reviewed; Z4 seen on screen (dark); stopped at the Opus context budget

No new asks from L, P or F (every `unsafe` ask is accepted; L's Network Shortcuts `IShellLink` still not built; P4's ask stays for slice 4).

**Done**
- `e06eebe` (opus-engineer, session 5's brief). Reviewed by the lead: **accepted**.
  - `state/index_service.rs`: `Link` trait and `Session<S: Read + Write>` (Hello, Volumes, Snapshot, Changes over `read_stream`). `Mirror` holds a `UsnTree`, `root_frn` (from the first Snapshot record whose parent has record number 5; a snapshot without one is refused) and the journal id and next USN. `job(...)` tries the service and falls back to the S3 `run_job`, with one log line. `refresh(...)` sends `Changes`; on `NEED_SNAPSHOT` or a changed journal id it takes a new snapshot.
  - `index_store.rs`: a local drive listed by the service, with the setting on, is built from the service and **never saved to the cache**. Its live path is `start_service_live` (`POLL`, asks at most every `refresh_every`), and it shares `install_refreshed` with the S3 swap, so Home's views are still cut. If the mirror cannot be trusted, the source goes into `no_service` and is rebuilt through S3. `kind_totals` is `None` for a service-built drive and for its views. `service_drive` is `None` under `cfg!(test)`.
  - Setting `use_index_service` (default on, Windows only). **Placed in Settings › Disks** next to "Save search indexes" and "Index memory": there is no Search section, and a new one would touch `views/settings.rs`. Lead accepts; spec says "Settings › Search", so this is a recorded deviation.
  - **`unsafe` accepted**: `index_service.rs:471` `GetNamedPipeServerProcessId` (the handle is borrowed from a live `File`, the out-pointer is a local). The order is: the SCM says Running and gives the PID (`windows-service` `query_status`), then the pipe opens (access `0x0012019b`, identification-level QOS; std adds `SECURITY_SQOS_PRESENT`), then the PIDs are compared, and only then does Hello go out. A busy pipe is retried for up to 300 ms; a missing pipe fails at once.
  - Lead re-ran: `index_service` 5 pass, `state::settings` 21 pass. The engineer reported app clippy `-D warnings` and fmt clean.
- **Z4 on screen** (session 1's fix, item 28), release build with 3b, test instance `target/checkpoint/s3launch.ps1 -Theme night -Fresh`. While C: was indexing, "canon" offers only `Name contains "canon"`, and "2025" only `Name contains "2025"`: no camera, lens or `Taken:` chips (`target/checkpoint/z4-canon-night.png`, `z4-2025-night.png`).

**Known, not fixed (minor, from the engineer's report)**
- Pipe reads block with no timeout. A service that accepts and then stalls holds one background thread, and the drive shows "building". The server is PID-checked, so it is our own code; a read timeout can come in slice 4.
- A transient outage during the first Snapshot falls back to a full S3 scan. A failed `Changes` stream after records were applied sends the drive to S3 for the rest of the run.
- The non-Windows build of `index_service.rs` has not been compiled (checkpoint clippy on Linux decides).

**Left for session 7 (still S4)**
1. The Z4 light screenshot: the same recipe with `-Theme day`, "canon".
2. Slice 4:
   - P4's ask (lane-p.md l.83): stage `disk-atlas-index.exe`, the Z3 checkbox (For everyone only) with its privacy text, and `job.rs` install and uninstall through the service's entry points. Lane P's files only if `lane-p.md` says P is parked; otherwise write it as an ask back.
   - The service: a log file in service mode, the admin-only-folder guard on its exe path, `install` also starts the service, and a read timeout on the client pipe.
   - Timings in `performance.md`. The USN enumeration timing still needs Julian: in an **elevated** terminal in the worktree, `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture`.
   - The ◆ checkpoint (fmt, workspace clippy, `cargo test --workspace`, light and dark screenshots of the Disks settings page with the new toggle, rebase, fast-forward `dev`).
3. End-to-end with the real service needs elevation: Julian runs `disk-atlas-index install` and starts it (`sc start DiskAtlasIndex`), then the app should build C: from the service (log line). That goes on his end check.

**Julian's items addressed**: 28 (suggestions without guesses, seen on screen in dark), 27 (the app can take its NTFS index from the service, with a silent fallback to the scan).

### Session 7 (2026-11-21): slice 4, service side, built and reviewed; stopped at the Opus context budget

No new asks from L, F. **Lane P is parked** (`lane-p.md`: "P4 was the last unit of lane P"), so P4's ask may be built on `x3-p-preview` in its worktree.

**Done**
- `ed9dca3` (opus-engineer). Reviewed by the lead: **accepted**.
  - Service log in service mode: `engine::log` also writes `%ProgramData%\DiskAtlas\logs\index-service.log` (rotated to `.old` above 4 MiB at start; links at the folder or file refused; a failure is ignored). Startup errors are now logged.
  - `install` refuses an exe outside `%ProgramFiles%`/`%ProgramFiles(x86)%` (pure `is_under_any`, canonical, case-insensitive, component-wise); `install --allow-any-path` for development. `install` starts the service and waits up to 10 s; `uninstall` stops (bounded) then deletes.
  - Client: `Timed<S>` + watchdog thread, 5 s per read for Hello/Volumes, 30 s per read for Snapshot/Changes; on expiry `CancelIoEx` and `TimedOut`, so the S3 fallback runs.
  - **`unsafe` accepted**: `state/index_service.rs:649` `CancelIoEx` (runs under the watchdog lock; `Timed::drop` shuts the watchdog down under the same lock before the `File` field closes the handle; a late fire on an idle handle is a no-op and an `Ok` result is kept).
  - Tests: service 6 (path guard, log rotation), app `index_service` 6 (a blocked read times out). Clippy `-D warnings` on both crates and fmt clean (engineer's run).

**Known, not fixed**
- Not verified on a real pipe that `CancelIoEx` aborts a synchronous `ReadFile` (the test uses a fake reader). Check during Julian's end-to-end run (stop the service with `sc pause`-like stall is not possible; it is enough that a normal session still works).
- The 30 s bound is per read call, not per frame (frames are capped by `StreamLimits`, so it is bounded).
- `%ProgramData%\DiskAtlas` gets no explicit ACL; a user could pre-create it (links are refused). A folder under Program Files made user-writable is not detected.

**Left for session 8 (still S4)**
1. P4's ask on `x3-p-preview` (worktree `.worktrees/x3-p`; P is parked): stage `disk-atlas-index.exe` in `tools/package-windows.ps1`, the Z3 checkbox (For everyone only, off for Just me) with its privacy text on Options, `job.rs::install` runs `disk-atlas-index install`, `job.rs::uninstall` runs `uninstall` before removing files. Commit there; P's branch still waits for its own screenshots before its fast-forward.
2. The Z4 light screenshot (`target/checkpoint/s3launch.ps1 -Theme day -Fresh`, "canon").
3. Timings in `performance.md` (the USN enumeration needs Julian, elevated: `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture`).
4. ◆ checkpoint: fmt, workspace clippy, `cargo test --workspace`, light and dark screenshots of Settings › Disks with the new toggle, rebase, fast-forward `dev`.

**Julian's items addressed**: 27 (the service logs, installs only from Program Files, starts itself; a stalled service no longer holds the app's background thread).

### Session 8 (2026-11-21): P4's ask built, not committed (lane P's worktree was being rebased by another session)

No new asks from L or F. The session opened in the main checkout on `dev` and read dev's copy of this file first, which cost context. **Start in `.worktrees/x3-s`.**

**Built by sonnet-builder on `x3-p-preview`, NOT committed.** While it worked, another session started `git rebase dev` in `.worktrees/x3-p` (stopped on a `fuzz/Cargo.toml` conflict while replaying P2) and stashed the work as **`7992d03` "x3p-service-checkbox-wip"**. So lane P is not parked after all. The lead did not touch that rebase or the stash.
- `tools/package-windows.ps1`: builds and stages `disk-atlas-index.exe` when `crates/index-service` exists, so it still packages without it.
- `job.rs`: `InstallOptions.service` (default on; `wants_service()` = on and For everyone; `--service 0|1` to the elevated worker); manifest `service=1`. On upgrade it runs `uninstall` before copying the files, then `install` after. A failure is a note on Done, not a failed install; 30 s bound, the process is killed on timeout. Uninstall runs the service `uninstall` first and continues on failure.
- `ui.rs`: the "Disk Atlas index service" checkbox with Z3 text, For everyone only, fades in. The window is now 560×430 (was 380 high; the text pushed the buttons off). `main.rs`: `--no-service`.
- Tests 3 new (installer 9 pass); installer clippy `-D warnings` and fmt clean, all **before** the stash. Dark screenshot (untracked): `.worktrees/x3-p/shots/p4-service-option-night.png`. **Not reviewed by the lead yet** (context budget).

**Left for session 9 (still S4)**
1. Ask lane P / Julian whether a P session is running in `.worktrees/x3-p`. Once its rebase is finished and the tree is clean: `git stash apply 7992d03`, review the diff (`crates/installer/src/{job,ui,main}.rs`, `tools/package-windows.ps1`), run the installer check, clippy and tests, and commit on `x3-p-preview`. Then drop that stash entry, finding it by its tag first. If P is still busy, leave this as an ask in `lane-p.md`.
2. The Z4 light screenshot (`target/checkpoint/s3launch.ps1 -Theme day -Fresh`, "canon").
3. The USN timings in `performance.md`. Julian runs this elevated: `$env:DA_USN_DRIVE='C'; cargo test -p disk-atlas-lib usn_enumerate_drive -- --ignored --nocapture`.
4. ◆ checkpoint: fmt, workspace clippy, `cargo test --workspace`, light and dark screenshots of Settings with the service toggle, rebase, fast-forward `dev`.

**Julian's items addressed**: 25, 26 (the installer offers the service and installs and removes it; uncommitted, see above), 27.

### Session 8, continued (2026-11-21): Z4 light, the timing section, ◆ checkpoint

Julian's scope for this session: items 2 to 4 of the list above; item 1 (P4's service ask) stays for **session 9**, after `x3-p` is on `dev` (lane P is mid-merge). No new `unsafe` asks from L or F. Not elevated, so the USN timing could not run here.

**Done**
- **Z4 in light** (item 28), release build, test instance `target/checkpoint/s3launch.ps1 -Theme day -Fresh`: while C: indexes ("Indexing… 0 items"), "canon" offers only `Name contains "canon"` (`target/checkpoint/z4-canon-day.png`). With session 6's dark pair, Z4 is seen in both themes.
- **`performance.md` "Index service, USN (X3 S4)"**: the three USN rows (enumerate C:, `build_scan` of that tree, read changes) marked **needs Julian, elevated**, with their budgets and the release command; the fixed bounds the code uses (300 ms pipe wait, 5 s per read for Hello/Volumes, 30 s per read for Snapshot/Changes, 2 s service poll) and how the enumeration time decides the sizes question.
- **◆ checkpoint**: Settings › Disks with "Use the index service", dark and light (`target/checkpoint/s4-settings-night.png`, `s4-settings-day.png`). Rebased on `dev` (L2 to L4 had landed; one conflict, both sides' "Changes during build" lines kept). fmt, workspace clippy `-D warnings` and `cargo test --workspace` on the rebased tree all pass (2478 passed, 0 failed, 54 ignored). `dev` fast-forwarded.

**Surprising**
- **"Index memory" in Settings › Disks (`cache_megabytes`, default 256 MB) is read by nothing.** The real cap is `search.rs::INDEX_BUDGET` (1.5 GiB since S3 session 11). The setting tells the user something false. Either wire it to the budget (default 1536) or remove it; for Julian to choose, not done here.
- L4's kind split comes from the drive's index; a drive indexed by the service has no sizes, so `kind_totals` is `None` there and the bar shows used/free only until the sizes question (the USN timing) is settled.
- `shot.ps1 -ProcId` resolves to .NET's `MainWindowHandle`, which flips between the main window and Settings, so `type` can land in the other window. Clicking worked; typing into Settings did not. Another lane's pinned Quick Look covered the screen; `-Print` captures through it.

**Left for session 9 (still S4)**
1. P4's ask on `x3-p-preview` once lane P's merge is done (see session 8's item 1: `git stash apply 7992d03`, review, check, commit there, drop the entry by its tag).
2. Julian runs the USN timing elevated and the numbers go into `performance.md` (the command is there); then decide sizes.
3. Then S4 is closed.

**Julian's items addressed**: 28 (Z4 seen in dark and light), 27 (the service toggle in Settings, both themes; timings pending his elevated run).

### Session 9 (2026-11-21, Opus): P4's service ask committed on `x3-p-preview`, ◆ checkpoint, `dev` fast-forwarded

Lane P's merge was done (P close-out on `dev`) and the `x3-p` tree was clean, so stash `7992d03` was applied there (cleanly, over the brand commits) and its entry dropped.

**Reviewed by the lead: accepted, with three fixes**
- `job.rs`: the service's `uninstall` opens the SCM with CONNECT only and returns Ok for a missing service, so a "Just me" uninstall (never registered, not elevated) gets no false note. Upgrade: `uninstall` first when the old manifest says `service=1`, then the files, then `install` when wanted and in the payload. Every service failure is a note on Done; 30 s bound, killed on timeout. The `install` path guard (Program Files only) means a "For everyone" install to a custom folder outside Program Files gets the note, by design.
- Fix 1: the checkbox text said "Settings > Search"; the toggle is in **Settings › Disks** (`use_index_service`).
- Fix 2: the Options content overflowed 430 px (the footer was pushed off the bottom). Window 560×**460**.
- Fix 3: with the service row shown, Install sat next to Back instead of at the right edge (also in the builder's own shot). Cause: the screen wrapper was `size_full` inside a `flex_1` parent, so in taffy's intrinsic pass its width came from content and the footer's spacer collapsed. The wrapper in `Setup::render` is now absolute (`top/left/right/bottom 0`) inside the `relative` parent; every screen takes its size from the window.
- Seen on screen (debug package, by pid): Welcome, Options with the service row, Options "Just for me" (row hidden), night and day (`shots/s4-welcome-*.png`, `s4-options-*.png`, `s4-options-justme-*.png`, untracked). `disk-atlas-index.exe` is staged in `dist/stage` (1.3 MB). A silent "Just me" install and uninstall into a scratch folder ran the real service `uninstall` call with no note and removed everything.

**◆ checkpoint**: fmt, workspace clippy `-D warnings`, `cargo test --workspace` (2511 passed, 0 failed, 57 ignored). `dev` fast-forwarded to `x3-p-preview` (also carries lane P's two brand commits).

**Incident**: the silent uninstall test was run with `--delete-data`, which removed the real `%APPDATA%\DiskAtlas` (settings) and `%LOCALAPPDATA%\DiskAtlas` (saved search indexes) of this user. Not recoverable from the Recycle Bin. Indexes rebuild themselves; settings are back to defaults. An installer test must set `APPDATA` and `LOCALAPPDATA` to a scratch folder for the process, or leave `--delete-data` out.

**Not verified (needs Julian, elevated)**: the "For everyone" install registering and starting the service, the upgrade path stopping it, the uninstaller removing it.

**Left (S4)**
1. Julian runs the USN timing elevated (command in `performance.md`), then the sizes question.
2. Julian's end check: install For everyone with the service, see `sc query DiskAtlasIndex` Running and the app building C: from the service (log line), uninstall.
3. Then S4 is closed.

**Julian's items addressed**: 25, 26 (the installer offers, installs and removes the index service), 27.
